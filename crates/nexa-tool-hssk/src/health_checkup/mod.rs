//! `health-checkup` clinical module ("Kết quả khám sức khỏe"): periodic checkup import and record-only delete.

pub mod api;
pub mod builder;
pub mod ops;
pub mod schema;

use nexa_batch::operation::{BatchMode, BatchOperation};
use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;
use nexa_tabular::mapping::{MappingConfig, filter_delete_mapping};
use nexa_tabular::schema::RecordSchema;

use crate::auth::ProfileData;
use crate::health_checkup::ops::{HealthCheckupCreateOp, HealthCheckupDeleteOp};
use crate::health_checkup::schema::HEALTH_CHECKUP_SCHEMA;
use crate::traits::{ClinicalModule, GuideSection, ModuleCapabilities, NavGroup};

const DEFAULT_MAPPING_YAML: &str =
    include_str!("../../../../config/hssk/health-checkup/mapping.example.yaml");
const DEFAULT_UPDATE_OVERLAY_YAML: &str =
    include_str!("../../../../config/hssk/health-checkup/mapping.update.example.yaml");

const USER_GUIDE_VI: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Mẫu Excel 107 cột (4 hàng tiêu đề) & Danh mục",
        body: "• Bấm 'Mẫu Excel…' để xuất bảng tính .xlsx 4 hàng tiêu đề, 107 cột gồm 5 phần (I. Thông tin hành chính, II. Khám thể lực, III. Khám lâm sàng, IV. Kết quả cận lâm sàng, V. Kết luận) kèm 3 sheet danh mục ('DM Mã đối tượng KSK', 'DM Địa chỉ', 'DM Nghề nghiệp') và dropdown chọn chặt 1–5 cho các cột phân loại.\n• Xoá 2 dòng ví dụ nền trắng/sọc nhạt (dòng 5–6) trước khi chạy thật; hệ thống tự nhận diện mẫu 4 hàng chuẩn, mẫu 3 hàng cũ và file failed_rows.xlsx 1 hàng.\n• Chỉnh sửa tên cột Excel hoặc giá trị mặc định (hình thức khám, giờ khám, lý do khám…) trong thẻ 'Cấu hình' (mapping.yaml).",
    },
    GuideSection {
        heading: "2 · Đối chiếu bệnh nhân, Cột DC & Tạo công dân mới",
        body: "• Mặc định (allow_create_patient: false), hệ thống tìm kiếm chính xác theo 'Số CCCD/Mã định danh công dân*' (hỗ trợ identification / citizenIdentification); nếu không khớp duy nhất sẽ báo NO_PATIENT hoặc MULTI_MATCH.\n• Cột DC ('Mã Cơ sở KCB thực hiện khám*') bị khoá theo tài khoản: để trống sẽ tự lấy mã CSYT đang đăng nhập; nếu nhập phải khớp đúng mã CSYT của tài khoản, nếu lệch dòng sẽ bị chặn ngay trước khi gọi API.\n• Bật search.allow_create_patient: true trong mapping.yaml nếu muốn tự tạo công dân mới kèm tra cứu danh mục Tỉnh/TP, Phường/Xã (mô hình 2025) và Nghề nghiệp.",
    },
    GuideSection {
        heading: "3 · Cân nặng/Chiều cao bằng 0, Phân loại & Tra cứu ICD-10",
        body: "• Cân nặng hoặc chiều cao <= 0 chỉ hiện cảnh báo nhẹ và tự gửi null (BMI tự động đưa về null, không gửi BMI = 0).\n• Phân loại thể lực / sức khỏe / chuyên khoa dùng dropdown chặt 1–5 (cũng chấp nhận I–V hoặc Loại 1–5 khi nhập); mã bệnh ICD-10 (VD: Z00.0) được tra cứu chính xác theo codeVi và cache suốt lượt chạy.",
    },
    GuideSection {
        heading: "4 · Dry-run, Sổ cái nexa.db, Tự điền Mã hồ sơ & Xoá hồ sơ",
        body: "• Luôn kiểm tra bằng 'Validate' và 'Dry-run' trước khi gửi thật; khi tắt Dry-run nên đặt Limit = 1 để kiểm tra 1 hồ sơ trên cổng HSSK trước.\n• Sổ cái chống trùng trong nexa.db ghi trạng thái pending trước khi gọi API và chỉ đánh dấu done khi server không trả về mã lỗi (kể cả code = 10000).\n• Chế độ Xoá (Delete) chỉ xoá hồ sơ khám ('Mã hồ sơ' / medicalRecordId, giữ nguyên công dân) và hỗ trợ 'Tự điền Mã hồ sơ' (Autofill) cả ngoại tuyến từ nexa.db lẫn trực tuyến qua cổng HSSK cho các dòng chưa khớp (ghi ra <stem>_autofilled.xlsx).",
    },
];

const USER_GUIDE_EN: &[GuideSection] = &[
    GuideSection {
        heading: "1 · 107-Column (4-Row Header) Excel Template & Catalogs",
        body: "• Click 'Template…' to export the 4-row header, 107-column .xlsx workbook across 5 sections (Admin, Physical, Clinical, Lab/Imaging, Conclusion) plus 3 catalog sheets ('DM Mã đối tượng KSK', 'DM Địa chỉ', 'DM Nghề nghiệp') and strict 1–5 dropdowns for grade columns.\n• Delete the 2 white/zebra example rows (rows 5–6) before running live; 4-row official templates, 3-row legacy workbooks, and 1-row failed_rows.xlsx exports are all detected automatically.\n• Customize column headers or defaults (exam type, exam hour, exam reason, etc.) in the Config tab (mapping.yaml).",
    },
    GuideSection {
        heading: "2 · Exact Patient Matching, Column DC Guard & New Citizens",
        body: "• By default (allow_create_patient: false), patients are matched strictly by 'Số CCCD/Mã định danh công dân*' (including identification / citizenIdentification); missing or ambiguous matches report NO_PATIENT or MULTI_MATCH.\n• Column DC ('Mã Cơ sở KCB thực hiện khám*') is account-locked: leave it blank to use the signed-in account's facility ID, or if filled it must match the account's CSYT exactly (mismatched rows fail early before any API call).\n• Set search.allow_create_patient: true in mapping.yaml to create new citizen profiles using 2025 province/ward and occupation catalogs.",
    },
    GuideSection {
        heading: "3 · Zero Weight/Height, Grades & ICD-10 Lookup",
        body: "• Weight or height <= 0 emits a non-fatal warning and serializes as null (forcing BMI to null so 0 is never sent).\n• Physical, health, and specialty grade columns use strict 1–5 dropdowns (also accepting I–V or Loại 1–5 on import); ICD-10 codes (e.g. Z00.0) are resolved via codeVi and cached for the run.",
    },
    GuideSection {
        heading: "4 · Dry-Run, nexa.db Ledger, Offline/Online Autofill & Delete",
        body: "• Always run Validate and Dry-run first, then test with Limit = 1 before committing a full batch.\n• The SQLite ledger in nexa.db writes pending before sending and marks done only on confirmed API success (rejecting code = 10000 even on HTTP 200).\n• Delete mode removes only the checkup record by 'Mã hồ sơ' (medicalRecordId, keeping the citizen intact) and supports both offline Autofill from nexa.db and online portal Autofill for remaining unmatched rows (writing <stem>_autofilled.xlsx).",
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
    ) -> Result<Box<dyn BatchOperation>, NexaError> {
        self.make_batch_op_with_profile(mode, mapping, None)
    }

    fn make_batch_op_with_profile(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
        profile: Option<ProfileData>,
    ) -> Result<Box<dyn BatchOperation>, NexaError> {
        match mode {
            BatchMode::Create => Ok(Box::new(HealthCheckupCreateOp::new(mapping, profile))),
            BatchMode::Delete => {
                let filtered = filter_delete_mapping(&mapping)?;
                Ok(Box::new(HealthCheckupDeleteOp::new(filtered)))
            }
            BatchMode::Update => Err(NexaError::Config(format!(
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
    ) -> Option<nexa_tabular::excel::template::TemplateCatalogData> {
        Some(crate::catalogs::build_template_catalogs(
            raw_catalogs,
            synced_at_display,
        ))
    }
}
