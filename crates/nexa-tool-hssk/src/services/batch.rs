//! High-level HSSK batch coordinator: mapping resolution, template generation, ledger reset,
//! `HsskApiClient` transport, and `BatchRunner` execution.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use nexa_batch::lock::RunLock;
use nexa_batch::mode::ExecutionMode;
use nexa_batch::operation::BatchMode;
use nexa_batch::runner::{BatchRunner, Callbacks, RunOptions, RunOutcome};
use nexa_platform::api::transport::DynTransport;
use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::Msg;
use nexa_platform::secrets::{OsKeyringStore, SecretStore, decode_exp};
use nexa_platform::storage::{
    CachedCatalog, PendingLedgerEntry, PendingMutationOutcome, SqliteStore, StateStore,
    ledger_namespace,
};
use nexa_tabular::excel::coerce::{coerce_row, extract_row_facility_code};
use nexa_tabular::excel::reader;
use nexa_tabular::excel::template::{TemplateMode, TemplateOptions, make_template_with_catalogs};
use nexa_tabular::mapping::MappingConfig;

use crate::api::HsskApiClient;
use crate::auth::{ProfileData, ProfileOutcome, load_profile};
use crate::catalogs::{
    CATALOG_KEY_EXAM_OBJECTS, CATALOG_KEY_EXAM_TYPES, CATALOG_KEY_JOBS, CATALOG_KEY_PROVINCES_NEW,
    ExamTypeOption, builtin_exam_types, fetch_live_catalog_json, filter_exam_types_group3,
    parse_exam_types_json,
};
use crate::config::{HSSK_PROVIDER_ID, HsskConfig};
use crate::services::mapping::HsskMappingService;
use crate::services::pending_review::{PendingResolution, PendingResolutionReport};
use crate::services::registry::ModuleRegistry;
use crate::services::session::HsskSessionService;
use crate::traits::ClinicalModule;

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

/// Result returned by [`HsskBatchService::generate_template_async`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateGenerationResult {
    pub path: PathBuf,
    pub catalog_status: CatalogSyncStatus,
}

/// Parameters for executing a batch job through [`HsskBatchService`].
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
    /// Optional explicit Bearer token; when `None`, loaded via [`HsskSessionService`].
    pub token: Option<Zeroizing<String>>,
    /// Optional decoded JWT `exp` (Unix seconds); inferred from `token` when `None`.
    pub token_exp_unix: Option<i64>,
    /// Optional facility profile; when `None`, loaded from cached HSSK profile metadata.
    pub profile: Option<ProfileData>,
    pub cancel: CancellationToken,
}

/// Coordinates [`ModuleRegistry`], [`HsskMappingService`], [`StateStore`], [`HsskApiClient`],
/// and [`BatchRunner`].
#[derive(Clone)]
pub struct HsskBatchService {
    settings: AppSettings,
    config: HsskConfig,
    registry: ModuleRegistry,
    mapping_service: HsskMappingService,
    store: Arc<dyn StateStore>,
    secrets: Arc<dyn SecretStore>,
}

impl HsskBatchService {
    /// Open the default SQLite WAL store at `settings.db_file()` and built-in modules.
    pub fn open(settings: AppSettings, config: HsskConfig) -> Result<Self, NexaError> {
        let db_path = settings.db_file()?;
        let store = Arc::new(SqliteStore::open(&db_path)?);
        Ok(Self::with_store(
            settings,
            config,
            ModuleRegistry::with_builtin_modules(),
            store,
        ))
    }

    /// Construct an [`HsskBatchService`] with an explicit [`ModuleRegistry`] and [`StateStore`].
    pub fn with_store(
        settings: AppSettings,
        config: HsskConfig,
        registry: ModuleRegistry,
        store: Arc<dyn StateStore>,
    ) -> Self {
        Self::with_backends(settings, config, registry, store, Arc::new(OsKeyringStore))
    }

    /// Construct an [`HsskBatchService`] with explicit [`ModuleRegistry`], [`StateStore`], and [`SecretStore`].
    pub fn with_backends(
        settings: AppSettings,
        config: HsskConfig,
        registry: ModuleRegistry,
        store: Arc<dyn StateStore>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        let mapping_service = HsskMappingService::new(settings.clone());
        Self {
            settings,
            config,
            registry,
            mapping_service,
            store,
            secrets,
        }
    }

    /// Override the [`HsskMappingService`] (e.g. to configure workspace fallback in tests).
    pub fn with_mapping_service(mut self, mapping_service: HsskMappingService) -> Self {
        self.mapping_service = mapping_service;
        self
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn config(&self) -> &HsskConfig {
        &self.config
    }

    pub fn registry(&self) -> &ModuleRegistry {
        &self.registry
    }

    pub fn mapping_service(&self) -> &HsskMappingService {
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
    ) -> Result<PathBuf, NexaError> {
        let module = self.registry.resolve(module_id)?;
        ensure_template_mode_supported(&*module, mode)?;
        let mapping =
            self.mapping_service
                .load_for_template_mode(&*module, mode, explicit_mapping)?;
        let options = TemplateOptions {
            mode,
            examples,
            protect,
            brand_label: Some("HSSK"),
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
    /// `provinces_new`, `jobs`) and 24-hour SQLite caching under namespace `"hssk"`, gracefully
    /// falling back to local cache + built-in 2025 seeds on offline/network/auth errors.
    pub async fn generate_template_async(
        &self,
        module_id: &str,
        out_path: &Path,
        mapping: &MappingConfig,
        options: TemplateOptions,
        catalog_opts: TemplateCatalogOptions,
        token: Option<&str>,
    ) -> Result<TemplateGenerationResult, NexaError> {
        let mut client_storage: Option<HsskApiClient> = None;
        let mut client_err: Option<NexaError> = None;
        if !catalog_opts.offline
            && let Some(tok) = token.map(str::trim).filter(|t| !t.is_empty())
        {
            let profile = load_profile(&self.settings);
            match HsskApiClient::new(tok, self.config.clone(), CancellationToken::new(), None) {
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
    ) -> Result<TemplateGenerationResult, NexaError> {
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
        transport_res: Result<Option<DynTransport<'_>>, NexaError>,
    ) -> Result<TemplateGenerationResult, NexaError> {
        let mut options = options;
        if options.brand_label.is_none() {
            options.brand_label = Some("HSSK");
        }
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
                                self.store.upsert_catalog(
                                    HSSK_PROVIDER_ID,
                                    key,
                                    &json,
                                    &fetched_at,
                                )?;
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
                                let is_auth = matches!(err, NexaError::AuthExpired(_));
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
    ) -> Result<LoadedCatalogCache, NexaError> {
        let mut raw_map = HashMap::new();
        let mut cached_entries = HashMap::new();
        for &key in catalog_keys {
            if let Some(entry) = self.store.get_catalog(HSSK_PROVIDER_ID, key)? {
                raw_map.insert(entry.catalog_key.clone(), entry.items_json.clone());
                cached_entries.insert(key, entry);
            }
        }
        Ok(LoadedCatalogCache {
            raw_map,
            cached_entries,
        })
    }

    /// Load cached examination types (`groupType == 3`) from SQLite (`namespace = "hssk"`),
    /// falling back to the built-in seed when missing or empty.
    pub fn load_cached_exam_types(&self) -> Vec<ExamTypeOption> {
        match self
            .store
            .get_catalog(HSSK_PROVIDER_ID, CATALOG_KEY_EXAM_TYPES)
        {
            Ok(Some(entry)) => filter_exam_types_group3(&parse_exam_types_json(&entry.items_json)),
            Ok(None) => builtin_exam_types(),
            Err(err) => {
                tracing::warn!(error = %err, "failed to read cached exam_types; using seed");
                builtin_exam_types()
            }
        }
    }

    /// Synchronize examination types (`groupType == 3`) using a 24-hour SQLite `catalog_cache`
    /// (`namespace = "hssk"`), fetching from `/api/v1/resource/cats-type-examination/get-all`
    /// when stale or forced, and falling back gracefully to cached or built-in seed entries.
    pub async fn sync_exam_types_async(
        &self,
        token: Option<&str>,
        force_refresh: bool,
    ) -> Vec<ExamTypeOption> {
        let mut client_storage: Option<HsskApiClient> = None;
        if let Some(tok) = token.map(str::trim).filter(|t| !t.is_empty()) {
            let profile = load_profile(&self.settings);
            match HsskApiClient::new(tok, self.config.clone(), CancellationToken::new(), None) {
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
        let cached = match self
            .store
            .get_catalog(HSSK_PROVIDER_ID, CATALOG_KEY_EXAM_TYPES)
        {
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
                    if let Err(err) = self.store.upsert_catalog(
                        HSSK_PROVIDER_ID,
                        CATALOG_KEY_EXAM_TYPES,
                        &json,
                        &fetched_at,
                    ) {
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

    /// Clear all ledger entries belonging to `module_id` (`"hssk:<module_id>"`) without
    /// affecting other tools or workflows.
    pub fn reset_module_ledger(&self, module_id: &str) -> Result<(), NexaError> {
        let _lock = RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?;
        self.store
            .reset_namespace(&self.module_ledger_namespace(module_id)?)?;
        Ok(())
    }

    /// Check whether `module_id` (`"hssk:<module_id>"`) has any unconfirmed `pending` ledger entries.
    pub fn has_pending_ledger(&self, module_id: &str) -> Result<bool, NexaError> {
        Ok(self
            .store
            .has_pending(&self.module_ledger_namespace(module_id)?)?)
    }

    fn module_ledger_namespace(&self, module_id: &str) -> Result<String, NexaError> {
        let module = self.registry.resolve(module_id)?;
        Ok(ledger_namespace(HSSK_PROVIDER_ID, module.id()))
    }

    pub fn list_pending_ledger(
        &self,
        module_id: &str,
    ) -> Result<Vec<PendingLedgerEntry>, NexaError> {
        Ok(self
            .store
            .list_pending(&self.module_ledger_namespace(module_id)?)?)
    }

    pub fn pending_ledger_count(&self, module_id: &str) -> Result<usize, NexaError> {
        Ok(self
            .store
            .count_pending(&self.module_ledger_namespace(module_id)?)?)
    }

    pub fn resolve_pending_done(
        &self,
        module_id: &str,
        dedup_key: &str,
        entity_id: Option<&str>,
        record_id: Option<&str>,
    ) -> Result<PendingMutationOutcome, NexaError> {
        let _lock = RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?;
        let ns = self.module_ledger_namespace(module_id)?;
        Ok(self.store.resolve_pending_done(
            &ns,
            dedup_key,
            entity_id,
            record_id,
            pending_resolution_time(),
        )?)
    }

    pub fn clear_pending_entry(
        &self,
        module_id: &str,
        dedup_key: &str,
    ) -> Result<PendingMutationOutcome, NexaError> {
        let _lock = RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?;
        Ok(self
            .store
            .clear_pending_entry(&self.module_ledger_namespace(module_id)?, dedup_key)?)
    }

    /// Apply confirmed decisions only to the same attempts the operator reviewed.
    /// Hold one lock for both the fresh snapshot and writes. Report partial results
    /// if a storage error stops a multi-entry apply.
    pub fn apply_pending_resolutions(
        &self,
        module_id: &str,
        resolutions: &[(PendingLedgerEntry, PendingResolution)],
    ) -> Result<PendingResolutionReport, NexaError> {
        let _lock = RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?;
        let ns = self.module_ledger_namespace(module_id)?;
        let pending = self.store.list_pending(&ns)?;
        let mut current: HashMap<_, _> = pending
            .iter()
            .map(|entry| (entry.dedup_key.as_str(), entry))
            .collect();
        let mut report = PendingResolutionReport::default();
        for (reviewed, resolution) in resolutions {
            let key = reviewed.dedup_key.as_str();
            if current.remove(key) != Some(reviewed) {
                report.stale += 1;
                continue;
            }
            let outcome = match resolution {
                PendingResolution::MarkDone {
                    entity_id,
                    record_id,
                } => self.store.resolve_pending_done(
                    &ns,
                    key,
                    entity_id.as_deref(),
                    record_id.as_deref(),
                    pending_resolution_time(),
                ),
                PendingResolution::AllowRetry => self.store.clear_pending_entry(&ns, key),
            };
            match outcome {
                Ok(PendingMutationOutcome::Applied) => report.applied += 1,
                Ok(PendingMutationOutcome::NotPending) => report.stale += 1,
                Err(error) => {
                    report.failure = Some(error);
                    break;
                }
            }
        }
        Ok(report)
    }

    /// Execute a batch run using a real throttled [`HsskApiClient`].
    pub async fn run_batch(
        &self,
        req: BatchRunRequest,
        callbacks: Callbacks,
    ) -> Result<RunOutcome, NexaError> {
        let mut run_config = self.config.clone();
        if let Some(delay) = req.delay_override {
            if !delay.is_finite() || delay < 0.0 {
                return Err(NexaError::Config(
                    "--delay must be a non-negative finite number".to_string(),
                ));
            }
            run_config.http.request_delay = delay;
        }

        let session_svc = HsskSessionService::with_secret_store(
            self.settings.clone(),
            run_config.clone(),
            self.secrets.clone(),
        );
        let token = match &req.token {
            Some(t) => t.clone(),
            None => session_svc.load_valid_token()?,
        };
        let token_exp_unix = req.token_exp_unix.or_else(|| decode_exp(token.as_str()));
        let cached_profile = if req.profile.as_ref().is_some_and(profile_has_facility) {
            None
        } else {
            session_svc.load_cached_profile()
        };
        let profile = if let Some(p) = req.profile.clone().filter(profile_has_facility) {
            Some(p)
        } else if let Some(p) = cached_profile.clone().filter(profile_has_facility) {
            Some(p)
        } else {
            let fallback_profile = req.profile.clone().or(cached_profile);
            match session_svc.refresh_profile(token.as_str()).await {
                Ok(ProfileOutcome::Loaded(refreshed)) if profile_has_facility(&refreshed) => {
                    Some(refreshed)
                }
                Ok(ProfileOutcome::Loaded(_)) => {
                    tracing::warn!(
                        "refreshed facility profile still lacks healthfacilities_id before batch run"
                    );
                    fallback_profile
                }
                Ok(ProfileOutcome::Unavailable { reason }) => {
                    tracing::warn!(reason = %reason, "facility profile unavailable before batch run");
                    fallback_profile
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to hydrate facility profile before batch run");
                    fallback_profile
                }
            }
        };

        let mut client = HsskApiClient::new(
            token.as_str(),
            run_config.clone(),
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
        self.run_batch_internal(prepared_req, run_config, &mut client, callbacks)
            .await
    }

    /// Execute a batch run using a caller-provided [`DynTransport`] (useful for unit tests).
    pub async fn run_batch_with_transport(
        &self,
        req: BatchRunRequest,
        transport: DynTransport<'_>,
        callbacks: Callbacks,
    ) -> Result<RunOutcome, NexaError> {
        let mut run_config = self.config.clone();
        if let Some(delay) = req.delay_override {
            if !delay.is_finite() || delay < 0.0 {
                return Err(NexaError::Config(
                    "--delay must be a non-negative finite number".to_string(),
                ));
            }
            run_config.http.request_delay = delay;
        }
        self.run_batch_internal(req, run_config, transport, callbacks)
            .await
    }

    async fn run_batch_internal(
        &self,
        req: BatchRunRequest,
        run_config: HsskConfig,
        transport: DynTransport<'_>,
        callbacks: Callbacks,
    ) -> Result<RunOutcome, NexaError> {
        let module = self.registry.resolve(&req.module_id)?;
        ensure_batch_mode_supported(&*module, req.batch_mode)?;
        let mapping = self.mapping_service.load_for_mode(
            &*module,
            req.batch_mode,
            req.explicit_mapping.as_deref(),
        )?;

        let profile = req.profile.or_else(|| load_profile(&self.settings));
        if req.batch_mode == BatchMode::Create && !req.execution_mode.is_dry_run() {
            let has_account_facility = profile.as_ref().is_some_and(profile_has_facility);
            if !has_account_facility
                && workbook_has_populated_facility_column(
                    &req.input_path,
                    &mapping,
                    &*module,
                    req.limit,
                )?
            {
                return Err(NexaError::Config(
                    "cannot verify Column DC (Mã Cơ sở KCB thực hiện khám*) in live mode \
                     because the signed-in account's facility profile is unavailable; \
                     retry profile hydration or sign in again"
                        .to_string(),
                ));
            }
        }
        let mut op = module.make_batch_op_with_profile(req.batch_mode, mapping.clone(), profile)?;

        let token_exp_unix = req
            .token_exp_unix
            .or_else(|| req.token.as_ref().and_then(|t| decode_exp(t.as_str())));

        let opts = RunOptions {
            input_path: req.input_path,
            mapping,
            mode: req.execution_mode,
            limit: req.limit,
            settings: self.settings.clone(),
            throttle: run_config.http,
            retry_pending: req.retry_pending,
            reset_ledger: req.reset_ledger,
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

fn profile_has_facility(p: &ProfileData) -> bool {
    p.healthfacilities_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
}

fn pending_resolution_time() -> f64 {
    Utc::now().timestamp_micros() as f64 / 1_000_000.0
}

fn workbook_has_populated_facility_column(
    input_path: &Path,
    mapping: &MappingConfig,
    module: &dyn ClinicalModule,
    limit: Option<usize>,
) -> Result<bool, NexaError> {
    let mut rows = reader::read_rows::<fn(Msg)>(input_path, mapping, None)?;
    if let Some(lim) = limit {
        rows.truncate(lim);
    }
    let schema = module.schema();
    Ok(rows.iter().any(|raw| {
        let coerced = coerce_row(raw, mapping, schema);
        extract_row_facility_code(&coerced, Some("healthfacilitiesId")).is_some()
    }))
}

struct LoadedCatalogCache {
    raw_map: HashMap<String, String>,
    cached_entries: HashMap<&'static str, CachedCatalog>,
}

fn ensure_batch_mode_supported(
    module: &dyn ClinicalModule,
    mode: BatchMode,
) -> Result<(), NexaError> {
    let caps = module.capabilities();
    let supported = match mode {
        BatchMode::Create => caps.supports_create,
        BatchMode::Update => caps.supports_update,
        BatchMode::Delete => caps.supports_delete,
    };
    if !supported {
        return Err(NexaError::Config(format!(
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
) -> Result<(), NexaError> {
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
