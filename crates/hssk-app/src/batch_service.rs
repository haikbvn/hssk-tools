//! High-level batch coordinator: mapping resolution, template generation, ledger reset,
//! `ApiClient` transport, and `BatchRunner` execution.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use hssk_jobs::mode::ExecutionMode;
use hssk_jobs::operation::BatchMode;
use hssk_jobs::runner::{BatchRunner, Callbacks, RunOptions, RunOutcome};
use hssk_modules::catalogs::{
    CATALOG_KEY_EXAM_OBJECTS, CATALOG_KEY_EXAM_TYPES, CATALOG_KEY_JOBS, CATALOG_KEY_PROVINCES_NEW,
    ExamTypeOption, builtin_exam_types, fetch_live_catalog_json, filter_exam_types_group3,
    parse_exam_types_json,
};
use hssk_modules::traits::ClinicalModule;
use hssk_platform::api::client::ApiClient;
use hssk_platform::api::transport::DynTransport;
use hssk_platform::auth::{ProfileData, decode_exp, load_profile};
use hssk_platform::config::Settings;
use hssk_platform::errors::HsskError;
use hssk_platform::storage::{CachedCatalog, SqliteStore, StateStore};
use hssk_schema::excel::template::{TemplateMode, TemplateOptions, make_template_with_catalogs};
use hssk_schema::mapping::MappingConfig;

use crate::mapping_service::MappingProfileService;
use crate::registry::ModuleRegistry;
use crate::session::SessionService;

/// Options controlling live catalog synchronization during template generation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TemplateCatalogOptions {
    pub refresh_catalogs: bool,
    pub offline: bool,
}

/// Outcome of catalog synchronization during Excel template generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogSyncStatus {
    NotApplicable,
    SyncedLive { fetched_at: String },
    CachedFresh { fetched_at: String },
    OfflineSeedFallback { reason: Option<String> },
}

/// Result returned by [`BatchService::generate_template_async`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateGenerationResult {
    pub path: PathBuf,
    pub catalog_status: CatalogSyncStatus,
}

/// Parameters for executing a batch job through [`BatchService`].
#[derive(Clone)]
pub struct BatchRunRequest {
    pub module_id: String,
    pub batch_mode: BatchMode,
    pub input_path: PathBuf,
    pub explicit_mapping: Option<PathBuf>,
    pub execution_mode: ExecutionMode,
    pub limit: Option<usize>,
    pub delay_override: Option<f64>,
    pub retry_pending: bool,
    pub reset_ledger: bool,
    /// Optional explicit Bearer token; when `None`, loaded via [`SessionService`].
    pub token: Option<Zeroizing<String>>,
    /// Optional decoded JWT `exp` (Unix seconds); inferred from `token` when `None`.
    pub token_exp_unix: Option<i64>,
    /// Optional facility profile; when `None`, loaded from `settings.profile_file()`.
    pub profile: Option<ProfileData>,
    pub cancel: CancellationToken,
}

/// Coordinates [`ModuleRegistry`], [`MappingProfileService`], [`StateStore`], [`ApiClient`],
/// and [`BatchRunner`].
pub struct BatchService {
    settings: Settings,
    registry: ModuleRegistry,
    mapping_service: MappingProfileService,
    store: Arc<dyn StateStore>,
}

impl BatchService {
    /// Open the default SQLite WAL store at `settings.db_file()` and built-in modules.
    pub fn open(settings: Settings) -> Result<Self, HsskError> {
        let db_path = settings.db_file()?;
        let store = Arc::new(SqliteStore::open(&db_path)?);
        Ok(Self::with_store(
            settings,
            ModuleRegistry::with_builtin_modules(),
            store,
        ))
    }

    /// Construct a [`BatchService`] with an explicit [`ModuleRegistry`] and [`StateStore`].
    pub fn with_store(
        settings: Settings,
        registry: ModuleRegistry,
        store: Arc<dyn StateStore>,
    ) -> Self {
        let mapping_service = MappingProfileService::new(settings.clone());
        Self {
            settings,
            registry,
            mapping_service,
            store,
        }
    }

    /// Override the [`MappingProfileService`] (e.g. to configure workspace fallback in tests).
    pub fn with_mapping_service(mut self, mapping_service: MappingProfileService) -> Self {
        self.mapping_service = mapping_service;
        self
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn registry(&self) -> &ModuleRegistry {
        &self.registry
    }

    pub fn mapping_service(&self) -> &MappingProfileService {
        &self.mapping_service
    }

    pub fn store(&self) -> &Arc<dyn StateStore> {
        &self.store
    }

    /// Generate a blank/example Excel template for `module_id` and `mode`.
    pub fn generate_template(
        &self,
        module_id: &str,
        mode: TemplateMode,
        out_path: &Path,
        explicit_mapping: Option<&Path>,
        examples: bool,
        protect: bool,
    ) -> Result<PathBuf, HsskError> {
        let module = self.registry.resolve(module_id)?;
        ensure_template_mode_supported(&*module, mode)?;
        let mapping =
            self.mapping_service
                .load_for_template_mode(&*module, mode, explicit_mapping)?;
        let options = TemplateOptions {
            mode,
            examples,
            protect,
        };
        let catalog_data =
            if mode == TemplateMode::Create && !module.template_catalog_keys().is_empty() {
                let loaded = self.load_cached_catalogs(module.template_catalog_keys())?;
                let synced_at_display = latest_fetched_at(&loaded.cached_entries)
                    .and_then(|ts| format_synced_at_display(&ts));
                module.build_template_catalog_data(&loaded.raw_map, synced_at_display)
            } else {
                None
            };
        make_template_with_catalogs(
            out_path,
            &mapping,
            module.schema(),
            catalog_data.as_ref(),
            options,
        )
    }

    /// Generate an Excel template with optional live catalog synchronization (`exam_objects`,
    /// `provinces_new`, `jobs`) and 24-hour SQLite caching, gracefully falling back to local
    /// cache + built-in 2025 seeds on offline/network/auth errors.
    pub async fn generate_template_async(
        &self,
        module_id: &str,
        out_path: &Path,
        mapping: &MappingConfig,
        options: TemplateOptions,
        catalog_opts: TemplateCatalogOptions,
        token: Option<&str>,
    ) -> Result<TemplateGenerationResult, HsskError> {
        let mut client_storage: Option<ApiClient> = None;
        let mut client_err: Option<HsskError> = None;
        if !catalog_opts.offline
            && let Some(tok) = token.map(str::trim).filter(|t| !t.is_empty())
        {
            let profile = load_profile(&self.settings);
            match ApiClient::new(tok, self.settings.clone(), CancellationToken::new(), None) {
                Ok(client) => {
                    client_storage = Some(client.with_profile(profile.as_ref()));
                }
                Err(err) => {
                    client_err = Some(err);
                }
            }
        }
        let transport_res = match client_err {
            Some(err) => Err(err),
            None => Ok(client_storage.as_mut().map(|c| c as DynTransport<'_>)),
        };
        self.generate_template_internal(
            module_id,
            out_path,
            mapping,
            options,
            catalog_opts,
            transport_res,
        )
        .await
    }

    /// Testable variant of [`Self::generate_template_async`] accepting a caller-provided [`DynTransport`].
    pub async fn generate_template_with_transport(
        &self,
        module_id: &str,
        out_path: &Path,
        mapping: &MappingConfig,
        options: TemplateOptions,
        catalog_opts: TemplateCatalogOptions,
        transport: Option<DynTransport<'_>>,
    ) -> Result<TemplateGenerationResult, HsskError> {
        self.generate_template_internal(
            module_id,
            out_path,
            mapping,
            options,
            catalog_opts,
            Ok(transport),
        )
        .await
    }

    async fn generate_template_internal(
        &self,
        module_id: &str,
        out_path: &Path,
        mapping: &MappingConfig,
        options: TemplateOptions,
        catalog_opts: TemplateCatalogOptions,
        transport_res: Result<Option<DynTransport<'_>>, HsskError>,
    ) -> Result<TemplateGenerationResult, HsskError> {
        let module = self.registry.resolve(module_id)?;
        ensure_template_mode_supported(&*module, options.mode)?;

        let catalog_keys = module.template_catalog_keys();
        if options.mode != TemplateMode::Create || catalog_keys.is_empty() {
            let path =
                make_template_with_catalogs(out_path, mapping, module.schema(), None, options)?;
            return Ok(TemplateGenerationResult {
                path,
                catalog_status: CatalogSyncStatus::NotApplicable,
            });
        }

        let loaded = self.load_cached_catalogs(catalog_keys)?;
        let mut raw_map = loaded.raw_map;
        let cached_entries = loaded.cached_entries;
        let now = Utc::now();
        let live_keys: Vec<&'static str> = catalog_keys
            .iter()
            .copied()
            .filter(|k| is_live_syncable_catalog_key(k))
            .collect();
        let all_live_fresh = !live_keys.is_empty()
            && live_keys.iter().all(|k| {
                cached_entries
                    .get(k)
                    .is_some_and(|e| is_catalog_fresh(e, now))
            });
        let latest_cached_at = latest_fetched_at(&cached_entries);

        let catalog_status = if catalog_opts.offline {
            CatalogSyncStatus::OfflineSeedFallback { reason: None }
        } else if !catalog_opts.refresh_catalogs && all_live_fresh {
            CatalogSyncStatus::CachedFresh {
                fetched_at: latest_cached_at.clone().unwrap_or_else(|| now.to_rfc3339()),
            }
        } else {
            match transport_res {
                Err(err) => {
                    tracing::warn!(error = %err, "catalog sync client unavailable; using fallback");
                    CatalogSyncStatus::OfflineSeedFallback {
                        reason: Some(err.to_string()),
                    }
                }
                Ok(None) => CatalogSyncStatus::OfflineSeedFallback {
                    reason: Some("no active session token".to_string()),
                },
                Ok(Some(transport)) => {
                    let mut synced_count = 0usize;
                    let mut last_synced_at: Option<String> = None;
                    let mut errors: Vec<String> = Vec::new();

                    for key in live_keys {
                        match fetch_live_catalog_json(&mut *transport, key).await {
                            Ok(Some(json)) => {
                                let fetched_at = Utc::now().to_rfc3339();
                                self.store.upsert_catalog(key, &json, &fetched_at)?;
                                raw_map.insert(key.to_string(), json);
                                synced_count += 1;
                                last_synced_at = Some(fetched_at);
                            }
                            Ok(None) => {}
                            Err(err) => {
                                tracing::warn!(
                                    catalog_key = key,
                                    error = %err,
                                    "failed to sync catalog from HSSK API; falling back"
                                );
                                let is_auth = matches!(err, HsskError::AuthExpired(_));
                                errors.push(format!("{key}: {err}"));
                                if is_auth {
                                    break;
                                }
                            }
                        }
                    }

                    if synced_count > 0 && errors.is_empty() {
                        CatalogSyncStatus::SyncedLive {
                            fetched_at: last_synced_at.unwrap_or_else(|| now.to_rfc3339()),
                        }
                    } else if !errors.is_empty() {
                        CatalogSyncStatus::OfflineSeedFallback {
                            reason: Some(errors.join("; ")),
                        }
                    } else {
                        CatalogSyncStatus::OfflineSeedFallback {
                            reason: Some("no catalogs returned from server".to_string()),
                        }
                    }
                }
            }
        };

        let timestamp_for_display = match &catalog_status {
            CatalogSyncStatus::SyncedLive { fetched_at }
            | CatalogSyncStatus::CachedFresh { fetched_at } => Some(fetched_at.as_str()),
            CatalogSyncStatus::OfflineSeedFallback { .. } => latest_cached_at.as_deref(),
            CatalogSyncStatus::NotApplicable => None,
        };
        let synced_at_display = timestamp_for_display.and_then(format_synced_at_display);
        let catalog_data = module.build_template_catalog_data(&raw_map, synced_at_display);
        let path = make_template_with_catalogs(
            out_path,
            mapping,
            module.schema(),
            catalog_data.as_ref(),
            options,
        )?;
        Ok(TemplateGenerationResult {
            path,
            catalog_status,
        })
    }

    fn load_cached_catalogs(
        &self,
        catalog_keys: &[&'static str],
    ) -> Result<LoadedCatalogCache, HsskError> {
        let mut raw_map = HashMap::new();
        let mut cached_entries = HashMap::new();
        for &key in catalog_keys {
            if let Some(entry) = self.store.get_catalog(key)? {
                raw_map.insert(entry.catalog_key.clone(), entry.items_json.clone());
                cached_entries.insert(key, entry);
            }
        }
        Ok(LoadedCatalogCache {
            raw_map,
            cached_entries,
        })
    }

    /// Load cached examination types (`groupType == 3`) from SQLite, falling back to the
    /// built-in seed when missing or empty.
    pub fn load_cached_exam_types(&self) -> Vec<ExamTypeOption> {
        match self.store.get_catalog(CATALOG_KEY_EXAM_TYPES) {
            Ok(Some(entry)) => filter_exam_types_group3(&parse_exam_types_json(&entry.items_json)),
            Ok(None) => builtin_exam_types(),
            Err(err) => {
                tracing::warn!(error = %err, "failed to read cached exam_types; using seed");
                builtin_exam_types()
            }
        }
    }

    /// Synchronize examination types (`groupType == 3`) using a 24-hour SQLite `catalog_cache`,
    /// fetching from `/api/v1/resource/cats-type-examination/get-all` when stale or forced,
    /// and falling back gracefully to cached or built-in seed entries offline or on error.
    pub async fn sync_exam_types_async(
        &self,
        token: Option<&str>,
        force_refresh: bool,
    ) -> Vec<ExamTypeOption> {
        let mut client_storage: Option<ApiClient> = None;
        if let Some(tok) = token.map(str::trim).filter(|t| !t.is_empty()) {
            let profile = load_profile(&self.settings);
            match ApiClient::new(tok, self.settings.clone(), CancellationToken::new(), None) {
                Ok(client) => {
                    client_storage = Some(client.with_profile(profile.as_ref()));
                }
                Err(err) => {
                    tracing::warn!(error = %err, "exam_types sync client unavailable; using fallback");
                }
            }
        }
        self.sync_exam_types_with_transport(
            client_storage.as_mut().map(|c| c as DynTransport<'_>),
            force_refresh,
        )
        .await
    }

    /// Testable variant of [`Self::sync_exam_types_async`] accepting an optional [`DynTransport`].
    pub async fn sync_exam_types_with_transport(
        &self,
        transport: Option<DynTransport<'_>>,
        force_refresh: bool,
    ) -> Vec<ExamTypeOption> {
        let cached = match self.store.get_catalog(CATALOG_KEY_EXAM_TYPES) {
            Ok(entry) => entry,
            Err(err) => {
                tracing::warn!(error = %err, "failed to read cached exam_types");
                None
            }
        };

        let now = Utc::now();
        if !force_refresh
            && let Some(ref entry) = cached
            && is_catalog_fresh(entry, now)
        {
            return filter_exam_types_group3(&parse_exam_types_json(&entry.items_json));
        }

        if let Some(transport) = transport {
            match fetch_live_catalog_json(transport, CATALOG_KEY_EXAM_TYPES).await {
                Ok(Some(json)) => {
                    let fetched_at = Utc::now().to_rfc3339();
                    if let Err(err) =
                        self.store
                            .upsert_catalog(CATALOG_KEY_EXAM_TYPES, &json, &fetched_at)
                    {
                        tracing::warn!(error = %err, "failed to persist exam_types catalog cache");
                    }
                    return filter_exam_types_group3(&parse_exam_types_json(&json));
                }
                Ok(None) => {
                    tracing::warn!("exam_types live fetch returned no payload; using fallback");
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to sync exam_types; using fallback");
                }
            }
        }

        cached
            .as_ref()
            .map(|entry| filter_exam_types_group3(&parse_exam_types_json(&entry.items_json)))
            .unwrap_or_else(builtin_exam_types)
    }

    /// Clear all ledger entries belonging to `module_id` without affecting other modules.
    pub fn reset_module_ledger(&self, module_id: &str) -> Result<(), HsskError> {
        let _ = self.registry.resolve(module_id)?;
        self.store.reset_module(module_id)?;
        Ok(())
    }

    /// Check whether `module_id` has any unconfirmed `pending` ledger entries.
    pub fn has_pending_ledger(&self, module_id: &str) -> Result<bool, HsskError> {
        let _ = self.registry.resolve(module_id)?;
        Ok(self.store.has_pending(module_id)?)
    }

    /// Execute a batch run using a real throttled [`ApiClient`].
    pub async fn run_batch(
        &self,
        req: BatchRunRequest,
        callbacks: Callbacks,
    ) -> Result<RunOutcome, HsskError> {
        let mut run_settings = self.settings.clone();
        if let Some(delay) = req.delay_override {
            if !delay.is_finite() || delay < 0.0 {
                return Err(HsskError::Config(
                    "--delay must be a non-negative finite number".to_string(),
                ));
            }
            run_settings.request_delay = delay;
        }

        let token = match &req.token {
            Some(t) => t.clone(),
            None => SessionService::new(run_settings.clone()).load_valid_token()?,
        };
        let token_exp_unix = req.token_exp_unix.or_else(|| decode_exp(token.as_str()));
        let profile = req.profile.clone().or_else(|| load_profile(&run_settings));

        let mut client = ApiClient::new(
            token.as_str(),
            run_settings.clone(),
            req.cancel.clone(),
            Some(callbacks.on_log.clone()),
        )?
        .with_profile(profile.as_ref());

        let prepared_req = BatchRunRequest {
            token: Some(token),
            token_exp_unix,
            profile,
            ..req
        };
        self.run_batch_internal(prepared_req, run_settings, &mut client, callbacks)
            .await
    }

    /// Execute a batch run using a caller-provided [`DynTransport`] (useful for unit tests).
    pub async fn run_batch_with_transport(
        &self,
        req: BatchRunRequest,
        transport: DynTransport<'_>,
        callbacks: Callbacks,
    ) -> Result<RunOutcome, HsskError> {
        let mut run_settings = self.settings.clone();
        if let Some(delay) = req.delay_override {
            if !delay.is_finite() || delay < 0.0 {
                return Err(HsskError::Config(
                    "--delay must be a non-negative finite number".to_string(),
                ));
            }
            run_settings.request_delay = delay;
        }
        self.run_batch_internal(req, run_settings, transport, callbacks)
            .await
    }

    async fn run_batch_internal(
        &self,
        req: BatchRunRequest,
        run_settings: Settings,
        transport: DynTransport<'_>,
        callbacks: Callbacks,
    ) -> Result<RunOutcome, HsskError> {
        let module = self.registry.resolve(&req.module_id)?;
        ensure_batch_mode_supported(&*module, req.batch_mode)?;
        let mapping = self.mapping_service.load_for_mode(
            &*module,
            req.batch_mode,
            req.explicit_mapping.as_deref(),
        )?;

        let profile = req.profile.or_else(|| load_profile(&run_settings));
        let mut op = module.make_batch_op_with_profile(req.batch_mode, mapping.clone(), profile)?;

        if req.reset_ledger && op.uses_ledger() {
            self.store.reset_module(module.id())?;
        }

        let token_exp_unix = req
            .token_exp_unix
            .or_else(|| req.token.as_ref().and_then(|t| decode_exp(t.as_str())));

        let opts = RunOptions {
            input_path: req.input_path,
            mapping,
            mode: req.execution_mode,
            limit: req.limit,
            settings: run_settings,
            retry_pending: req.retry_pending,
            cancel: req.cancel,
            token_exp_unix,
        };

        BatchRunner::run(
            op.as_mut(),
            module.schema(),
            transport,
            self.store.as_ref(),
            &opts,
            &callbacks,
        )
        .await
    }
}

struct LoadedCatalogCache {
    raw_map: HashMap<String, String>,
    cached_entries: HashMap<&'static str, CachedCatalog>,
}

fn ensure_batch_mode_supported(
    module: &dyn ClinicalModule,
    mode: BatchMode,
) -> Result<(), HsskError> {
    let caps = module.capabilities();
    let supported = match mode {
        BatchMode::Create => caps.supports_create,
        BatchMode::Update => caps.supports_update,
        BatchMode::Delete => caps.supports_delete,
    };
    if !supported {
        return Err(HsskError::Config(format!(
            "module '{}' does not support {} operations",
            module.id(),
            mode.as_kind_str()
        )));
    }
    Ok(())
}

fn ensure_template_mode_supported(
    module: &dyn ClinicalModule,
    mode: TemplateMode,
) -> Result<(), HsskError> {
    let batch_mode = match mode {
        TemplateMode::Create => BatchMode::Create,
        TemplateMode::Update => BatchMode::Update,
        TemplateMode::Delete => BatchMode::Delete,
    };
    ensure_batch_mode_supported(module, batch_mode)
}

fn is_live_syncable_catalog_key(key: &str) -> bool {
    matches!(
        key,
        CATALOG_KEY_EXAM_OBJECTS | CATALOG_KEY_PROVINCES_NEW | CATALOG_KEY_JOBS
    )
}

fn is_catalog_fresh(entry: &CachedCatalog, now: DateTime<Utc>) -> bool {
    let Ok(parsed) = DateTime::parse_from_rfc3339(&entry.fetched_at) else {
        return false;
    };
    let fetched_utc = parsed.with_timezone(&Utc);
    now.signed_duration_since(fetched_utc) < Duration::hours(24)
}

fn latest_fetched_at(entries: &HashMap<&'static str, CachedCatalog>) -> Option<String> {
    entries
        .values()
        .filter_map(|entry| {
            DateTime::parse_from_rfc3339(&entry.fetched_at)
                .ok()
                .map(|dt| (dt.with_timezone(&Utc), entry.fetched_at.clone()))
        })
        .max_by_key(|(utc, _)| *utc)
        .map(|(_, raw)| raw)
}

fn format_synced_at_display(rfc3339: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(rfc3339).ok().map(|dt| {
        dt.with_timezone(&Utc)
            .format("%Y-%m-%d %H:%M UTC")
            .to_string()
    })
}
