//! `medical-history` clinical module ("Lịch sử khám bệnh"): Create / Update / Delete.

pub mod api;
pub mod builder;
pub mod ops;
pub mod schema;
pub mod templates;
pub mod update_builder;

use hssk_jobs::operation::{BatchMode, BatchOperation};
use hssk_platform::auth::ProfileData;
use hssk_platform::errors::HsskError;
use hssk_platform::events::Language;
use hssk_schema::mapping::{MappingConfig, filter_delete_mapping, filter_update_mapping};
use hssk_schema::schema::RecordSchema;

use crate::medical_history::ops::{
    MedicalHistoryCreateOp, MedicalHistoryDeleteOp, MedicalHistoryUpdateOp,
};
use crate::medical_history::schema::MEDICAL_HISTORY_SCHEMA;
use crate::traits::{ClinicalModule, ModuleCapabilities, NavGroup};

const DEFAULT_MAPPING_YAML: &str = include_str!("../../../../config/mapping.example.yaml");
const DEFAULT_UPDATE_OVERLAY_YAML: &str =
    include_str!("../../../../config/mapping.update.example.yaml");

/// Built-in [`ClinicalModule`] implementing HSSK health-checkup history (`medical-history`).
#[derive(Debug, Default, Clone, Copy)]
pub struct MedicalHistoryModule;

impl ClinicalModule for MedicalHistoryModule {
    fn id(&self) -> &'static str {
        "medical-history"
    }

    fn nav_group(&self) -> NavGroup {
        NavGroup::ClinicalWorkflow
    }

    fn display_name(&self, lang: Language) -> &'static str {
        match lang {
            Language::Vi => "Lịch sử khám bệnh",
            Language::En => "Medical History",
        }
    }

    fn description(&self, lang: Language) -> &'static str {
        match lang {
            Language::Vi => "Nhập, cập nhật và xoá hồ sơ lịch sử khám bệnh từ file Excel",
            Language::En => "Create, update, and delete medical history records from Excel",
        }
    }

    fn capabilities(&self) -> ModuleCapabilities {
        ModuleCapabilities {
            supports_create: true,
            supports_update: true,
            supports_delete: true,
            supports_export: false,
            supports_autofill: true,
        }
    }

    fn schema(&self) -> &dyn RecordSchema {
        &MEDICAL_HISTORY_SCHEMA
    }

    fn default_mapping_yaml(&self) -> &'static str {
        DEFAULT_MAPPING_YAML
    }

    fn default_update_overlay_yaml(&self) -> &'static str {
        DEFAULT_UPDATE_OVERLAY_YAML
    }

    fn make_batch_op(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
    ) -> Result<Box<dyn BatchOperation>, HsskError> {
        self.make_batch_op_with_profile(mode, mapping, None)
    }

    fn make_batch_op_with_profile(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
        profile: Option<ProfileData>,
    ) -> Result<Box<dyn BatchOperation>, HsskError> {
        match mode {
            BatchMode::Create => Ok(Box::new(MedicalHistoryCreateOp::new(mapping, profile))),
            BatchMode::Update => {
                let valid = filter_update_mapping(&mapping)?;
                Ok(Box::new(MedicalHistoryUpdateOp::new(valid, profile)))
            }
            BatchMode::Delete => {
                let filtered = filter_delete_mapping(&mapping)?;
                Ok(Box::new(MedicalHistoryDeleteOp::new(filtered)))
            }
        }
    }
}
