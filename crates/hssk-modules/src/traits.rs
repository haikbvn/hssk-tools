//! Extensible module contracts (`ClinicalModule`, `ExportModule`) decoupled from transport and UI.

use hssk_jobs::export_runner::ExportJob;
use hssk_jobs::operation::{BatchMode, BatchOperation};
use hssk_platform::auth::ProfileData;
use hssk_platform::errors::HsskError;
use hssk_platform::events::Language;
use hssk_schema::mapping::MappingConfig;
use hssk_schema::schema::RecordSchema;

/// Navigation section grouping used by CLI/GUI module rails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavGroup {
    ClinicalWorkflow,
    Tools,
}

/// A single titled section of module-specific user guide documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuideSection {
    pub heading: &'static str,
    pub body: &'static str,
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

/// Contract implemented by every clinical batch-entry module (e.g. `medical-history`).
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
    ) -> Result<Box<dyn BatchOperation>, HsskError>;

    /// Construct a [`BatchOperation`] with an optional authenticated facility profile.
    ///
    /// Defaults to ignoring `profile` and delegating to [`ClinicalModule::make_batch_op`].
    fn make_batch_op_with_profile(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
        _profile: Option<ProfileData>,
    ) -> Result<Box<dyn BatchOperation>, HsskError> {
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

    /// Build [`hssk_schema::excel::template::TemplateCatalogData`] from cached/live raw JSON catalogs.
    fn build_template_catalog_data(
        &self,
        _raw_catalogs: &std::collections::HashMap<String, String>,
        _synced_at_display: Option<String>,
    ) -> Option<hssk_schema::excel::template::TemplateCatalogData> {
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
    fn make_export_job(&self) -> Result<Box<dyn ExportJob>, HsskError>;

    /// Module-specific user guide sections rendered in the GUI Guide view.
    fn user_guide(&self, _lang: Language) -> &'static [GuideSection] {
        &[]
    }

    /// Optional catalog keys fetched and embedded into 4-row official Excel templates.
    fn template_catalog_keys(&self) -> &'static [&'static str] {
        &[]
    }

    /// Build [`hssk_schema::excel::template::TemplateCatalogData`] from cached/live raw JSON catalogs.
    fn build_template_catalog_data(
        &self,
        _raw_catalogs: &std::collections::HashMap<String, String>,
        _synced_at_display: Option<String>,
    ) -> Option<hssk_schema::excel::template::TemplateCatalogData> {
        None
    }
}
