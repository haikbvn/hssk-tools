//! `health-checkup` clinical module ("Kết quả khám sức khỏe"): periodic checkup import and record-only delete.

pub mod api;
pub mod builder;
pub mod ops;
pub mod schema;

use hssk_jobs::operation::{BatchMode, BatchOperation};
use hssk_platform::auth::ProfileData;
use hssk_platform::errors::HsskError;
use hssk_platform::events::Language;
use hssk_schema::mapping::{MappingConfig, filter_delete_mapping};
use hssk_schema::schema::RecordSchema;

use crate::health_checkup::ops::{HealthCheckupCreateOp, HealthCheckupDeleteOp};
use crate::health_checkup::schema::HEALTH_CHECKUP_SCHEMA;
use crate::traits::{ClinicalModule, GuideSection, ModuleCapabilities, NavGroup};

const DEFAULT_MAPPING_YAML: &str =
    include_str!("../../../../config/health-checkup/mapping.example.yaml");
const DEFAULT_UPDATE_OVERLAY_YAML: &str =
    include_str!("../../../../config/health-checkup/mapping.update.example.yaml");

const USER_GUIDE_VI: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Mẫu Excel Khám sức khỏe & Cấu trúc sạch",
        body: "• Bấm 'Mẫu Excel…' để xuất bảng tính .xlsx gồm các nhóm Hành chính, Thể lực, Lâm sàng/CLS và Kết luận (chỉ có cột STT tự động, không lặp Họ tên/Ngày sinh/Giới tính).\n• Xoá 2 dòng ví dụ nền vàng trước khi chạy thật; hệ thống tự nhận diện cả mẫu 3 hàng lẫn file failed_rows.xlsx 1 hàng.\n• Chỉnh sửa tiêu đề cột hoặc giá trị mặc định trong thẻ 'Cấu hình' (mapping.yaml).",
    },
    GuideSection {
        heading: "2 · Đối chiếu bệnh nhân & Tạo hồ sơ công dân mới",
        body: "• Mặc định (allow_create_patient: false), hệ thống tìm kiếm chính xác theo 'Số CCCD / Mã định danh' (hỗ trợ trường identification / citizenIdentification); nếu không khớp duy nhất sẽ báo NO_PATIENT hoặc MULTI_MATCH.\n• Bật search.allow_create_patient: true trong mapping.yaml nếu muốn tự tạo công dân mới kèm tra cứu danh mục Tỉnh/TP, Phường/Xã (mô hình 2025) và Nghề nghiệp.",
    },
    GuideSection {
        heading: "3 · Cân nặng/Chiều cao bằng 0, Phân loại & Tra cứu ICD-10",
        body: "• Cân nặng hoặc chiều cao <= 0 chỉ hiện cảnh báo nhẹ và tự gửi null (BMI tự động đưa về null, không gửi BMI = 0).\n• Phân loại thể lực / sức khỏe / chuyên khoa chấp nhận 1–5, I–V, Loại 1–5; mã bệnh ICD-10 (VD: Z00.0) được tra cứu chính xác theo codeVi và cache suốt lượt chạy.",
    },
    GuideSection {
        heading: "4 · Dry-run, Sổ cái hssk.db, Tự điền Mã hồ sơ & Xoá hồ sơ",
        body: "• Luôn kiểm tra bằng 'Validate' và 'Dry-run' trước khi gửi thật; khi tắt Dry-run nên đặt Limit = 1 để kiểm tra 1 hồ sơ trên cổng HSSK trước.\n• Sổ cái chống trùng trong hssk.db ghi trạng thái pending trước khi gọi API và chỉ đánh dấu done khi server không trả về mã lỗi (kể cả code = 10000).\n• Chế độ Xoá (Delete) chỉ xoá hồ sơ khám ('Mã hồ sơ' / medicalRecordId, giữ nguyên công dân) và hỗ trợ 'Tự điền Mã hồ sơ' (Autofill) ngoại tuyến từ hssk.db.",
    },
];

const USER_GUIDE_EN: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Clean Health Checkup Excel Template",
        body: "• Click 'Template…' to export a structured .xlsx workbook across Admin, Physical, Clinical/Lab, and Conclusion sections (auto STT only, without duplicate Name/DOB/Gender columns).\n• Delete the 2 yellow example rows before running live; both 3-row templates and 1-row failed_rows.xlsx workbooks are detected automatically.\n• Customize column headers or defaults in the Config tab (mapping.yaml).",
    },
    GuideSection {
        heading: "2 · Exact Patient Matching vs. New Citizen Creation",
        body: "• By default (allow_create_patient: false), patients are matched strictly by 'Số CCCD / Mã định danh' (including identification / citizenIdentification); missing or ambiguous matches report NO_PATIENT or MULTI_MATCH.\n• Set search.allow_create_patient: true in mapping.yaml to create new citizen profiles using 2025 province/ward and occupation catalogs.",
    },
    GuideSection {
        heading: "3 · Zero Weight/Height, Grades & ICD-10 Lookup",
        body: "• Weight or height <= 0 emits a non-fatal warning and serializes as null (forcing BMI to null so 0 is never sent).\n• Classification grades accept 1–5, I–V, or Loại 1–5; ICD-10 codes (e.g. Z00.0) are resolved via codeVi and cached for the run.",
    },
    GuideSection {
        heading: "4 · Dry-Run, hssk.db Ledger, Autofill & Record-Only Delete",
        body: "• Always run Validate and Dry-run first, then test with Limit = 1 before committing a full batch.\n• The SQLite ledger in hssk.db writes pending before sending and marks done only on confirmed API success (rejecting code = 10000 even on HTTP 200).\n• Delete mode deletes only the checkup record by 'Mã hồ sơ' (medicalRecordId, keeping the citizen intact) and supports offline 'Autofill Mã hồ sơ' from hssk.db.",
    },
];

/// Built-in [`ClinicalModule`] implementing periodic health checkup imports (`health-checkup`).
#[derive(Debug, Default, Clone, Copy)]
pub struct HealthCheckupModule;

impl ClinicalModule for HealthCheckupModule {
    fn id(&self) -> &'static str {
        "health-checkup"
    }

    fn nav_group(&self) -> NavGroup {
        NavGroup::ClinicalWorkflow
    }

    fn display_name(&self, lang: Language) -> &'static str {
        match lang {
            Language::Vi => "Kết quả khám sức khỏe",
            Language::En => "Health Checkup Results",
        }
    }

    fn description(&self, lang: Language) -> &'static str {
        match lang {
            Language::Vi => "Nhập kết quả khám sức khỏe định kỳ từ file Excel",
            Language::En => "Import periodic health checkup results from Excel",
        }
    }

    fn capabilities(&self) -> ModuleCapabilities {
        ModuleCapabilities {
            supports_create: true,
            supports_update: false,
            supports_delete: true,
            supports_export: false,
            supports_autofill: true,
        }
    }

    fn schema(&self) -> &dyn RecordSchema {
        &HEALTH_CHECKUP_SCHEMA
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
            BatchMode::Create => Ok(Box::new(HealthCheckupCreateOp::new(mapping, profile))),
            BatchMode::Delete => {
                let filtered = filter_delete_mapping(&mapping)?;
                Ok(Box::new(HealthCheckupDeleteOp::new(filtered)))
            }
            BatchMode::Update => Err(HsskError::Config(format!(
                "module '{}' does not support {} operations",
                self.id(),
                mode.as_kind_str()
            ))),
        }
    }

    fn user_guide(&self, lang: Language) -> &'static [GuideSection] {
        match lang {
            Language::Vi => USER_GUIDE_VI,
            Language::En => USER_GUIDE_EN,
        }
    }

    fn template_catalog_keys(&self) -> &'static [&'static str] {
        crate::catalogs::HEALTH_CHECKUP_CATALOG_KEYS
    }

    fn build_template_catalog_data(
        &self,
        raw_catalogs: &std::collections::HashMap<String, String>,
        synced_at_display: Option<String>,
    ) -> Option<hssk_schema::excel::template::TemplateCatalogData> {
        Some(crate::catalogs::build_template_catalogs(
            raw_catalogs,
            synced_at_display,
        ))
    }
}
