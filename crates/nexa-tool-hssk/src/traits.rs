//! Extensible clinical workflow contracts (`ClinicalModule`, `ExportModule`) decoupled from transport and UI.

use nexa_batch::export_runner::ExportJob;
use nexa_batch::operation::{BatchMode, BatchOperation};
use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;
pub use nexa_sdk::GuideSection;
use nexa_tabular::mapping::MappingConfig;
use nexa_tabular::schema::RecordSchema;

use crate::auth::ProfileData;

/// Navigation section grouping used by CLI/GUI module rails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavGroup {
    ClinicalWorkflow,
    Tools,
}

/// Capabilities declared by a [`ClinicalModule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleCapabilities {
    pub supports_create: bool,
    pub supports_update: bool,
    pub supports_delete: bool,
    pub supports_export: bool,
    pub supports_autofill: bool,
}

/// Contract implemented by every clinical batch-entry module (e.g. `health-checkup`).
pub trait ClinicalModule: Send + Sync {
    fn id(&self) -> &'static str;
    fn nav_group(&self) -> NavGroup;
    fn display_name(&self, lang: Language) -> &'static str;
    fn description(&self, lang: Language) -> &'static str;
    fn capabilities(&self) -> ModuleCapabilities;
    fn schema(&self) -> &dyn RecordSchema;
    fn default_mapping_yaml(&self) -> &'static str;
    fn default_update_overlay_yaml(&self) -> &'static str;

    fn make_batch_op(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
    ) -> Result<Box<dyn BatchOperation>, NexaError>;

    /// Construct a [`BatchOperation`] with an optional authenticated facility profile.
    ///
    /// Defaults to ignoring `profile` and delegating to [`ClinicalModule::make_batch_op`].
    fn make_batch_op_with_profile(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
        _profile: Option<ProfileData>,
    ) -> Result<Box<dyn BatchOperation>, NexaError> {
        self.make_batch_op(mode, mapping)
    }

    /// Module-specific user guide sections rendered in the GUI Guide view.
    fn user_guide(&self, _lang: Language) -> &'static [GuideSection] {
        &[]
    }

    /// Optional catalog keys fetched and embedded into 4-row official Excel templates.
    fn template_catalog_keys(&self) -> &'static [&'static str] {
        &[]
    }

    /// Build [`nexa_tabular::excel::template::TemplateCatalogData`] from cached/live raw JSON catalogs.
    fn build_template_catalog_data(
        &self,
        _raw_catalogs: &std::collections::HashMap<String, String>,
        _synced_at_display: Option<String>,
    ) -> Option<nexa_tabular::excel::template::TemplateCatalogData> {
        None
    }
}

/// Extensible contract for future paginated clinical record export modules (e.g. `record-export`).
pub trait ExportModule: Send + Sync {
    fn id(&self) -> &'static str;
    fn nav_group(&self) -> NavGroup;
    fn display_name(&self, lang: Language) -> &'static str;
    fn description(&self, lang: Language) -> &'static str;
    fn schema(&self) -> &dyn RecordSchema;
    fn make_export_job(&self) -> Result<Box<dyn ExportJob>, NexaError>;

    /// Module-specific user guide sections rendered in the GUI Guide view.
    fn user_guide(&self, _lang: Language) -> &'static [GuideSection] {
        &[]
    }

    /// Optional catalog keys fetched and embedded into 4-row official Excel templates.
    fn template_catalog_keys(&self) -> &'static [&'static str] {
        &[]
    }

    /// Build [`nexa_tabular::excel::template::TemplateCatalogData`] from cached/live raw JSON catalogs.
    fn build_template_catalog_data(
        &self,
        _raw_catalogs: &std::collections::HashMap<String, String>,
        _synced_at_display: Option<String>,
    ) -> Option<nexa_tabular::excel::template::TemplateCatalogData> {
        None
    }
}
