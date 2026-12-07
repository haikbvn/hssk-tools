//! Application-level HSSK services and [`HsskToolRuntime`] facade.

pub mod autofill;
pub mod batch;
pub mod export_presets;
pub mod mapping;
pub mod pending_review;
pub mod registry;
pub mod session;
pub mod validation;

use nexa_sdk::ToolContext;

use crate::config::HsskConfig;

pub use autofill::{
    AutofillSummary, HsskAutofillService, MEDICAL_RECORDS_GET_ALL_PATH,
    default_autofilled_output_path,
};
pub use batch::{
    BatchRunRequest, CatalogSyncStatus, HsskBatchService, TemplateCatalogOptions,
    TemplateGenerationResult,
};
pub use export_presets::HsskExportPresetService;
pub use mapping::{HsskMappingService, MappingSource, ResolvedMapping};
pub use pending_review::{
    HsskPendingReviewService, PendingCheckAbort, PendingCheckReport, PendingResolution,
    PendingResolutionReport, PendingReviewItem, PortalCheckStatus,
};
pub use registry::{DEFAULT_MODULE_ID, ModuleRegistry};
pub use session::{
    FacilityReadiness, FacilitySource, HsskSessionService, RestoredSession,
    check_facility_readiness, extract_mapping_default_facility_from_config,
    has_resolved_facility_id, resolve_facility_id,
};
pub use validation::{HsskValidationService, ValidationReport};

/// Runtime container wiring [`ToolContext`] and [`HsskConfig`] into all HSSK services.
#[derive(Clone)]
pub struct HsskToolRuntime {
    ctx: ToolContext,
    config: HsskConfig,
    registry: ModuleRegistry,
    session: HsskSessionService,
    mapping: HsskMappingService,
    validation: HsskValidationService,
    batch: HsskBatchService,
    pending_review: HsskPendingReviewService,
    autofill: HsskAutofillService,
    export_presets: HsskExportPresetService,
}

impl HsskToolRuntime {
    /// Assemble an [`HsskToolRuntime`] over the shared [`ToolContext`] and [`HsskConfig`].
    pub fn new(ctx: ToolContext, config: HsskConfig) -> Self {
        let registry = ModuleRegistry::with_builtin_modules();
        let session = HsskSessionService::with_secret_store(
            ctx.settings.clone(),
            config.clone(),
            ctx.secrets.clone(),
        );
        let mapping = HsskMappingService::new(ctx.settings.clone());
        let validation = HsskValidationService;
        let batch = HsskBatchService::with_backends(
            ctx.settings.clone(),
            config.clone(),
            registry.clone(),
            ctx.store.clone(),
            ctx.secrets.clone(),
        )
        .with_mapping_service(mapping.clone());
        let autofill = HsskAutofillService::with_secret_store(
            ctx.store.clone(),
            mapping.clone(),
            config.clone(),
            ctx.secrets.clone(),
        );
        let pending_review = HsskPendingReviewService::new(batch.clone(), session.clone());
        let export_presets = HsskExportPresetService::new(ctx.store.clone());

        Self {
            ctx,
            config,
            registry,
            session,
            mapping,
            validation,
            batch,
            pending_review,
            autofill,
            export_presets,
        }
    }

    pub fn context(&self) -> &ToolContext {
        &self.ctx
    }

    pub fn config(&self) -> &HsskConfig {
        &self.config
    }

    pub fn registry(&self) -> &ModuleRegistry {
        &self.registry
    }

    pub fn session_service(&self) -> &HsskSessionService {
        &self.session
    }

    pub fn mapping_service(&self) -> &HsskMappingService {
        &self.mapping
    }

    pub fn validation_service(&self) -> &HsskValidationService {
        &self.validation
    }

    pub fn batch_service(&self) -> &HsskBatchService {
        &self.batch
    }

    pub fn pending_review_service(&self) -> &HsskPendingReviewService {
        &self.pending_review
    }

    pub fn autofill_service(&self) -> &HsskAutofillService {
        &self.autofill
    }

    pub fn export_preset_service(&self) -> &HsskExportPresetService {
        &self.export_presets
    }
}
