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
use crate::traits::{ClinicalModule, GuideSection, ModuleCapabilities, NavGroup};

const DEFAULT_MAPPING_YAML: &str = include_str!("../../../../config/mapping.example.yaml");
const DEFAULT_UPDATE_OVERLAY_YAML: &str =
    include_str!("../../../../config/mapping.update.example.yaml");

const USER_GUIDE_VI: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Mẫu Excel 75 trường & Định dạng dữ liệu",
        body: "• Bấm 'Mẫu Excel…' để xuất bảng tính .xlsx 75 trường khớp với chế độ đang chọn (Tạo mới, Cập nhật hoặc Xoá). Xoá 2 dòng ví dụ nền vàng trước khi đẩy dữ liệu thật.\n• Cột 'Mã định danh' là khoá tìm kiếm bệnh nhân (số CCCD hoặc số thẻ BHYT).\n• Ngày tháng dùng định dạng dd/MM/yyyy (có thể kèm giờ); số thập phân chấp nhận dấu phẩy kiểu Việt Nam (36,8) hoặc dấu chấm (36.8); cột BMI để trống để tự tính từ chiều cao và cân nặng.\n• Kéo thả trực tiếp file .xlsx hoặc .xlsm vào vùng làm việc để nạp dữ liệu.",
    },
    GuideSection {
        heading: "2 · Chế độ Tạo mới, Cập nhật & Xoá",
        body: "• Tạo mới (Create): yêu cầu Mã cơ sở y tế (CSYT) từ hồ sơ đăng nhập hoặc mapping.yaml, đồng thời ghi sổ cái chống trùng ghi trước (write-ahead) trong cơ sở dữ liệu SQLite cục bộ (hssk.db).\n• Cập nhật (Update): dùng cột 'Mã hồ sơ' (medicalRecordId) theo mapping.update.yaml để tải chi tiết hồ sơ hiện có và chỉ ghi đè các ô không trống trong Excel.\n• Xoá (Delete): chỉ cần 2 cột 'Mã định danh' và 'Mã hồ sơ', kiểm tra hồ sơ tồn tại rồi xoá vĩnh viễn trên cổng HSSK.",
    },
    GuideSection {
        heading: "3 · Tự điền Mã hồ sơ ngoại tuyến (Autofill)",
        body: "• Ở chế độ Cập nhật hoặc Xoá, bấm 'Tự điền Mã hồ sơ' để đối chiếu ngoại tuyến các ô 'Mã hồ sơ' đang trống với sổ cái các lần tạo hồ sơ đã lưu trong hssk.db.\n• Tệp Excel gốc không bao giờ bị sửa đổi — kết quả được ghi sang bản sao mới <stem>_autofilled.xlsx để bạn kiểm tra hoặc nạp thẳng vào vùng làm việc.",
    },
    GuideSection {
        heading: "4 · Cấu hình mặc định hồ sơ & Ánh xạ cột (Cấu hình)",
        body: "• Mở thẻ 'Cấu hình' ngay trong công cụ này để chỉnh giá trị mặc định defaults.medicalRecordInfo và normal_desc_value (giá trị từng ô trong Excel luôn được ưu tiên).\n• Bạn cũng có thể mở trực tiếp mapping.yaml hoặc mapping.update.yaml để chỉnh tên cột Excel của phòng khám, sau đó bấm tải lại mapping để áp dụng ngay.",
    },
];

const USER_GUIDE_EN: &[GuideSection] = &[
    GuideSection {
        heading: "1 · 75-Field Excel Template & Formatting",
        body: "• Click 'Template…' to export a 75-field .xlsx workbook matching the active mode (Create, Update, or Delete). Delete the 2 yellow example rows before running live.\n• 'Mã định danh' is the patient lookup key (CCCD citizen ID or BHYT health insurance card).\n• Dates use dd/MM/yyyy (time optional); decimals accept Vietnamese commas (36,8) or dots (36.8); leave BMI blank so it auto-calculates from height and weight.\n• Drag and drop any .xlsx or .xlsm workbook directly onto the workspace.",
    },
    GuideSection {
        heading: "2 · Create, Update & Delete Modes",
        body: "• Create: requires an active Health Facility ID (CSYT) and uses the SQLite write-ahead deduplication ledger in hssk.db to prevent duplicate records.\n• Update: uses 'Mã hồ sơ' (medicalRecordId) via mapping.update.yaml to fetch each existing record and overlay only non-blank Excel cells.\n• Delete: requires only 'Mã định danh' and 'Mã hồ sơ', verifies the target record, and permanently deletes it.",
    },
    GuideSection {
        heading: "3 · Offline Record ID Autofill",
        body: "• In Update or Delete mode, click 'Autofill Record IDs' ('Tự điền Mã hồ sơ') to look up blank 'Mã hồ sơ' cells against local hssk.db history from prior Create runs.\n• Your original workbook is never mutated — matched IDs are written to a new copy named <stem>_autofilled.xlsx.",
    },
    GuideSection {
        heading: "4 · Record Defaults & Column Mapping (Config tab)",
        body: "• Open this tool's 'Config' pill tab to edit defaults.medicalRecordInfo and normal_desc_value (per-row Excel values always take precedence).\n• Open mapping.yaml or mapping.update.yaml directly from the Config tab to adjust Excel column headers, then reload mappings after editing.",
    },
];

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

    fn user_guide(&self, lang: Language) -> &'static [GuideSection] {
        match lang {
            Language::Vi => USER_GUIDE_VI,
            Language::En => USER_GUIDE_EN,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_guide_returns_four_clean_bilingual_sections() {
        let module = MedicalHistoryModule;
        for lang in [Language::Vi, Language::En] {
            let sections = module.user_guide(lang);
            assert_eq!(sections.len(), 4, "expected 4 guide sections for {lang:?}");

            let mut combined = String::new();
            for sec in sections {
                assert!(!sec.heading.trim().is_empty());
                assert!(!sec.body.trim().is_empty());
                combined.push_str(sec.heading);
                combined.push('\n');
                combined.push_str(sec.body);
                combined.push('\n');
            }

            let lower = combined.to_ascii_lowercase();
            for forbidden in ["playwright", "chromium", "polar", "ledger.jsonl"] {
                assert!(
                    !lower.contains(forbidden),
                    "obsolete term '{forbidden}' found in {lang:?} user_guide"
                );
            }
            assert!(
                combined.contains("hssk.db"),
                "expected hssk.db mention in {lang:?} user_guide"
            );
            assert!(
                combined.contains("mapping.yaml"),
                "expected mapping.yaml mention in {lang:?} user_guide"
            );
        }
    }
}
