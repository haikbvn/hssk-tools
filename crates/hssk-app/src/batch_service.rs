//! High-level batch coordinator: mapping resolution, template generation, ledger reset,
//! `ApiClient` transport, and `BatchRunner` execution.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use hssk_jobs::mode::ExecutionMode;
use hssk_jobs::operation::BatchMode;
use hssk_jobs::runner::{BatchRunner, Callbacks, RunOptions, RunOutcome};
use hssk_modules::traits::ClinicalModule;
use hssk_platform::api::client::ApiClient;
use hssk_platform::api::transport::DynTransport;
use hssk_platform::auth::{ProfileData, decode_exp, load_profile};
use hssk_platform::config::Settings;
use hssk_platform::errors::HsskError;
use hssk_platform::storage::{SqliteStore, StateStore};
use hssk_schema::excel::template::{TemplateMode, make_template};

use crate::mapping_service::MappingProfileService;
use crate::registry::ModuleRegistry;
use crate::session::SessionService;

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
        make_template(module.schema(), &mapping, mode, out_path, examples, protect)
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
