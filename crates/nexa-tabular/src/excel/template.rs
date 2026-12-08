//! Dynamically generate fill-in Excel templates (`.xlsx`) from [`RecordSchema`] + [`MappingConfig`].
//!
//! Supports both the legacy 3-row layout (`"Dữ liệu"` + `"Hướng dẫn"` reference sheet) and
//! the 4-row official layout ([`Official4RowLayout`] `"Dữ liệu"` + catalog sheets such as
//! `"DM Mã đối tượng KSK"`, `"DM Địa chỉ"`, and `"DM Nghề nghiệp"`).

use std::fs;
use std::path::{Path, PathBuf};

use rust_xlsxwriter::{
    Color, ConditionalFormatFormula, DataValidation, DataValidationErrorStyle, DataValidationRule,
    DocProperties, ExcelDateTime, Format, FormatAlign, FormatBorder, Formula, ProtectionOptions,
    Workbook, Worksheet, XlsxError,
};

use nexa_platform::errors::NexaError;

use crate::excel::style::{
    self, BORDER_HAIRLINE, BORDER_LIGHT, BORDER_ROSE, COLOR_WARN, FILL_ERR_SOFT, FILL_WARN_SOFT,
    FILL_WHITE, FMT_INT, FONT_NAME, HERO_BG, SUBTITLE_BG, TAB_DATA, TAB_GUIDE, TEXT_DARK,
    TEXT_HINT, TEXT_REQ_CRIMSON, TEXT_SUBTITLE, col_to_excel_letter, configure_data_sheet_page,
    configure_summary_sheet_page, internal_sheet_url, section_style, write_banner_span,
};
use crate::mapping::{
    ColumnSpec, ColumnType, MappingConfig, filter_delete_mapping, filter_update_mapping,
};
use crate::schema::{
    ExampleVal, ExampleValKind, ExtraColumnKind, FieldDefault, FieldKind, FieldMeta,
    Official4RowLayout, OfficialCellAlign, OfficialColumnDef, OfficialColumnDropdown,
    OfficialSectionSpan, RecordSchema, TemplateExtraColumn, TemplateSection, find_field,
};

const BANNER_ROW: u32 = 0; // Excel Row 1
const HEADER_ROW: u32 = 1; // Excel Row 2
const HINT_ROW: u32 = 2; // Excel Row 3 (Autofilter sits here)
const FIRST_DATA_ROW: u32 = 3; // Excel Row 4 (Example row 1 when enabled)
const EXAMPLE_NORMAL_TEXT: &str = "Bình thường";

/// Rows 4..(3 + DATA_ROWS) (0-based 3..=1002) are the editable data block.
pub const DATA_ROWS: u32 = 1000;
const LAST_DATA_ROW: u32 = FIRST_DATA_ROW + DATA_ROWS - 1; // 1002 = Excel Row 1003

const SECTION_ORDER: [TemplateSection; 4] = [
    TemplateSection::AdminInfo,
    TemplateSection::PhysicalExam,
    TemplateSection::ClinicalExam,
    TemplateSection::Conclusion,
];

/// Mode for template generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TemplateMode {
    #[default]
    Create,
    Update,
    Delete,
}

/// One row for the `DM Mã đối tượng KSK` catalog sheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExamObjectCatalogRow {
    pub code: String,
    pub description: String,
    pub note: String,
}

/// One province row for the `DM Địa chỉ` catalog sheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProvinceCatalogRow {
    pub name: String,
    pub code: String,
}

/// One ward row for the `DM Địa chỉ` catalog sheet (must be grouped contiguously by `province_name`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WardCatalogRow {
    pub province_name: String,
    pub ward_name: String,
    pub province_code: String,
    pub ward_code: String,
}

/// One occupation row for the `DM Nghề nghiệp` catalog sheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobCatalogRow {
    pub name: String,
    pub code: String,
}

/// Optional reference catalog datasets embedded into 4-row official templates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateCatalogData {
    pub exam_objects: Vec<ExamObjectCatalogRow>,
    pub provinces: Vec<ProvinceCatalogRow>,
    pub wards: Vec<WardCatalogRow>,
    pub jobs: Vec<JobCatalogRow>,
    pub synced_at_display: Option<String>,
}

/// Options controlling Excel template generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateOptions {
    pub mode: TemplateMode,
    pub examples: bool,
    pub protect: bool,
    pub brand_label: Option<&'static str>,
}

impl Default for TemplateOptions {
    fn default() -> Self {
        Self {
            mode: TemplateMode::Create,
            examples: true,
            protect: true,
            brand_label: None,
        }
    }
}

#[derive(Clone, Copy)]
enum ColSource<'a> {
    Extra(TemplateExtraColumn),
    Mapped {
        header: &'a str,
        spec: &'a ColumnSpec,
    },
}

struct TemplateColumn<'a> {
    header: &'a str,
    section: TemplateSection,
    source: ColSource<'a>,
}

struct SectionSpan {
    section: TemplateSection,
    first_col: u16,
    last_col: u16,
}

fn section_index(sec: TemplateSection) -> usize {
    match sec {
        TemplateSection::AdminInfo => 0,
        TemplateSection::PhysicalExam => 1,
        TemplateSection::ClinicalExam => 2,
        TemplateSection::Conclusion => 3,
    }
}

fn section_short_desc(sec: TemplateSection) -> &'static str {
    match sec {
        TemplateSection::AdminInfo => {
            "STT tự động, họ tên, ngày sinh, giới tính, mã định danh (CCCD / thẻ BHYT), mã đối tượng khám."
        }
        TemplateSection::PhysicalExam => {
            "Cân nặng, chiều cao (BMI tự tính), mạch, huyết áp, vòng ngực / bụng, nhiệt độ, nhịp thở."
        }
        TemplateSection::ClinicalExam => {
            "Ngày khám, lý do, bệnh sử; khám cơ quan (để trống tự điền 'Bình thường') và thị lực."
        }
        TemplateSection::Conclusion => "Chẩn đoán, bệnh kèm theo, tư vấn, mã kết quả và bác sĩ.",
    }
}

fn build_template_columns<'a>(
    schema: &dyn RecordSchema,
    mapping: &'a MappingConfig,
    mode: TemplateMode,
) -> Vec<TemplateColumn<'a>> {
    let include_context = !matches!(mode, TemplateMode::Delete);
    let extra_cols = schema.template_extra_columns(include_context);

    let mut extra_by_sec: [Vec<TemplateExtraColumn>; 4] = Default::default();
    for &extra in extra_cols {
        extra_by_sec[section_index(extra.section)].push(extra);
    }

    let mut mapped_by_sec: [Vec<(&'a str, &'a ColumnSpec)>; 4] = Default::default();
    for (header, spec) in &mapping.columns {
        let sec = schema.template_section_for(&spec.target);
        mapped_by_sec[section_index(sec)].push((header.as_str(), spec));
    }

    // In Update mode, keep medicalRecordId immediately after the identifier column inside its
    // section so AdminInfo stays one contiguous banner span.
    if mode == TemplateMode::Update {
        let id_col = mapping.identifier.column.as_str();
        for bucket in &mut mapped_by_sec {
            if let Some(id_pos) = bucket.iter().position(|(h, _)| *h == id_col) {
                let mut record_ids = Vec::new();
                let mut rest = Vec::with_capacity(bucket.len());
                for item in bucket.drain(..) {
                    if item.1.target == "medicalRecordId" {
                        record_ids.push(item);
                    } else {
                        rest.push(item);
                    }
                }
                if !record_ids.is_empty() {
                    let insert_at = rest
                        .iter()
                        .position(|(h, _)| *h == id_col)
                        .map(|p| p + 1)
                        .unwrap_or_else(|| id_pos.min(rest.len()));
                    rest.splice(insert_at..insert_at, record_ids);
                }
                *bucket = rest;
            }
        }
    }

    let mut cols = Vec::with_capacity(extra_cols.len() + mapping.columns.len());
    for (idx, &section) in SECTION_ORDER.iter().enumerate() {
        for &extra in &extra_by_sec[idx] {
            cols.push(TemplateColumn {
                header: extra.header,
                section,
                source: ColSource::Extra(extra),
            });
        }
        for &(header, spec) in &mapped_by_sec[idx] {
            cols.push(TemplateColumn {
                header,
                section,
                source: ColSource::Mapped { header, spec },
            });
        }
    }
    cols
}

fn compute_section_spans(cols: &[TemplateColumn<'_>]) -> Vec<SectionSpan> {
    let mut spans: Vec<SectionSpan> = Vec::new();
    for (idx, col_def) in cols.iter().enumerate() {
        let col = idx as u16;
        if let Some(last) = spans.last_mut()
            && last.section == col_def.section
        {
            last.last_col = col;
        } else {
            spans.push(SectionSpan {
                section: col_def.section,
                first_col: col,
                last_col: col,
            });
        }
    }
    spans
}

fn type_hint(t: ColumnType) -> &'static str {
    match t {
        ColumnType::Str => "Chữ",
        ColumnType::Int => "Số nguyên",
        ColumnType::Float => "Số thập phân",
        ColumnType::StrNum => "Số",
        ColumnType::Datetime => "Ngày dd/mm/yyyy",
        ColumnType::List => "Danh sách (mỗi dòng hoặc ';')",
        ColumnType::Bool => "Đúng / Sai",
        ColumnType::Money => "Số tiền (VNĐ)",
    }
}

fn number_format_for(col_def: &TemplateColumn<'_>, id_col: &str) -> Option<&'static str> {
    match col_def.source {
        ColSource::Extra(extra) => match extra.kind {
            ExtraColumnKind::AutoSequence | ExtraColumnKind::GenderCode => Some(style::FMT_INT),
            ExtraColumnKind::FullName => Some(style::FMT_TEXT),
            ExtraColumnKind::DateOfBirth => Some(style::FMT_DATE),
        },
        ColSource::Mapped { header, spec } => {
            if header == id_col || matches!(spec.col_type, ColumnType::Str | ColumnType::List) {
                Some(style::FMT_TEXT)
            } else if spec.col_type == ColumnType::Datetime {
                if spec.out_format.contains("%H") {
                    Some(style::FMT_DATETIME)
                } else {
                    Some(style::FMT_DATE)
                }
            } else if spec.col_type == ColumnType::Int {
                Some(style::FMT_INT)
            } else if matches!(spec.col_type, ColumnType::Float | ColumnType::StrNum) {
                Some(style::FMT_FLOAT)
            } else if spec.col_type == ColumnType::Money {
                Some(style::FMT_MONEY)
            } else {
                None
            }
        }
    }
}

fn align_for(col_def: &TemplateColumn<'_>, id_col: &str) -> FormatAlign {
    match col_def.source {
        ColSource::Extra(extra) => match extra.kind {
            ExtraColumnKind::AutoSequence
            | ExtraColumnKind::DateOfBirth
            | ExtraColumnKind::GenderCode => FormatAlign::Center,
            ExtraColumnKind::FullName => FormatAlign::Left,
        },
        ColSource::Mapped { header, spec } => {
            if header == id_col {
                return FormatAlign::Left;
            }
            match spec.col_type {
                ColumnType::Int
                | ColumnType::Float
                | ColumnType::StrNum
                | ColumnType::Datetime
                | ColumnType::Bool => FormatAlign::Center,
                ColumnType::Money => FormatAlign::Right,
                ColumnType::Str | ColumnType::List => FormatAlign::Left,
            }
        }
    }
}

fn is_wrap_data_col(col_def: &TemplateColumn<'_>, id_col: &str) -> bool {
    match col_def.source {
        ColSource::Extra(_) => false,
        ColSource::Mapped { header, spec } => {
            if header == id_col || spec.target == "doctorName" {
                return false;
            }
            matches!(spec.col_type, ColumnType::Str | ColumnType::List)
        }
    }
}

fn is_required_col(col_def: &TemplateColumn<'_>, id_col: &str) -> bool {
    match col_def.source {
        ColSource::Extra(extra) => extra.required,
        ColSource::Mapped { header, spec } => header == id_col || spec.required,
    }
}

fn is_auto_computed_col(col_def: &TemplateColumn<'_>) -> bool {
    match col_def.source {
        ColSource::Extra(extra) => extra.kind == ExtraColumnKind::AutoSequence,
        ColSource::Mapped { spec, .. } => spec.target == "bmi",
    }
}

fn is_locked_auto_col(col_def: &TemplateColumn<'_>) -> bool {
    matches!(
        col_def.source,
        ColSource::Extra(extra) if extra.kind == ExtraColumnKind::AutoSequence
    )
}

fn column_width_for(
    col_def: &TemplateColumn<'_>,
    schema: &dyn RecordSchema,
    normal_text: &str,
) -> f64 {
    match col_def.source {
        ColSource::Extra(extra) => extra.width,
        ColSource::Mapped { header, spec } => {
            if let Some(w) = schema.template_column_width(&spec.target) {
                return w;
            }
            let max_ex_len = find_field(schema, &spec.target)
                .map(|f| f.examples)
                .unwrap_or([ExampleVal::EMPTY, ExampleVal::EMPTY])
                .iter()
                .filter_map(|e| e.formatted_for_note(normal_text))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0);
            (header.chars().count() + 4)
                .max(max_ex_len + 2)
                .clamp(12, 40) as f64
        }
    }
}

fn format_bound(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn truncate_title(s: &str) -> String {
    // Excel caps DataValidation error titles at 32 UTF-16 code units.
    let mut out = String::new();
    let mut units = 0usize;
    for ch in s.chars() {
        let u = ch.len_utf16();
        if units + u > 32 {
            break;
        }
        out.push(ch);
        units += u;
    }
    out
}

fn short_unit_from_hint(hint_vi: &str) -> Option<&'static str> {
    if hint_vi.contains("lần/phút") {
        Some("l/ph")
    } else if hint_vi.contains("°C") {
        Some("°C")
    } else if hint_vi.contains("mmHg") {
        Some("mmHg")
    } else if hint_vi.contains("kg") {
        Some("kg")
    } else if hint_vi.contains("cm") {
        Some("cm")
    } else {
        None
    }
}

fn is_code_int_field(field: Option<&FieldMeta>, target: &str, col_type: ColumnType) -> bool {
    if col_type != ColumnType::Int {
        return false;
    }
    const LEGACY_CODE_INT_TARGETS: &[&str] = &[
        "typeOfExamination",
        "reasonCode",
        "treatmentResultId",
        "dischargeStatusId",
    ];
    if LEGACY_CODE_INT_TARGETS.contains(&target) {
        return field.is_none_or(|f| f.kind == FieldKind::Integer);
    }
    matches!(
        field,
        Some(f) if f.kind == FieldKind::Integer
            && f.soft_range.is_none()
            && !matches!(f.default_value, FieldDefault::None)
    )
}

fn mapped_inline_hint(
    spec: &ColumnSpec,
    field_meta: Option<&FieldMeta>,
    is_identifier: bool,
    normal_text: &str,
) -> String {
    const EYE_TARGETS: &[&str] = &[
        "leftEyeGlasses",
        "leftEyeNoGlasses",
        "rightEyeGlasses",
        "rightEyeNoGlasses",
    ];
    const CIRC_TARGETS: &[&str] = &["waistCircumference", "chestCircumference"];

    let target = spec.target.as_str();
    if is_identifier {
        return "CCCD / thẻ BHYT\n(bắt buộc)".to_string();
    }
    if target == "medicalRecordId" {
        return "Mã hồ sơ (số)\n(bắt buộc)".to_string();
    }
    if target == "examinationDate" {
        return "dd/mm/yyyy\n(bắt buộc)".to_string();
    }
    if target == "finishExaminationDate" {
        return "dd/mm/yyyy\n(≥ ngày khám)".to_string();
    }
    if target == "bmi" {
        return "Tự động\n(không cần nhập)".to_string();
    }
    if is_code_int_field(field_meta, target, spec.col_type) {
        if let Some(FieldDefault::Fixed(d)) = field_meta.map(|f| f.default_value) {
            return format!("Số nguyên ≥ 0\nMặc định: {d}");
        }
        return "Số nguyên ≥ 0\n(bắt buộc)".to_string();
    }
    if target == "diagnosesDischarge" {
        return "Bắt buộc\nVD: 0000 - Bình thường".to_string();
    }
    if target == "doctorName" {
        return "Họ tên bác sĩ\n(bắt buộc)".to_string();
    }
    if spec.col_type == ColumnType::List {
        return "Mỗi mục 1 dòng\nhoặc tách bằng ';'".to_string();
    }
    if let Some((lo, hi)) = field_meta.and_then(|f| f.soft_range) {
        let kind_lbl = match spec.col_type {
            ColumnType::Int => "Số nguyên",
            ColumnType::Float | ColumnType::StrNum => "Số thập phân",
            _ => "Số",
        };
        let unit = field_meta
            .and_then(|f| short_unit_from_hint(f.hint_vi))
            .map(|u| format!(" {u}"))
            .unwrap_or_default();
        return format!(
            "{kind_lbl}\n{}–{}{unit}",
            format_bound(lo),
            format_bound(hi)
        );
    }
    if EYE_TARGETS.contains(&target) {
        return "Số nguyên\n0–10".to_string();
    }
    if CIRC_TARGETS.contains(&target) {
        return "Số nguyên (cm)\n20–250".to_string();
    }
    if spec.col_type == ColumnType::Bool {
        return "Có / Không\n(true / false)".to_string();
    }
    if spec.col_type == ColumnType::Money {
        return "Số tiền (VNĐ)\n(không nhập 'đ')".to_string();
    }
    match field_meta.map(|f| f.default_value) {
        Some(FieldDefault::NormalText) => format!("Để trống =\n{normal_text}"),
        Some(FieldDefault::Fixed(v)) => format!("Mặc định:\n{v}"),
        _ if spec.required => match spec.col_type {
            ColumnType::Int => "Số nguyên\n(bắt buộc)".to_string(),
            ColumnType::Float | ColumnType::StrNum => "Số\n(bắt buộc)".to_string(),
            ColumnType::Datetime => "dd/mm/yyyy\n(bắt buộc)".to_string(),
            ColumnType::Money => "Số tiền\n(bắt buộc)".to_string(),
            _ => "Bắt buộc\n(nhập chữ)".to_string(),
        },
        _ => type_hint(spec.col_type).to_string(),
    }
}

fn column_inline_hint(
    col_def: &TemplateColumn<'_>,
    schema: &dyn RecordSchema,
    id_col: &str,
    normal_text: &str,
) -> String {
    match col_def.source {
        ColSource::Extra(extra) => match extra.kind {
            ExtraColumnKind::AutoSequence => "Tự động\n(không nhập)".to_string(),
            ExtraColumnKind::FullName => "Có dấu, viết hoa\nchữ cái đầu\n(bắt buộc)".to_string(),
            ExtraColumnKind::DateOfBirth => "dd/mm/yyyy\n(bắt buộc)".to_string(),
            ExtraColumnKind::GenderCode => "Nam: 1 · Nữ: 2\n(bắt buộc)".to_string(),
        },
        ColSource::Mapped { header, spec } => {
            let field_meta = find_field(schema, &spec.target);
            mapped_inline_hint(spec, field_meta, header == id_col, normal_text)
        }
    }
}

fn add_validations_and_cf(
    ws: &mut Worksheet,
    schema: &dyn RecordSchema,
    cols: &[TemplateColumn<'_>],
    id_col: &str,
    id_col_letter: &str,
    name_col_letter: Option<&str>,
    exam_date_col: Option<&str>,
) -> Result<(), XlsxError> {
    const EYE_TARGETS: &[&str] = &[
        "leftEyeGlasses",
        "leftEyeNoGlasses",
        "rightEyeGlasses",
        "rightEyeNoGlasses",
    ];
    const CIRC_TARGETS: &[&str] = &["waistCircumference", "chestCircumference"];

    let cf_missing_req_fmt = Format::new()
        .set_background_color(Color::RGB(FILL_ERR_SOFT))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_ROSE));
    let cf_out_of_range_fmt = Format::new()
        .set_bold()
        .set_font_color(Color::RGB(COLOR_WARN))
        .set_background_color(Color::RGB(FILL_WARN_SOFT));

    for (c_idx, col_def) in cols.iter().enumerate() {
        let col = c_idx as u16;
        let letter = col_to_excel_letter(col);

        let dv: Option<DataValidation> = match col_def.source {
            ColSource::Extra(extra) => match extra.kind {
                ExtraColumnKind::AutoSequence | ExtraColumnKind::FullName => None,
                ExtraColumnKind::DateOfBirth => Some(
                    DataValidation::new()
                        .allow_date_formula(DataValidationRule::Between(
                            Formula::new("=DATE(1900,1,1)"),
                            Formula::new("=TODAY()"),
                        ))
                        .ignore_blank(true)
                        .show_error_message(true)
                        .set_error_style(DataValidationErrorStyle::Stop)
                        .set_error_title("Sai ngày sinh")?
                        .set_error_message("Nhập ngày dd/mm/yyyy, không sau ngày hôm nay.")?
                        .show_input_message(false),
                ),
                ExtraColumnKind::GenderCode => Some(
                    DataValidation::new()
                        .allow_list_strings(&["1", "2"])?
                        .ignore_blank(true)
                        .show_error_message(true)
                        .set_error_style(DataValidationErrorStyle::Stop)
                        .set_error_title("Sai mã giới tính")?
                        .set_error_message("Nhập 1 (Nam) hoặc 2 (Nữ).")?
                        .show_input_message(false),
                ),
            },
            ColSource::Mapped { spec, .. } => {
                let target = spec.target.as_str();
                let field_meta = find_field(schema, target);

                if is_code_int_field(field_meta, target, spec.col_type)
                    || target == "medicalRecordId"
                {
                    Some(
                        DataValidation::new()
                            .allow_whole_number(DataValidationRule::GreaterThanOrEqualTo(0))
                            .ignore_blank(true)
                            .show_error_message(true)
                            .set_error_style(DataValidationErrorStyle::Stop)
                            .set_error_title("Mã không hợp lệ")?
                            .set_error_message(
                                "Trường này yêu cầu số nguyên không âm (ví dụ: 100, 93, 3, 1).",
                            )?
                            .show_input_message(false),
                    )
                } else if let Some((lo, hi)) = field_meta.and_then(|f| f.soft_range)
                    && spec.col_type == ColumnType::Int
                {
                    Some(
                        DataValidation::new()
                            .allow_whole_number(DataValidationRule::Between(lo as i32, hi as i32))
                            .ignore_blank(true)
                            .show_error_message(true)
                            .set_error_style(DataValidationErrorStyle::Warning)
                            .set_error_title(truncate_title(col_def.header))?
                            .set_error_message(format!(
                                "Giá trị nên trong khoảng {}–{}.",
                                format_bound(lo),
                                format_bound(hi)
                            ))?
                            .show_input_message(false),
                    )
                } else if let Some((lo, hi)) = field_meta.and_then(|f| f.soft_range)
                    && matches!(
                        spec.col_type,
                        ColumnType::Float | ColumnType::StrNum | ColumnType::Money
                    )
                {
                    Some(
                        DataValidation::new()
                            .allow_decimal_number(DataValidationRule::Between(lo, hi))
                            .ignore_blank(true)
                            .show_error_message(true)
                            .set_error_style(DataValidationErrorStyle::Warning)
                            .set_error_title(truncate_title(col_def.header))?
                            .set_error_message(format!(
                                "Giá trị nên trong khoảng {}–{}.",
                                format_bound(lo),
                                format_bound(hi)
                            ))?
                            .show_input_message(false),
                    )
                } else if EYE_TARGETS.contains(&target) {
                    Some(
                        DataValidation::new()
                            .allow_whole_number(DataValidationRule::Between(0, 10))
                            .ignore_blank(true)
                            .show_error_message(true)
                            .set_error_style(DataValidationErrorStyle::Warning)
                            .set_error_title(truncate_title(col_def.header))?
                            .set_error_message("Thị lực thường từ 0 đến 10.")?
                            .show_input_message(false),
                    )
                } else if CIRC_TARGETS.contains(&target) {
                    Some(
                        DataValidation::new()
                            .allow_decimal_number(DataValidationRule::Between(20.0, 250.0))
                            .ignore_blank(true)
                            .show_error_message(true)
                            .set_error_style(DataValidationErrorStyle::Warning)
                            .set_error_title(truncate_title(col_def.header))?
                            .set_error_message("Chu vi thường từ 20 đến 250 cm.")?
                            .show_input_message(false),
                    )
                } else if target == "examinationDate" {
                    Some(
                        DataValidation::new()
                            .allow_date_formula(DataValidationRule::Between(
                                Formula::new("=DATE(2000,1,1)"),
                                Formula::new("=DATE(2100,12,31)"),
                            ))
                            .ignore_blank(true)
                            .show_error_message(true)
                            .set_error_style(DataValidationErrorStyle::Warning)
                            .set_error_title("Ngày khám")?
                            .set_error_message("Vui lòng nhập ngày hợp lệ (dd/mm/yyyy).")?
                            .show_input_message(false),
                    )
                } else if target == "finishExaminationDate"
                    && let Some(exam_col) = exam_date_col
                {
                    let formula =
                        format!("=OR(${letter}4=\"\",${exam_col}4=\"\",${letter}4>=${exam_col}4)");
                    Some(
                        DataValidation::new()
                            .allow_custom(Formula::new(formula))
                            .ignore_blank(true)
                            .show_error_message(true)
                            .set_error_style(DataValidationErrorStyle::Warning)
                            .set_error_title("Giờ kết thúc")?
                            .set_error_message("Giờ kết thúc phải bằng hoặc sau Ngày khám.")?
                            .show_input_message(false),
                    )
                } else {
                    None
                }
            }
        };

        if let Some(rule) = dv {
            ws.add_data_validation(FIRST_DATA_ROW, col, LAST_DATA_ROW, col, &rule)?;
        }

        if is_required_col(col_def, id_col) {
            let missing_formula = match name_col_letter {
                Some(name_col) => {
                    format!("=AND(OR(${name_col}4<>\"\",${id_col_letter}4<>\"\"),{letter}4=\"\")")
                }
                None => format!("=AND(${id_col_letter}4<>\"\",{letter}4=\"\")"),
            };
            let cf = ConditionalFormatFormula::new()
                .set_rule(Formula::new(missing_formula))
                .set_format(&cf_missing_req_fmt);
            ws.add_conditional_format(FIRST_DATA_ROW, col, LAST_DATA_ROW, col, &cf)?;
        }

        if let ColSource::Mapped { spec, .. } = col_def.source
            && let Some((lo, hi)) = find_field(schema, &spec.target).and_then(|f| f.soft_range)
        {
            let cf = ConditionalFormatFormula::new()
                .set_rule(Formula::new(format!(
                    "=AND(ISNUMBER({letter}4),OR({letter}4<{lo},{letter}4>{hi}))"
                )))
                .set_format(&cf_out_of_range_fmt);
            ws.add_conditional_format(FIRST_DATA_ROW, col, LAST_DATA_ROW, col, &cf)?;
        }
    }

    Ok(())
}

fn apply_protection(ws: &mut Worksheet) {
    let options = ProtectionOptions {
        select_locked_cells: true,
        select_unlocked_cells: true,
        format_cells: true,
        format_columns: true,
        format_rows: true,
        insert_rows: true,
        delete_rows: true,
        insert_columns: false,
        delete_columns: false,
        sort: true,
        use_autofilter: true,
        ..ProtectionOptions::default()
    };
    ws.protect_with_options(&options);
}

fn write_example_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    val: &ExampleVal,
    normal_text: &str,
    fmt: &Format,
) -> Result<(), XlsxError> {
    match val.kind() {
        ExampleValKind::Empty => {
            ws.write_blank(row, col, fmt)?;
        }
        ExampleValKind::Str(s) => {
            ws.write_string_with_format(row, col, s, fmt)?;
        }
        ExampleValKind::Int(i) => {
            ws.write_number_with_format(row, col, i as f64, fmt)?;
        }
        ExampleValKind::Float(f) => {
            ws.write_number_with_format(row, col, f, fmt)?;
        }
        ExampleValKind::Normal => {
            ws.write_string_with_format(row, col, normal_text, fmt)?;
        }
        ExampleValKind::DateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
        } => {
            let dt = ExcelDateTime::from_ymd(year, month, day)?.and_hms(
                u16::from(hour),
                minute,
                second,
            )?;
            ws.write_datetime_with_format(row, col, &dt, fmt)?;
        }
    }
    Ok(())
}

fn guide_usage_rows(
    mode: TemplateMode,
    has_freeze_two_cols: bool,
) -> [(&'static str, &'static str, f64); 9] {
    let row1_desc = if has_freeze_two_cols {
        "Hàng 1: nhóm cột  ·  Hàng 2: tên cột (không sửa)  ·  Hàng 3: hướng dẫn nhập (luôn cố định cùng 2 cột STT và Họ và tên khi cuộn)."
    } else {
        "Hàng 1: nhóm cột  ·  Hàng 2: tên cột (không sửa)  ·  Hàng 3: hướng dẫn nhập (luôn cố định khi cuộn)."
    };
    let row2_cells = match mode {
        TemplateMode::Create => {
            "Ô nền trắng sạch sẽ, không tô sọc. Dòng mẫu chữ nghiêng xám. Cột 'STT' và 'BMI' nền xám: tự tính, không cần nhập. 20 cột Khám cơ quan để trống tự điền 'Bình thường'. Thứ tự cột theo file DS khám định kỳ."
        }
        TemplateMode::Update => {
            "Ô nền trắng sạch sẽ, không tô sọc. Dòng mẫu chữ nghiêng xám. Cột 'STT' và 'BMI' nền xám: tự tính, không cần nhập. Cần nhập đúng 'Mã hồ sơ' để cập nhật hồ sơ hiện có."
        }
        TemplateMode::Delete => {
            "Ô nền trắng sạch sẽ, không tô sọc. Dòng mẫu chữ nghiêng xám. Chỉ cần nhập 'Mã định danh' và 'Mã hồ sơ' cần xoá."
        }
    };
    let row4_required = match mode {
        TemplateMode::Create => {
            "Cột có chữ đỏ nghiêng ở hàng 3 là cột bắt buộc (Họ và tên, Ngày tháng năm sinh, Giới tính, Mã định danh, Ngày khám, Giờ kết thúc, Chẩn đoán, Bác sĩ, các mã danh mục)."
        }
        TemplateMode::Update => {
            "Cột có chữ đỏ nghiêng ở hàng 3 là cột bắt buộc (Mã định danh, Mã hồ sơ, Họ và tên, Ngày tháng năm sinh, Giới tính, Ngày khám, Giờ kết thúc, Chẩn đoán, Bác sĩ, các mã danh mục)."
        }
        TemplateMode::Delete => {
            "Cột có chữ đỏ nghiêng ở hàng 3 là cột bắt buộc (Mã định danh, Mã hồ sơ)."
        }
    };
    let row5_validation = match mode {
        TemplateMode::Delete => "Mã hồ sơ là số nguyên ≥ 0  ·  Thiếu ô bắt buộc tự tô hồng nhạt.",
        TemplateMode::Create | TemplateMode::Update => {
            "Ngày kết thúc ≥ Ngày khám  ·  Mã danh mục là số nguyên ≥ 0  ·  Sinh hiệu ngoài khoảng tham chiếu tự tô vàng  ·  Thiếu ô bắt buộc tự tô hồng nhạt."
        }
    };

    [
        ("Cấu trúc 3 hàng đầu", row1_desc, 24.0),
        ("Ô cần nhập", row2_cells, 27.75),
        (
            "Dòng mẫu",
            "Hàng 4–5 là dòng ví dụ để xem định dạng. XOÁ 2 dòng này trước khi chạy thật — nếu giữ lại sẽ bị đẩy lên hệ thống.",
            24.0,
        ),
        ("Cột bắt buộc", row4_required, 24.0),
        ("Kiểm tra dữ liệu", row5_validation, 27.75),
        (
            "Lọc / sắp xếp",
            "Dùng nút lọc ở hàng 3 (hàng hướng dẫn). Hàng 1–3 không bị cuốn đi khi cuộn xuống.",
            21.75,
        ),
        (
            "Dung lượng",
            "Sẵn kiểm tra dữ liệu và cảnh báo tự động đến hàng 1003 (1.000 dòng). Có thể nhập thêm bình thường.",
            21.75,
        ),
        (
            "In ấn",
            "Khổ A4 ngang, vừa chiều rộng 1 trang, lặp lại hàng 1–3 ở mỗi trang.",
            21.75,
        ),
        (
            "Quy trình chạy",
            "Mở app → Đăng nhập → Chọn file Excel → Validate → Dry-run → Bỏ Dry-run, đặt Limit = 1 để kiểm tra trên web → Chạy toàn bộ.",
            24.0,
        ),
    ]
}

struct GuideContext<'a> {
    schema: &'a dyn RecordSchema,
    mapping: &'a MappingConfig,
    mode: TemplateMode,
    cols: &'a [TemplateColumn<'a>],
    spans: &'a [SectionSpan],
    id_col_letter: &'a str,
    has_freeze_two_cols: bool,
    examples: bool,
    brand_label: Option<&'a str>,
}

fn build_guide_sheet(wb: &mut Workbook, ctx: &GuideContext<'_>) -> Result<(), XlsxError> {
    let schema = ctx.schema;
    let mapping = ctx.mapping;
    let mode = ctx.mode;
    let cols = ctx.cols;
    let spans = ctx.spans;
    let id_col_letter = ctx.id_col_letter;
    let has_freeze_two_cols = ctx.has_freeze_two_cols;
    let examples = ctx.examples;

    let guide = wb.add_worksheet();
    guide.set_name("Hướng dẫn")?;
    configure_summary_sheet_page(guide, TAB_GUIDE);

    // 6-column layout (A = margin, B..F = content)
    guide.set_column_width(0, 3.0)?;
    guide.set_column_width(1, 24.0)?;
    guide.set_column_width(2, 24.0)?;
    guide.set_column_width(3, 22.0)?;
    guide.set_column_width(4, 20.0)?;
    guide.set_column_width(5, 44.0)?;

    let fmt_hero_title = style::hero_title_format(HERO_BG);
    let fmt_hero_sub = style::hero_subtitle_format();
    let fmt_sub_count_lbl = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_SUBTITLE))
        .set_background_color(Color::RGB(SUBTITLE_BG))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_LIGHT))
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);
    let fmt_sub_count_val = Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(10.0)
        .set_num_format("\"Đã nhập: \"#,##0\" dòng\"")
        .set_font_color(Color::RGB(HERO_BG))
        .set_background_color(Color::RGB(SUBTITLE_BG))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_LIGHT))
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);

    let (base_hero_title, mode_subtitle) = match mode {
        TemplateMode::Create => (
            "HƯỚNG DẪN SỬ DỤNG — MẪU NHẬP LIỆU",
            "Tạo mới hồ sơ (Create)",
        ),
        TemplateMode::Update => (
            "HƯỚNG DẪN SỬ DỤNG — MẪU CẬP NHẬT HỒ SƠ",
            "Cập nhật hồ sơ (Update)",
        ),
        TemplateMode::Delete => ("HƯỚNG DẪN SỬ DỤNG — MẪU XOÁ HỒ SƠ", "Xoá hồ sơ (Delete)"),
    };
    let hero_title = match ctx.brand_label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(label) => format!("{base_hero_title} {label}"),
        None => base_hero_title.to_string(),
    };

    guide.set_row_height(1, 27.75)?;
    guide.set_row_height(2, 21.75)?;
    guide.merge_range(1, 1, 1, 5, &hero_title, &fmt_hero_title)?;
    guide.merge_range(
        2,
        1,
        2,
        3,
        &format!(
            "Chế độ: {mode_subtitle}  ·  {} cột  ·  Sẵn kiểm tra dữ liệu đến hàng {}",
            cols.len(),
            LAST_DATA_ROW + 1
        ),
        &fmt_hero_sub,
    )?;
    guide.write_string_with_format(2, 4, "Tổng dòng dữ liệu:", &fmt_sub_count_lbl)?;
    let count_formula = format!(
        "=COUNTA('Dữ liệu'!{id_col_letter}4:{id_col_letter}{})",
        LAST_DATA_ROW + 1
    );
    guide.write_formula_with_format(
        2,
        5,
        Formula::new(count_formula).set_result(if examples { "2" } else { "0" }),
        &fmt_sub_count_val,
    )?;

    let fmt_sec_heading = style::section_heading_format();
    let fmt_tbl_hdr_left = style::guide_table_header_format(FormatAlign::Left);
    let fmt_tbl_hdr_center = style::guide_table_header_format(FormatAlign::Center);
    let fmt_key = style::guide_key_format();
    let fmt_body = style::guide_body_format();

    // ── Section 1: 9-Row Usage Table ─────────────────────────────────────────
    let mut r: u32 = 4;
    for (k, v, h) in guide_usage_rows(mode, has_freeze_two_cols) {
        guide.set_row_height(r, h)?;
        guide.write_string_with_format(r, 1, k, &fmt_key)?;
        guide.merge_range(r, 2, r, 5, v, &fmt_body)?;
        r += 1;
    }

    // ── Section 2: Group Jump Table ──────────────────────────────────────────
    r += 1;
    guide.set_row_height(r, 24.0)?;
    guide.merge_range(
        r,
        1,
        r,
        5,
        &format!("Điều hướng nhanh — {} nhóm cột", spans.len()),
        &fmt_sec_heading,
    )?;
    r += 1;
    guide.set_row_height(r, 21.75)?;
    guide.write_string_with_format(r, 1, "Nhóm cột", &fmt_tbl_hdr_left)?;
    guide.write_string_with_format(r, 2, "Phạm vi cột", &fmt_tbl_hdr_left)?;
    guide.merge_range(r, 3, r, 4, "Nội dung chính", &fmt_tbl_hdr_left)?;
    guide.write_string_with_format(r, 5, "Đi tới sheet 'Dữ liệu'", &fmt_tbl_hdr_center)?;
    r += 1;

    let fmt_link_center = style::link_format(FormatAlign::Center, false);

    for span in spans {
        let st = section_style(span.section);
        let first_letter = col_to_excel_letter(span.first_col);
        let last_letter = col_to_excel_letter(span.last_col);
        let count = span.last_col - span.first_col + 1;
        let range_label = if first_letter == last_letter {
            format!("Cột {first_letter} (1 cột)")
        } else {
            format!("Cột {first_letter} – {last_letter} ({count} cột)")
        };

        let fmt_sec_name = Format::new()
            .set_font_name(FONT_NAME)
            .set_bold()
            .set_font_size(10.0)
            .set_font_color(Color::RGB(st.banner_fill))
            .set_background_color(Color::RGB(FILL_WHITE))
            .set_border_bottom(FormatBorder::Thin)
            .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
            .set_align(FormatAlign::Left)
            .set_align(FormatAlign::VerticalCenter)
            .set_indent(1);

        guide.set_row_height(r, 21.75)?;
        guide.write_string_with_format(r, 1, st.label, &fmt_sec_name)?;
        guide.write_string_with_format(r, 2, &range_label, &fmt_body)?;
        guide.merge_range(r, 3, r, 4, section_short_desc(span.section), &fmt_body)?;
        let url = internal_sheet_url(
            "Dữ liệu",
            &format!("{first_letter}2"),
            &format!("Mở cột {first_letter} →"),
            &format!("Nhảy tới nhóm '{}' ở sheet Dữ liệu", st.label),
        );
        guide.write_url_with_format(r, 5, &url, &fmt_link_center)?;
        r += 1;
    }

    // ── Section 3: Full Column Reference Table ───────────────────────────────
    r += 1;
    guide.set_row_height(r, 24.0)?;
    guide.merge_range(
        r,
        1,
        r,
        5,
        &format!("Danh mục {} cột (bấm tên cột để mở trực tiếp)", cols.len()),
        &fmt_sec_heading,
    )?;
    r += 1;

    guide.set_row_height(r, 21.75)?;
    guide.write_string_with_format(r, 1, "Cột", &fmt_tbl_hdr_center)?;
    guide.write_string_with_format(r, 2, "Tên cột", &fmt_tbl_hdr_left)?;
    guide.write_string_with_format(r, 3, "Nhóm", &fmt_tbl_hdr_left)?;
    guide.write_string_with_format(r, 4, "Yêu cầu / Kiểu", &fmt_tbl_hdr_center)?;
    guide.write_string_with_format(
        r,
        5,
        "Khoảng tham chiếu / Ghi chú & Ví dụ",
        &fmt_tbl_hdr_left,
    )?;
    r += 1;

    let id_col = mapping.identifier.column.as_str();
    let normal_text = EXAMPLE_NORMAL_TEXT;

    let fmt_col_letter = Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_DARK))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);
    let fmt_col_link = style::link_format(FormatAlign::Left, true);
    let fmt_group_cell = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(9.5)
        .set_font_color(Color::RGB(TEXT_SUBTITLE))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter);
    let fmt_req_crimson = Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(9.5)
        .set_font_color(Color::RGB(TEXT_REQ_CRIMSON))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);
    let fmt_req_opt = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(9.5)
        .set_font_color(Color::RGB(TEXT_HINT))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);

    for (c_idx, col_def) in cols.iter().enumerate() {
        let col = c_idx as u16;
        let letter = col_to_excel_letter(col);
        let st = section_style(col_def.section);
        let is_req = is_required_col(col_def, id_col);

        let (req_label, note_str) = match col_def.source {
            ColSource::Extra(extra) => match extra.kind {
                ExtraColumnKind::AutoSequence => (
                    "Tự động · Số".to_string(),
                    "Tự động đánh số thứ tự khi đã nhập Họ và tên hoặc Mã định danh. Không nhập tay."
                        .to_string(),
                ),
                ExtraColumnKind::FullName => (
                    "Bắt buộc · Chữ".to_string(),
                    "Họ tên đầy đủ, có dấu, viết hoa chữ cái đầu. · VD: Nguyễn Văn An".to_string(),
                ),
                ExtraColumnKind::DateOfBirth => (
                    "Bắt buộc · Ngày dd/mm/yyyy".to_string(),
                    "Ngày sinh theo CCCD, không được sau ngày hôm nay. · VD: 10/05/2016"
                        .to_string(),
                ),
                ExtraColumnKind::GenderCode => (
                    "Bắt buộc · Số nguyên".to_string(),
                    "Nhập mã: Nam = 1, Nữ = 2. · VD: 1".to_string(),
                ),
            },
            ColSource::Mapped { header, spec } => {
                let field_meta = find_field(schema, &spec.target);
                let req_lbl = if header == id_col {
                    format!("Bắt buộc (ID) · {}", type_hint(spec.col_type))
                } else if spec.required {
                    format!("Bắt buộc · {}", type_hint(spec.col_type))
                } else {
                    format!("Tuỳ chọn · {}", type_hint(spec.col_type))
                };

                let mut notes: Vec<String> = Vec::new();
                if let Some((lo, hi)) = field_meta.and_then(|f| f.soft_range) {
                    notes.push(format!(
                        "Khoảng tham chiếu: {}–{}",
                        format_bound(lo),
                        format_bound(hi)
                    ));
                }
                if let Some(hint) = field_meta.map(|f| f.hint_vi).filter(|h| !h.is_empty()) {
                    notes.push(hint.to_string());
                }
                if let Some(ex_str) = field_meta
                    .map(|f| f.examples[0])
                    .and_then(|e| e.formatted_for_note(normal_text))
                {
                    notes.push(format!("VD: {ex_str}"));
                }
                let ns = if notes.is_empty() {
                    format!("API: {}", spec.target)
                } else {
                    notes.join(" · ")
                };
                (req_lbl, ns)
            }
        };

        let height = if note_str.chars().count() > 50 {
            27.75
        } else {
            20.25
        };
        guide.set_row_height(r, height)?;
        guide.write_string_with_format(r, 1, &letter, &fmt_col_letter)?;
        let url = internal_sheet_url(
            "Dữ liệu",
            &format!("{letter}2"),
            col_def.header,
            &format!("Mở cột {letter} ({}) ở sheet Dữ liệu", col_def.header),
        );
        guide.write_url_with_format(r, 2, &url, &fmt_col_link)?;
        guide.write_string_with_format(r, 3, st.label, &fmt_group_cell)?;
        guide.write_string_with_format(
            r,
            4,
            &req_label,
            if is_req {
                &fmt_req_crimson
            } else {
                &fmt_req_opt
            },
        )?;
        guide.write_string_with_format(r, 5, &note_str, &fmt_body)?;
        r += 1;
    }

    Ok(())
}

fn build_workbook(
    schema: &dyn RecordSchema,
    mapping: &MappingConfig,
    mode: TemplateMode,
    examples: bool,
    protect: bool,
    brand_label: Option<&str>,
) -> Result<Workbook, XlsxError> {
    let mut wb = Workbook::new();
    let default_fmt = Format::new().set_font_name(FONT_NAME).set_font_size(10.0);
    wb.set_default_format(&default_fmt, 20, 64)?;
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu")?;
    configure_data_sheet_page(ws, TAB_DATA, BANNER_ROW, HINT_ROW)?;
    ws.set_active(true);
    ws.set_default_row_height(20.25);
    ws.set_formula_result_default("");

    let cols = build_template_columns(schema, mapping, mode);
    let spans = compute_section_spans(&cols);
    let id_col = mapping.identifier.column.as_str();
    let normal_text = EXAMPLE_NORMAL_TEXT;

    let id_col_idx = cols
        .iter()
        .position(|c| matches!(c.source, ColSource::Mapped { header, .. } if header == id_col))
        .unwrap_or(0);
    let id_col_letter = col_to_excel_letter(id_col_idx as u16);

    let name_col_letter = cols
        .iter()
        .position(|c| {
            matches!(
                c.source,
                ColSource::Extra(extra) if extra.kind == ExtraColumnKind::FullName
            )
        })
        .or_else(|| {
            cols.iter().position(|c| {
                matches!(
                    c.source,
                    ColSource::Mapped { spec, .. } if spec.target == "fullname"
                )
            })
        })
        .map(|idx| col_to_excel_letter(idx as u16));

    let stt_col_idx = cols
        .iter()
        .position(|c| {
            matches!(
                c.source,
                ColSource::Extra(extra) if extra.kind == ExtraColumnKind::AutoSequence
            )
        })
        .map(|idx| idx as u16);

    // ── Row 1: Section Banners (row 0, 24pt) ─────────────────────────────────
    ws.set_row_height(BANNER_ROW, 24.0)?;
    for span in &spans {
        let st = section_style(span.section);
        let fmt = style::banner_format(st.banner_fill);
        write_banner_span(
            ws,
            BANNER_ROW,
            span.first_col,
            span.last_col,
            st.label,
            &fmt,
        )?;
    }

    // ── Row 2 & Row 3: Group-tinted headers (32pt) + inline hints (34pt) ─────
    ws.set_row_height(HEADER_ROW, 32.0)?;
    ws.set_row_height(HINT_ROW, 34.0)?;

    let mut exam_date_col: Option<String> = None;

    for (c_idx, col_def) in cols.iter().enumerate() {
        let col = c_idx as u16;
        let is_req = is_required_col(col_def, id_col);
        let is_auto = is_auto_computed_col(col_def);
        let st = section_style(col_def.section);

        let hdr_fmt = style::group_header_format(st.header_fill, st.header_text);
        ws.write_string_with_format(HEADER_ROW, col, col_def.header, &hdr_fmt)?;

        let hint_text = column_inline_hint(col_def, schema, id_col, normal_text);
        let hint_fmt = style::hint_row_format(is_req, st.banner_fill);
        ws.write_string_with_format(HINT_ROW, col, &hint_text, &hint_fmt)?;

        if let ColSource::Mapped { spec, .. } = col_def.source
            && spec.target == "examinationDate"
        {
            exam_date_col = Some(col_to_excel_letter(col));
        }

        ws.set_column_width(col, column_width_for(col_def, schema, normal_text))?;

        let unlocked = protect && !is_locked_auto_col(col_def);
        let col_fmt = style::data_cell_format(
            number_format_for(col_def, id_col),
            align_for(col_def, id_col),
            is_wrap_data_col(col_def, id_col),
            is_auto,
            unlocked,
        );
        ws.set_column_format(col, &col_fmt)?;
    }

    let has_freeze_two_cols = stt_col_idx.is_some() && name_col_letter.is_some();
    if has_freeze_two_cols {
        ws.set_freeze_panes(3, 2)?;
    } else {
        ws.set_freeze_panes(3, 1)?;
    }
    if !cols.is_empty() {
        ws.autofilter(HINT_ROW, 0, LAST_DATA_ROW, (cols.len() - 1) as u16)?;
    }

    // ── AutoSequence (STT) live formula across Rows 4..=1003 (locked, #EDEFF2)
    if let Some(stt_col) = stt_col_idx {
        let stt_example_fmt =
            style::example_cell_format(Some(FMT_INT), FormatAlign::Center, false, true, false);
        let stt_data_fmt =
            style::data_cell_format(Some(FMT_INT), FormatAlign::Center, false, true, false);

        for row in FIRST_DATA_ROW..=LAST_DATA_ROW {
            let excel_row = row + 1;
            let formula_str = match &name_col_letter {
                Some(name_col) => format!(
                    "=IF(AND(${name_col}{excel_row}=\"\",${id_col_letter}{excel_row}=\"\"),\"\",ROW()-3)"
                ),
                None => format!("=IF(${id_col_letter}{excel_row}=\"\",\"\",ROW()-3)"),
            };
            let cached = if examples && row == FIRST_DATA_ROW {
                "1"
            } else if examples && row == FIRST_DATA_ROW + 1 {
                "2"
            } else {
                ""
            };
            let formula = Formula::new(formula_str).set_result(cached);
            let fmt = if examples && row < FIRST_DATA_ROW + 2 {
                &stt_example_fmt
            } else {
                &stt_data_fmt
            };
            ws.write_formula_with_format(row, stt_col, formula, fmt)?;
        }
    }

    // ── Optional example rows (Rows 4..=5, 0-based rows 3..=4) ───────────────
    if examples {
        for i in 0..2usize {
            let row = FIRST_DATA_ROW + (i as u32);
            ws.set_row_height(row, 21.0)?;
            for (c_idx, col_def) in cols.iter().enumerate() {
                if is_locked_auto_col(col_def) {
                    continue;
                }
                let col = c_idx as u16;
                let ex_fmt = style::example_cell_format(
                    number_format_for(col_def, id_col),
                    align_for(col_def, id_col),
                    is_wrap_data_col(col_def, id_col),
                    is_auto_computed_col(col_def),
                    protect,
                );
                match col_def.source {
                    ColSource::Extra(extra) => match extra.kind {
                        ExtraColumnKind::AutoSequence => {}
                        ExtraColumnKind::FullName => {
                            let name = if i == 0 {
                                "Nguyễn Văn An"
                            } else {
                                "Trần Thị Bình"
                            };
                            ws.write_string_with_format(row, col, name, &ex_fmt)?;
                        }
                        ExtraColumnKind::DateOfBirth => {
                            let dt = if i == 0 {
                                ExcelDateTime::from_ymd(2016, 5, 10)?
                            } else {
                                ExcelDateTime::from_ymd(1985, 3, 12)?
                            };
                            ws.write_datetime_with_format(row, col, &dt, &ex_fmt)?;
                        }
                        ExtraColumnKind::GenderCode => {
                            let g = if i == 0 { 1.0 } else { 2.0 };
                            ws.write_number_with_format(row, col, g, &ex_fmt)?;
                        }
                    },
                    ColSource::Mapped { spec, .. } => {
                        let ex_pair = find_field(schema, &spec.target)
                            .map(|f| f.examples)
                            .unwrap_or([ExampleVal::EMPTY, ExampleVal::EMPTY]);
                        write_example_cell(ws, row, col, &ex_pair[i], normal_text, &ex_fmt)?;
                    }
                }
            }
        }
    }

    let sel_row = if examples {
        FIRST_DATA_ROW + 2
    } else {
        FIRST_DATA_ROW
    };
    let sel_col = if has_freeze_two_cols { 1 } else { 0 };
    ws.set_selection(sel_row, sel_col, sel_row, sel_col)?;

    add_validations_and_cf(
        ws,
        schema,
        &cols,
        id_col,
        &id_col_letter,
        name_col_letter.as_deref(),
        exam_date_col.as_deref(),
    )?;

    if protect {
        apply_protection(ws);
    }

    build_guide_sheet(
        &mut wb,
        &GuideContext {
            schema,
            mapping,
            mode,
            cols: &cols,
            spans: &spans,
            id_col_letter: &id_col_letter,
            has_freeze_two_cols,
            examples,
            brand_label,
        },
    )?;

    Ok(wb)
}

// ── Official 4-Row Styled Workbook Renderer ──────────────────────────────────

const OFFICIAL_FIRST_DATA_ROW: u32 = 4; // Excel Row 5 (1-based)
const OFFICIAL_TEXT_DARK: u32 = 0x1F2937;
const OFFICIAL_TEXT_RED: u32 = 0xFF0000;
const OFFICIAL_TEXT_HINT: u32 = 0x5A6B7B;
const OFFICIAL_BORDER_DATA: u32 = 0xB4BEC9;
const OFFICIAL_ZEBRA_BG: u32 = 0xF4F7FA;
const OFFICIAL_CATALOG_HDR_BG: u32 = 0x1F4E79;
const OFFICIAL_CATALOG_HDR_BORDER: u32 = 0x4F7AA6;
const OFFICIAL_TAB_CATALOG: u32 = 0x8497B0;

fn owning_section(sections: &[OfficialSectionSpan], col: u16) -> Option<&OfficialSectionSpan> {
    sections
        .iter()
        .find(|s| col >= s.start_col && col <= s.end_col)
}

fn official_banner_format(sec: &OfficialSectionSpan) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(12.0)
        .set_font_color(Color::RGB(FILL_WHITE))
        .set_background_color(Color::RGB(sec.banner_bg))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(sec.banner_bg))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1)
}

fn official_subgroup_format(sub: &crate::schema::OfficialSubGroupSpan) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(11.0)
        .set_font_color(Color::RGB(sub.fg))
        .set_background_color(Color::RGB(sub.bg))
        .set_border_left(FormatBorder::Thin)
        .set_border_left_color(Color::RGB(sub.border_color))
        .set_border_right(FormatBorder::Thin)
        .set_border_right_color(Color::RGB(sub.border_color))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(sub.border_color))
        .set_border_top(FormatBorder::Thin)
        .set_border_top_color(Color::RGB(sub.top_border_color))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

fn official_header_format(sec: &OfficialSectionSpan) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(11.0)
        .set_font_color(Color::RGB(OFFICIAL_TEXT_DARK))
        .set_background_color(Color::RGB(sec.header_bg))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(sec.border_color))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

fn official_rich_font_format(fg_rgb: u32) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(11.0)
        .set_font_color(Color::RGB(fg_rgb))
}

fn split_official_header_runs(text: &str) -> Vec<(&str, bool)> {
    if text.is_empty() {
        return Vec::new();
    }

    let mut red_bytes = vec![false; text.len()];
    let mut open_parens = Vec::new();
    let mut i = 0;
    while let Some(ch) = text[i..].chars().next() {
        let next_i = i + ch.len_utf8();
        match ch {
            '*' => red_bytes[i..next_i].fill(true),
            '(' => open_parens.push(i),
            ')' => {
                if let Some(start) = open_parens.pop() {
                    red_bytes[start..next_i].fill(true);
                }
            }
            _ => {}
        }
        i = next_i;
    }

    let mut runs = Vec::new();
    let mut run_start = 0;
    let mut current_red = red_bytes[0];
    let mut i = 0;
    while let Some(ch) = text[i..].chars().next() {
        let next_i = i + ch.len_utf8();
        let byte_red = red_bytes[i];
        if byte_red != current_red {
            if run_start < i {
                runs.push((&text[run_start..i], current_red));
            }
            run_start = i;
            current_red = byte_red;
        }
        i = next_i;
    }
    if run_start < text.len() {
        runs.push((&text[run_start..], current_red));
    }
    runs
}

struct OfficialHeaderRichStyle<'a> {
    cell: &'a Format,
    base_run: &'a Format,
    red_run: &'a Format,
}

struct CellSpan {
    first_row: u32,
    first_col: u16,
    last_row: u32,
    last_col: u16,
}

fn build_rich_segments<'a>(
    runs: &[(&'a str, bool)],
    style: &OfficialHeaderRichStyle<'a>,
) -> Vec<(&'a Format, &'a str)> {
    runs.iter()
        .map(|&(text, is_red)| {
            let fmt = if is_red {
                style.red_run
            } else {
                style.base_run
            };
            (fmt, text)
        })
        .collect()
}

fn write_official_styled_header_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    text: &str,
    style: OfficialHeaderRichStyle<'_>,
) -> Result<(), XlsxError> {
    let runs = split_official_header_runs(text);
    if runs.iter().any(|(_, is_red)| *is_red) {
        let segments = build_rich_segments(&runs, &style);
        ws.write_rich_string_with_format(row, col, &segments, style.cell)?;
    } else {
        ws.write_string_with_format(row, col, text, style.cell)?;
    }
    Ok(())
}

fn merge_official_styled_header_range(
    ws: &mut Worksheet,
    span: CellSpan,
    text: &str,
    style: OfficialHeaderRichStyle<'_>,
) -> Result<(), XlsxError> {
    let runs = split_official_header_runs(text);
    if runs.iter().any(|(_, is_red)| *is_red) {
        let segments = build_rich_segments(&runs, &style);
        ws.merge_range(
            span.first_row,
            span.first_col,
            span.last_row,
            span.last_col,
            "",
            style.cell,
        )?;
        ws.write_rich_string_with_format(span.first_row, span.first_col, &segments, style.cell)?;
    } else {
        ws.merge_range(
            span.first_row,
            span.first_col,
            span.last_row,
            span.last_col,
            text,
            style.cell,
        )?;
    }
    Ok(())
}

fn official_hint_format(sec: &OfficialSectionSpan) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_italic()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(OFFICIAL_TEXT_HINT))
        .set_background_color(Color::RGB(sec.hint_bg))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(sec.border_color))
        .set_align(FormatAlign::Top)
        .set_text_wrap()
}

fn official_data_cell_format(
    col_def: &OfficialColumnDef,
    is_zebra: bool,
    unlocked: bool,
) -> Format {
    let mut fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(11.0)
        .set_font_color(Color::RGB(OFFICIAL_TEXT_DARK))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(OFFICIAL_BORDER_DATA))
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap();

    if is_zebra {
        fmt = fmt.set_background_color(Color::RGB(OFFICIAL_ZEBRA_BG));
    } else {
        fmt = fmt.set_background_color(Color::RGB(FILL_WHITE));
    }

    match col_def.align {
        OfficialCellAlign::LeftIndent => {
            fmt = fmt.set_align(FormatAlign::Left);
        }
        OfficialCellAlign::Center => {
            fmt = fmt.set_align(FormatAlign::Center);
        }
    }

    if let Some(nf) = col_def.num_format {
        fmt = fmt.set_num_format(nf);
    }
    if unlocked {
        fmt = fmt.set_unlocked();
    }
    fmt
}

fn apply_readonly_protection(ws: &mut Worksheet) {
    let options = ProtectionOptions {
        select_locked_cells: true,
        select_unlocked_cells: true,
        format_columns: true,
        format_rows: true,
        ..ProtectionOptions::default()
    };
    ws.protect_with_options(&options);
}

fn normalize_exam_object_label(raw: &str) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = collapsed.to_lowercase();
    let stripped = lower
        .strip_prefix("ksk:")
        .or_else(|| lower.strip_prefix("ksk "))
        .unwrap_or(&lower)
        .trim();
    stripped.to_string()
}

fn resolve_exam_object_example_text<'a>(
    raw: &str,
    exam_objects: &'a [ExamObjectCatalogRow],
) -> &'a str {
    if let Some(exact) = exam_objects.iter().find(|row| row.description == raw) {
        return exact.description.as_str();
    }
    let norm = normalize_exam_object_label(raw);
    if !norm.is_empty()
        && let Some(matched) = exam_objects
            .iter()
            .find(|row| normalize_exam_object_label(&row.description) == norm)
    {
        return matched.description.as_str();
    }
    exam_objects[0].description.as_str()
}

fn write_official_example_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    col_def: &OfficialColumnDef,
    val: &ExampleVal,
    normal_text: &str,
    fmt: &Format,
) -> Result<(), XlsxError> {
    if let ExampleValKind::DateTime {
        year, month, day, ..
    } = val.kind()
    {
        let uses_text_or_general = col_def
            .num_format
            .is_none_or(|nf| nf == style::FMT_TEXT || nf == "@");
        if uses_text_or_general {
            let formatted = format!("{day:02}/{month:02}/{year:04}");
            ws.write_string_with_format(row, col, &formatted, fmt)?;
            return Ok(());
        }
    }
    write_example_cell(ws, row, col, val, normal_text, fmt)
}

fn build_numeric_or_date_validation(
    header: &str,
    spec: &ColumnSpec,
    field_meta: Option<&FieldMeta>,
    exam_date_col: Option<&str>,
    col_letter: &str,
    anchor_row_1based: u32,
) -> Result<Option<DataValidation>, XlsxError> {
    const EYE_TARGETS: &[&str] = &[
        "leftEyeGlasses",
        "leftEyeNoGlasses",
        "rightEyeGlasses",
        "rightEyeNoGlasses",
    ];
    const CIRC_TARGETS: &[&str] = &["waistCircumference", "chestCircumference"];

    let target = spec.target.as_str();
    let dv = if is_code_int_field(field_meta, target, spec.col_type) || target == "medicalRecordId"
    {
        Some(
            DataValidation::new()
                .allow_whole_number(DataValidationRule::GreaterThanOrEqualTo(0))
                .ignore_blank(true)
                .show_error_message(true)
                .set_error_style(DataValidationErrorStyle::Stop)
                .set_error_title("Mã không hợp lệ")?
                .set_error_message("Trường này yêu cầu số nguyên không âm (ví dụ: 100, 93, 3, 1).")?
                .show_input_message(false),
        )
    } else if let Some((lo, hi)) = field_meta.and_then(|f| f.soft_range)
        && spec.col_type == ColumnType::Int
    {
        Some(
            DataValidation::new()
                .allow_whole_number(DataValidationRule::Between(lo as i32, hi as i32))
                .ignore_blank(true)
                .show_error_message(true)
                .set_error_style(DataValidationErrorStyle::Warning)
                .set_error_title(truncate_title(header))?
                .set_error_message(format!(
                    "Giá trị nên trong khoảng {}–{}.",
                    format_bound(lo),
                    format_bound(hi)
                ))?
                .show_input_message(false),
        )
    } else if let Some((lo, hi)) = field_meta.and_then(|f| f.soft_range)
        && matches!(
            spec.col_type,
            ColumnType::Float | ColumnType::StrNum | ColumnType::Money
        )
    {
        Some(
            DataValidation::new()
                .allow_decimal_number(DataValidationRule::Between(lo, hi))
                .ignore_blank(true)
                .show_error_message(true)
                .set_error_style(DataValidationErrorStyle::Warning)
                .set_error_title(truncate_title(header))?
                .set_error_message(format!(
                    "Giá trị nên trong khoảng {}–{}.",
                    format_bound(lo),
                    format_bound(hi)
                ))?
                .show_input_message(false),
        )
    } else if EYE_TARGETS.contains(&target) {
        Some(
            DataValidation::new()
                .allow_whole_number(DataValidationRule::Between(0, 10))
                .ignore_blank(true)
                .show_error_message(true)
                .set_error_style(DataValidationErrorStyle::Warning)
                .set_error_title(truncate_title(header))?
                .set_error_message("Thị lực thường từ 0 đến 10.")?
                .show_input_message(false),
        )
    } else if CIRC_TARGETS.contains(&target) {
        Some(
            DataValidation::new()
                .allow_decimal_number(DataValidationRule::Between(20.0, 250.0))
                .ignore_blank(true)
                .show_error_message(true)
                .set_error_style(DataValidationErrorStyle::Warning)
                .set_error_title(truncate_title(header))?
                .set_error_message("Chu vi thường từ 20 đến 250 cm.")?
                .show_input_message(false),
        )
    } else if target == "examinationDate" && spec.col_type == ColumnType::Datetime {
        Some(
            DataValidation::new()
                .allow_date_formula(DataValidationRule::Between(
                    Formula::new("=DATE(2000,1,1)"),
                    Formula::new("=DATE(2100,12,31)"),
                ))
                .ignore_blank(true)
                .show_error_message(true)
                .set_error_style(DataValidationErrorStyle::Warning)
                .set_error_title("Ngày khám")?
                .set_error_message("Vui lòng nhập ngày hợp lệ (dd/mm/yyyy).")?
                .show_input_message(false),
        )
    } else if target == "finishExaminationDate"
        && spec.col_type == ColumnType::Datetime
        && let Some(exam_col) = exam_date_col
    {
        let formula = format!(
            "=OR(${col_letter}{anchor_row_1based}=\"\",${exam_col}{anchor_row_1based}=\"\",${col_letter}{anchor_row_1based}>=${exam_col}{anchor_row_1based})"
        );
        let cleaned = header
            .replace('*', "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let label = if cleaned.is_empty() {
            "Giờ kết thúc"
        } else {
            cleaned.as_str()
        };
        Some(
            DataValidation::new()
                .allow_custom(Formula::new(formula))
                .ignore_blank(true)
                .show_error_message(true)
                .set_error_style(DataValidationErrorStyle::Warning)
                .set_error_title(truncate_title(label))?
                .set_error_message(format!("{label} phải bằng hoặc sau Ngày khám."))?
                .show_input_message(false),
        )
    } else {
        None
    };

    Ok(dv)
}

struct OfficialValidationContext<'a> {
    schema: &'a dyn RecordSchema,
    mapping: &'a MappingConfig,
    layout: &'a Official4RowLayout,
    catalogs: Option<&'a TemplateCatalogData>,
    last_data_row: u32,
    id_col_letter: &'a str,
    name_col_letter: Option<&'a str>,
    exam_date_col: Option<&'a str>,
}

fn add_official_validations_and_cf(
    ws: &mut Worksheet,
    ctx: &OfficialValidationContext<'_>,
) -> Result<(), XlsxError> {
    let schema = ctx.schema;
    let mapping = ctx.mapping;
    let layout = ctx.layout;
    let catalogs = ctx.catalogs;
    let last_data_row = ctx.last_data_row;
    let id_col_letter = ctx.id_col_letter;
    let name_col_letter = ctx.name_col_letter;
    let exam_date_col = ctx.exam_date_col;
    let cf_missing_req_fmt = Format::new()
        .set_background_color(Color::RGB(FILL_ERR_SOFT))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_ROSE));
    let cf_out_of_range_fmt = Format::new()
        .set_bold()
        .set_font_color(Color::RGB(COLOR_WARN))
        .set_background_color(Color::RGB(FILL_WARN_SOFT));

    let anchor_row_1based = OFFICIAL_FIRST_DATA_ROW + 1; // Row 5

    for (c_idx, col_def) in layout.columns.iter().enumerate() {
        let col = c_idx as u16;
        let letter = col_to_excel_letter(col);
        let spec_opt = col_def.canonical_key.and_then(|k| mapping.columns.get(k));
        let field_meta = spec_opt.and_then(|s| find_field(schema, &s.target));

        let custom_dv: Option<DataValidation> = if let Some(spec) = spec_opt
            && !spec.options.is_empty()
        {
            let refs: Vec<&str> = spec.options.iter().map(String::as_str).collect();
            let style = if spec.strict == Some(true) {
                DataValidationErrorStyle::Stop
            } else {
                DataValidationErrorStyle::Warning
            };
            Some(
                DataValidation::new()
                    .allow_list_strings(&refs)?
                    .ignore_blank(true)
                    .show_error_message(true)
                    .set_error_style(style)
                    .set_error_title(truncate_title(col_def.header))?
                    .set_error_message("Vui lòng chọn giá trị hợp lệ từ danh sách.")?
                    .show_input_message(false),
            )
        } else {
            None
        };

        let dv = if custom_dv.is_some() {
            custom_dv
        } else {
            match col_def.dropdown {
                OfficialColumnDropdown::Inline { options, strict } if !options.is_empty() => {
                    let style = if strict {
                        DataValidationErrorStyle::Stop
                    } else {
                        DataValidationErrorStyle::Warning
                    };
                    Some(
                        DataValidation::new()
                            .allow_list_strings(options)?
                            .ignore_blank(true)
                            .show_error_message(true)
                            .set_error_style(style)
                            .set_error_title(truncate_title(col_def.header))?
                            .set_error_message("Vui lòng chọn giá trị hợp lệ từ danh sách.")?
                            .show_input_message(false),
                    )
                }
                OfficialColumnDropdown::ProvinceRef => {
                    if catalogs.is_some_and(|c| !c.provinces.is_empty()) {
                        Some(
                            DataValidation::new()
                                .allow_list_formula(Formula::new("=refAddress"))
                                .ignore_blank(true)
                                .show_error_message(true)
                                .set_error_style(DataValidationErrorStyle::Stop)
                                .set_error_title("Tỉnh / Thành phố")?
                                .set_error_message(
                                    "Vui lòng chọn Tỉnh/Thành phố từ danh mục 'DM Địa chỉ'.",
                                )?
                                .show_input_message(false),
                        )
                    } else {
                        None
                    }
                }
                OfficialColumnDropdown::WardCascadeRef { province_col } => {
                    if let Some(cat) = catalogs
                        && !cat.wards.is_empty()
                    {
                        let ward_end = 1 + cat.wards.len();
                        let prov_letter = col_to_excel_letter(province_col);
                        let formula = format!(
                            "=OFFSET('DM Địa chỉ'!$D$2,MATCH(${prov_letter}5,'DM Địa chỉ'!$C$2:$C${ward_end},0)-1,0,COUNTIF('DM Địa chỉ'!$C$2:$C${ward_end},${prov_letter}5),1)"
                        );
                        Some(
                            DataValidation::new()
                                .allow_list_formula(Formula::new(formula))
                                .ignore_blank(true)
                                .show_error_message(true)
                                .set_error_style(DataValidationErrorStyle::Stop)
                                .set_error_title("Xã / Phường")?
                                .set_error_message(
                                    "Vui lòng chọn Xã/Phường thuộc Tỉnh/Thành phố đã chọn.",
                                )?
                                .show_input_message(false),
                        )
                    } else {
                        None
                    }
                }
                OfficialColumnDropdown::JobRef => {
                    if catalogs.is_some_and(|c| !c.jobs.is_empty()) {
                        Some(
                            DataValidation::new()
                                .allow_list_formula(Formula::new("=refJobs"))
                                .ignore_blank(true)
                                .show_error_message(true)
                                .set_error_style(DataValidationErrorStyle::Stop)
                                .set_error_title("Nghề nghiệp")?
                                .set_error_message(
                                    "Vui lòng chọn Nghề nghiệp từ danh mục 'DM Nghề nghiệp'.",
                                )?
                                .show_input_message(false),
                        )
                    } else {
                        None
                    }
                }
                OfficialColumnDropdown::ExamObjectRef => {
                    if catalogs.is_some_and(|c| !c.exam_objects.is_empty()) {
                        Some(
                            DataValidation::new()
                                .allow_list_formula(Formula::new("=refExamObjects"))
                                .ignore_blank(true)
                                .show_error_message(true)
                                .set_error_style(DataValidationErrorStyle::Stop)
                                .set_error_title("Đối tượng khám")?
                                .set_error_message(
                                    "Vui lòng chọn đối tượng từ sheet 'DM Mã đối tượng KSK'.",
                                )?
                                .show_input_message(false),
                        )
                    } else {
                        None
                    }
                }
                OfficialColumnDropdown::None | OfficialColumnDropdown::Inline { .. } => {
                    if let Some(spec) = spec_opt {
                        build_numeric_or_date_validation(
                            col_def.header,
                            spec,
                            field_meta,
                            exam_date_col,
                            &letter,
                            anchor_row_1based,
                        )?
                    } else {
                        None
                    }
                }
            }
        };

        if let Some(rule) = dv {
            ws.add_data_validation(OFFICIAL_FIRST_DATA_ROW, col, last_data_row, col, &rule)?;
        }

        let is_req = col_def.required
            || spec_opt.is_some_and(|s| s.required)
            || col_def.canonical_key == Some(mapping.identifier.column.as_str());
        if is_req && !col_def.is_auto_seq {
            let missing_formula = match name_col_letter {
                Some(name_col) => format!(
                    "=AND(OR(${name_col}{anchor_row_1based}<>\"\",${id_col_letter}{anchor_row_1based}<>\"\"),{letter}{anchor_row_1based}=\"\")"
                ),
                None => format!(
                    "=AND(${id_col_letter}{anchor_row_1based}<>\"\",{letter}{anchor_row_1based}=\"\")"
                ),
            };
            let cf = ConditionalFormatFormula::new()
                .set_rule(Formula::new(missing_formula))
                .set_format(&cf_missing_req_fmt);
            ws.add_conditional_format(OFFICIAL_FIRST_DATA_ROW, col, last_data_row, col, &cf)?;
        }

        if let Some((lo, hi)) = field_meta.and_then(|f| f.soft_range) {
            let cf = ConditionalFormatFormula::new()
                .set_rule(Formula::new(format!(
                    "=AND(ISNUMBER({letter}{anchor_row_1based}),OR({letter}{anchor_row_1based}<{lo},{letter}{anchor_row_1based}>{hi}))"
                )))
                .set_format(&cf_out_of_range_fmt);
            ws.add_conditional_format(OFFICIAL_FIRST_DATA_ROW, col, last_data_row, col, &cf)?;
        }
    }

    Ok(())
}

fn official_catalog_header_format() -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(11.0)
        .set_font_color(Color::RGB(FILL_WHITE))
        .set_background_color(Color::RGB(OFFICIAL_CATALOG_HDR_BG))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(OFFICIAL_CATALOG_HDR_BORDER))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

fn official_catalog_cell_format(
    is_zebra: bool,
    center: bool,
    text_fmt: bool,
    wrap: bool,
) -> Format {
    let mut fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(11.0)
        .set_font_color(Color::RGB(OFFICIAL_TEXT_DARK))
        .set_background_color(Color::RGB(if is_zebra {
            OFFICIAL_ZEBRA_BG
        } else {
            FILL_WHITE
        }))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(OFFICIAL_BORDER_DATA))
        .set_align(FormatAlign::VerticalCenter);

    if center {
        fmt = fmt.set_align(FormatAlign::Center);
    } else {
        fmt = fmt.set_align(FormatAlign::Left);
    }
    if wrap {
        fmt = fmt.set_text_wrap();
    }
    if text_fmt {
        fmt = fmt.set_num_format(style::FMT_TEXT);
    }
    fmt
}

fn build_exam_object_catalog_sheet(
    wb: &mut Workbook,
    rows: &[ExamObjectCatalogRow],
    protect: bool,
) -> Result<(), XlsxError> {
    let ws = wb.add_worksheet();
    ws.set_name("DM Mã đối tượng KSK")?;
    ws.set_tab_color(Color::RGB(OFFICIAL_TAB_CATALOG));
    ws.set_zoom(100);
    ws.set_column_width(0, 7.0)?;
    ws.set_column_width(1, 16.0)?;
    ws.set_column_width(2, 72.0)?;
    ws.set_column_width(3, 56.0)?;

    let fmt_hdr = official_catalog_header_format();
    ws.set_row_height(0, 28.0)?;
    for (c, h) in ["TT", "Mã đối tượng", "Tên đối tượng KSK", "Ghi chú"]
        .iter()
        .enumerate()
    {
        ws.write_string_with_format(0, c as u16, *h, &fmt_hdr)?;
    }

    let fmt_center_w = official_catalog_cell_format(false, true, false, false);
    let fmt_center_z = official_catalog_cell_format(true, true, false, false);
    let fmt_code_w = official_catalog_cell_format(false, true, true, false);
    let fmt_code_z = official_catalog_cell_format(true, true, true, false);
    let fmt_left_w = official_catalog_cell_format(false, false, false, true);
    let fmt_left_z = official_catalog_cell_format(true, false, false, true);

    for (idx, item) in rows.iter().enumerate() {
        let r = 1 + idx as u32;
        let is_zebra = idx % 2 == 1;
        ws.write_number_with_format(
            r,
            0,
            (idx + 1) as f64,
            if is_zebra {
                &fmt_center_z
            } else {
                &fmt_center_w
            },
        )?;
        ws.write_string_with_format(
            r,
            1,
            &item.code,
            if is_zebra { &fmt_code_z } else { &fmt_code_w },
        )?;
        ws.write_string_with_format(
            r,
            2,
            &item.description,
            if is_zebra { &fmt_left_z } else { &fmt_left_w },
        )?;
        ws.write_string_with_format(
            r,
            3,
            &item.note,
            if is_zebra { &fmt_left_z } else { &fmt_left_w },
        )?;
    }

    ws.set_freeze_panes(1, 0)?;
    if protect {
        apply_readonly_protection(ws);
    }
    Ok(())
}

fn build_address_catalog_sheet(
    wb: &mut Workbook,
    provinces: &[ProvinceCatalogRow],
    wards: &[WardCatalogRow],
    protect: bool,
) -> Result<(), XlsxError> {
    let ws = wb.add_worksheet();
    ws.set_name("DM Địa chỉ")?;
    ws.set_tab_color(Color::RGB(OFFICIAL_TAB_CATALOG));
    ws.set_zoom(100);
    ws.set_column_width(0, 28.0)?;
    ws.set_column_width(1, 11.0)?;
    ws.set_column_width(2, 28.0)?;
    ws.set_column_width(3, 34.0)?;
    ws.set_column_width(4, 11.0)?;
    ws.set_column_width(5, 14.0)?;

    let fmt_hdr = official_catalog_header_format();
    ws.set_row_height(0, 28.0)?;
    for (c, h) in [
        "Tỉnh / Thành phố",
        "Mã tỉnh",
        "Tỉnh / Thành phố (Xã)",
        "Xã / Phường",
        "Mã tỉnh",
        "Mã xã / phường",
    ]
    .iter()
    .enumerate()
    {
        ws.write_string_with_format(0, c as u16, *h, &fmt_hdr)?;
    }

    let fmt_left_w = official_catalog_cell_format(false, false, false, true);
    let fmt_left_z = official_catalog_cell_format(true, false, false, true);
    let fmt_code_w = official_catalog_cell_format(false, true, true, false);
    let fmt_code_z = official_catalog_cell_format(true, true, true, false);

    let total_rows = provinces.len().max(wards.len());
    for idx in 0..total_rows {
        let r = 1 + idx as u32;
        let is_zebra = idx % 2 == 1;
        let left_fmt = if is_zebra { &fmt_left_z } else { &fmt_left_w };
        let code_fmt = if is_zebra { &fmt_code_z } else { &fmt_code_w };

        if let Some(prov) = provinces.get(idx) {
            ws.write_string_with_format(r, 0, &prov.name, left_fmt)?;
            ws.write_string_with_format(r, 1, &prov.code, code_fmt)?;
        }
        if let Some(ward) = wards.get(idx) {
            ws.write_string_with_format(r, 2, &ward.province_name, left_fmt)?;
            ws.write_string_with_format(r, 3, &ward.ward_name, left_fmt)?;
            ws.write_string_with_format(r, 4, &ward.province_code, code_fmt)?;
            ws.write_string_with_format(r, 5, &ward.ward_code, code_fmt)?;
        }
    }

    ws.set_freeze_panes(1, 0)?;
    if protect {
        apply_readonly_protection(ws);
    }
    Ok(())
}

fn build_job_catalog_sheet(
    wb: &mut Workbook,
    jobs: &[JobCatalogRow],
    protect: bool,
) -> Result<(), XlsxError> {
    let ws = wb.add_worksheet();
    ws.set_name("DM Nghề nghiệp")?;
    ws.set_tab_color(Color::RGB(OFFICIAL_TAB_CATALOG));
    ws.set_zoom(100);
    ws.set_column_width(0, 56.0)?;
    ws.set_column_width(1, 18.0)?;

    let fmt_hdr = official_catalog_header_format();
    ws.set_row_height(0, 28.0)?;
    ws.write_string_with_format(0, 0, "Tên nghề nghiệp", &fmt_hdr)?;
    ws.write_string_with_format(0, 1, "Mã nghề nghiệp", &fmt_hdr)?;

    let fmt_left_w = official_catalog_cell_format(false, false, false, true);
    let fmt_left_z = official_catalog_cell_format(true, false, false, true);
    let fmt_code_w = official_catalog_cell_format(false, true, true, false);
    let fmt_code_z = official_catalog_cell_format(true, true, true, false);

    for (idx, job) in jobs.iter().enumerate() {
        let r = 1 + idx as u32;
        let is_zebra = idx % 2 == 1;
        ws.write_string_with_format(
            r,
            0,
            &job.name,
            if is_zebra { &fmt_left_z } else { &fmt_left_w },
        )?;
        ws.write_string_with_format(
            r,
            1,
            &job.code,
            if is_zebra { &fmt_code_z } else { &fmt_code_w },
        )?;
    }

    ws.set_freeze_panes(1, 0)?;
    if protect {
        apply_readonly_protection(ws);
    }
    Ok(())
}

fn build_official_4row_workbook(
    schema: &dyn RecordSchema,
    mapping: &MappingConfig,
    layout: &Official4RowLayout,
    catalogs: Option<&TemplateCatalogData>,
    options: TemplateOptions,
) -> Result<Workbook, XlsxError> {
    let mut wb = Workbook::new();
    let default_fmt = Format::new().set_font_name(FONT_NAME).set_font_size(11.0);
    wb.set_default_format(&default_fmt, 20, 64)?;

    if let Some(ts) = catalogs
        .and_then(|c| c.synced_at_display.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let props = DocProperties::new().set_comment(format!("Đồng bộ danh mục: {ts}"));
        wb.set_properties(&props);
    }

    let ws = wb.add_worksheet();
    ws.set_name(layout.sheet_name)?;
    configure_data_sheet_page(ws, TAB_DATA, 0, 3)?;
    ws.set_active(true);
    ws.set_formula_result_default("");

    ws.set_row_height(0, 28.0)?;
    ws.set_row_height(1, 26.0)?;
    ws.set_row_height(2, 57.0)?;
    ws.set_row_height(3, 102.0)?;

    for sec in layout.sections {
        let banner_fmt = official_banner_format(sec);
        if sec.merge_rows_1_2 {
            ws.merge_range(0, sec.start_col, 1, sec.end_col, sec.title, &banner_fmt)?;
        } else if sec.start_col < sec.end_col {
            ws.merge_range(0, sec.start_col, 0, sec.end_col, sec.title, &banner_fmt)?;
        } else {
            ws.write_string_with_format(0, sec.start_col, sec.title, &banner_fmt)?;
        }
    }

    let red_run_fmt = official_rich_font_format(OFFICIAL_TEXT_RED);
    let header_base_run_fmt = official_rich_font_format(OFFICIAL_TEXT_DARK);

    let mut covered_row3 = vec![false; layout.columns.len()];
    for sub in layout.sub_groups {
        let sub_fmt = official_subgroup_format(sub);
        let sub_base_run_fmt = official_rich_font_format(sub.fg);
        let sub_style = OfficialHeaderRichStyle {
            cell: &sub_fmt,
            base_run: &sub_base_run_fmt,
            red_run: &red_run_fmt,
        };
        if sub.merge_rows_2_3 {
            merge_official_styled_header_range(
                ws,
                CellSpan {
                    first_row: 1,
                    first_col: sub.start_col,
                    last_row: 2,
                    last_col: sub.end_col,
                },
                sub.title,
                sub_style,
            )?;
            for col in sub.start_col..=sub.end_col {
                if let Some(slot) = covered_row3.get_mut(col as usize) {
                    *slot = true;
                }
            }
        } else if sub.start_col < sub.end_col {
            merge_official_styled_header_range(
                ws,
                CellSpan {
                    first_row: 1,
                    first_col: sub.start_col,
                    last_row: 1,
                    last_col: sub.end_col,
                },
                sub.title,
                sub_style,
            )?;
        } else {
            write_official_styled_header_cell(ws, 1, sub.start_col, sub.title, sub_style)?;
        }
    }

    let mut header_fmts: Vec<Format> = Vec::with_capacity(layout.sections.len());
    let mut hint_fmts: Vec<Format> = Vec::with_capacity(layout.sections.len());
    for sec in layout.sections {
        header_fmts.push(official_header_format(sec));
        hint_fmts.push(official_hint_format(sec));
    }

    for (c_idx, col_def) in layout.columns.iter().enumerate() {
        let col = c_idx as u16;
        let sec_idx = layout
            .sections
            .iter()
            .position(|s| col >= s.start_col && col <= s.end_col);
        let fallback_sec = owning_section(layout.sections, col);

        if !covered_row3[c_idx] {
            if let Some(si) = sec_idx {
                let header_style = OfficialHeaderRichStyle {
                    cell: &header_fmts[si],
                    base_run: &header_base_run_fmt,
                    red_run: &red_run_fmt,
                };
                write_official_styled_header_cell(ws, 2, col, col_def.header, header_style)?;
            } else if let Some(sec) = fallback_sec {
                let fallback_fmt = official_header_format(sec);
                let header_style = OfficialHeaderRichStyle {
                    cell: &fallback_fmt,
                    base_run: &header_base_run_fmt,
                    red_run: &red_run_fmt,
                };
                write_official_styled_header_cell(ws, 2, col, col_def.header, header_style)?;
            }
        }

        if let Some(si) = sec_idx {
            ws.write_string_with_format(3, col, col_def.hint, &hint_fmts[si])?;
        } else if let Some(sec) = fallback_sec {
            ws.write_string_with_format(3, col, col_def.hint, &official_hint_format(sec))?;
        }

        ws.set_column_width(col, col_def.width)?;
    }

    let data_count = layout.data_row_count.max(1);
    let last_data_row = OFFICIAL_FIRST_DATA_ROW + data_count - 1;
    ws.set_freeze_panes(layout.freeze_rows, layout.freeze_cols)?;
    if !layout.columns.is_empty() {
        ws.autofilter(3, 0, last_data_row, (layout.columns.len() - 1) as u16)?;
    }

    let id_col_letter = layout
        .columns
        .iter()
        .position(|c| {
            c.canonical_key == Some(mapping.identifier.column.as_str())
                || c.canonical_key
                    .and_then(|k| mapping.columns.get(k))
                    .is_some_and(|s| {
                        s.target == "citizenIdentification" || s.target == "medicalIdentifierCode"
                    })
        })
        .map(|idx| col_to_excel_letter(idx as u16))
        .unwrap_or_else(|| {
            if layout.columns.len() > 4 {
                "E".to_string()
            } else {
                "A".to_string()
            }
        });

    let name_col_letter = layout
        .columns
        .iter()
        .position(|c| {
            c.canonical_key
                .and_then(|k| mapping.columns.get(k))
                .is_some_and(|s| s.target == "fullname")
        })
        .map(|idx| col_to_excel_letter(idx as u16))
        .or_else(|| (layout.columns.len() > 1).then(|| "B".to_string()));

    let exam_date_col = layout
        .columns
        .iter()
        .position(|c| {
            c.canonical_key
                .and_then(|k| mapping.columns.get(k))
                .is_some_and(|s| s.target == "examinationDate")
        })
        .map(|idx| col_to_excel_letter(idx as u16));

    let cell_formats: Vec<[Format; 2]> = layout
        .columns
        .iter()
        .map(|col_def| {
            let unlocked = options.protect && !col_def.is_auto_seq;
            [
                official_data_cell_format(col_def, false, unlocked),
                official_data_cell_format(col_def, true, unlocked),
            ]
        })
        .collect();

    let normal_text = EXAMPLE_NORMAL_TEXT;

    for row in OFFICIAL_FIRST_DATA_ROW..=last_data_row {
        let is_example_row = options.examples && row < OFFICIAL_FIRST_DATA_ROW + 2;
        let zebra = (row % 2 == 1) as usize;
        let excel_row = row + 1;

        for (c_idx, col_def) in layout.columns.iter().enumerate() {
            let col = c_idx as u16;
            let fmt = &cell_formats[c_idx][zebra];

            if col_def.is_auto_seq {
                let formula_str = match &name_col_letter {
                    Some(name_col) => format!(
                        "=IF(AND(${name_col}{excel_row}=\"\",${id_col_letter}{excel_row}=\"\"),\"\",ROW()-4)"
                    ),
                    None => format!("=IF(${id_col_letter}{excel_row}=\"\",\"\",ROW()-4)"),
                };
                let cached = if options.examples && row == OFFICIAL_FIRST_DATA_ROW {
                    "1"
                } else if options.examples && row == OFFICIAL_FIRST_DATA_ROW + 1 {
                    "2"
                } else {
                    ""
                };
                let formula = Formula::new(formula_str).set_result(cached);
                ws.write_formula_with_format(row, col, formula, fmt)?;
            } else if is_example_row {
                let ex_idx = (row - OFFICIAL_FIRST_DATA_ROW) as usize;
                let ex_val = col_def.examples[ex_idx];
                if col_def.dropdown == OfficialColumnDropdown::ExamObjectRef
                    && let Some(cat) = catalogs
                    && !cat.exam_objects.is_empty()
                    && let ExampleValKind::Str(raw_ex) = ex_val.kind()
                {
                    let resolved = resolve_exam_object_example_text(raw_ex, &cat.exam_objects);
                    ws.write_string_with_format(row, col, resolved, fmt)?;
                } else {
                    write_official_example_cell(ws, row, col, col_def, &ex_val, normal_text, fmt)?;
                }
            } else {
                ws.write_blank(row, col, fmt)?;
            }
        }
    }

    let sel_row = if options.examples {
        OFFICIAL_FIRST_DATA_ROW + 2
    } else {
        OFFICIAL_FIRST_DATA_ROW
    };
    let sel_col = layout
        .freeze_cols
        .min(layout.columns.len().saturating_sub(1) as u16);
    ws.set_selection(sel_row, sel_col, sel_row, sel_col)?;

    add_official_validations_and_cf(
        ws,
        &OfficialValidationContext {
            schema,
            mapping,
            layout,
            catalogs,
            last_data_row,
            id_col_letter: &id_col_letter,
            name_col_letter: name_col_letter.as_deref(),
            exam_date_col: exam_date_col.as_deref(),
        },
    )?;

    if options.protect {
        apply_protection(ws);
    }

    if let Some(cat) = catalogs {
        if !cat.exam_objects.is_empty() {
            let obj_end = 1 + cat.exam_objects.len();
            wb.define_name(
                "refExamObjects",
                &format!("='DM Mã đối tượng KSK'!$C$2:$C${obj_end}"),
            )?;
        }
        if !cat.provinces.is_empty() {
            let prov_end = 1 + cat.provinces.len();
            wb.define_name("refAddress", &format!("='DM Địa chỉ'!$A$2:$A${prov_end}"))?;
        }
        if !cat.jobs.is_empty() {
            let job_end = 1 + cat.jobs.len();
            wb.define_name("refJobs", &format!("='DM Nghề nghiệp'!$A$2:$A${job_end}"))?;
        }
    }

    let empty_exam: &[ExamObjectCatalogRow] = &[];
    let empty_prov: &[ProvinceCatalogRow] = &[];
    let empty_ward: &[WardCatalogRow] = &[];
    let empty_job: &[JobCatalogRow] = &[];

    build_exam_object_catalog_sheet(
        &mut wb,
        catalogs.map_or(empty_exam, |c| c.exam_objects.as_slice()),
        options.protect,
    )?;
    build_address_catalog_sheet(
        &mut wb,
        catalogs.map_or(empty_prov, |c| c.provinces.as_slice()),
        catalogs.map_or(empty_ward, |c| c.wards.as_slice()),
        options.protect,
    )?;
    build_job_catalog_sheet(
        &mut wb,
        catalogs.map_or(empty_job, |c| c.jobs.as_slice()),
        options.protect,
    )?;

    Ok(wb)
}

/// Write an `.xlsx` template derived from `schema` + `mapping` with optional embedded catalogs.
pub fn make_template_with_catalogs(
    out_path: &Path,
    mapping: &MappingConfig,
    schema: &dyn RecordSchema,
    catalogs: Option<&TemplateCatalogData>,
    options: TemplateOptions,
) -> Result<PathBuf, NexaError> {
    let effective_mapping = match options.mode {
        TemplateMode::Create => mapping.clone(),
        TemplateMode::Update => filter_update_mapping(mapping)?,
        TemplateMode::Delete => filter_delete_mapping(mapping)?,
    };

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut wb = if options.mode == TemplateMode::Create
        && let Some(layout) = schema.official_4row_layout()
    {
        build_official_4row_workbook(schema, &effective_mapping, layout, catalogs, options)
    } else {
        build_workbook(
            schema,
            &effective_mapping,
            options.mode,
            options.examples,
            options.protect,
            options.brand_label,
        )
    }
    .map_err(|e| NexaError::Config(format!("Failed to build Excel template: {e}")))?;

    wb.save(out_path).map_err(|e| {
        NexaError::Config(format!(
            "Failed to write Excel template {}: {e}",
            out_path.display()
        ))
    })?;

    Ok(out_path.to_path_buf())
}

/// Write an `.xlsx` template derived from `schema` + `mapping` for `mode`.
pub fn make_template(
    schema: &dyn RecordSchema,
    mapping: &MappingConfig,
    mode: TemplateMode,
    out_path: &Path,
    examples: bool,
    protect: bool,
) -> Result<PathBuf, NexaError> {
    make_template_with_catalogs(
        out_path,
        mapping,
        schema,
        None,
        TemplateOptions {
            mode,
            examples,
            protect,
            brand_label: None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ExportSource, FieldGroup, FieldSection};

    fn dummy_field(
        api_path: &'static str,
        kind: FieldKind,
        default_value: FieldDefault,
    ) -> FieldMeta {
        FieldMeta {
            id: api_path,
            api_path,
            section: FieldSection::RecordInfo,
            group: FieldGroup::VisitInfo,
            kind,
            default_value,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: api_path,
            label_en: api_path,
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        }
    }

    #[test]
    fn is_code_int_field_respects_col_type_and_field_kind() {
        let str_reason = dummy_field("reasonCode", FieldKind::String, FieldDefault::Fixed("100"));
        let int_reason = dummy_field("reasonCode", FieldKind::Integer, FieldDefault::Fixed("100"));
        let int_schema_code =
            dummy_field("healthType", FieldKind::Integer, FieldDefault::Fixed("1"));

        // reasonCode with ColumnType::Str must never be treated as integer code
        assert!(!is_code_int_field(
            Some(&str_reason),
            "reasonCode",
            ColumnType::Str
        ));
        assert!(!is_code_int_field(None, "reasonCode", ColumnType::Str));
        assert!(!is_code_int_field(
            Some(&int_reason),
            "reasonCode",
            ColumnType::Str
        ));

        // Legacy target with ColumnType::Int is true for None or FieldKind::Integer, false for FieldKind::String
        assert!(is_code_int_field(None, "reasonCode", ColumnType::Int));
        assert!(is_code_int_field(
            Some(&int_reason),
            "reasonCode",
            ColumnType::Int
        ));
        assert!(!is_code_int_field(
            Some(&str_reason),
            "reasonCode",
            ColumnType::Int
        ));

        // Non-legacy schema Integer code field with non-None default
        assert!(is_code_int_field(
            Some(&int_schema_code),
            "healthType",
            ColumnType::Int
        ));
        assert!(!is_code_int_field(
            Some(&int_schema_code),
            "healthType",
            ColumnType::Str
        ));
    }

    #[test]
    fn number_format_for_distinguishes_date_only_from_datetime() {
        let date_only_spec = ColumnSpec {
            target: "examinationDate".to_string(),
            col_type: ColumnType::Datetime,
            required: true,
            out_format: "%d/%m/%Y".to_string(),
            default_time: None,
            options: Vec::new(),
            strict: None,
        };
        let datetime_spec = ColumnSpec {
            target: "finishExaminationDate".to_string(),
            col_type: ColumnType::Datetime,
            required: true,
            out_format: "%d/%m/%Y %H:%M:%S".to_string(),
            default_time: None,
            options: Vec::new(),
            strict: None,
        };

        let date_col = TemplateColumn {
            header: "Ngày khám",
            section: TemplateSection::ClinicalExam,
            source: ColSource::Mapped {
                header: "Ngày khám",
                spec: &date_only_spec,
            },
        };
        let dt_col = TemplateColumn {
            header: "Giờ kết thúc",
            section: TemplateSection::ClinicalExam,
            source: ColSource::Mapped {
                header: "Giờ kết thúc",
                spec: &datetime_spec,
            },
        };

        assert_eq!(
            number_format_for(&date_col, "Mã định danh"),
            Some(style::FMT_DATE)
        );
        assert_eq!(
            number_format_for(&dt_col, "Mã định danh"),
            Some(style::FMT_DATETIME)
        );
    }

    #[test]
    fn split_official_header_runs_highlights_asterisks_units_and_notes() {
        let cases: &[(&str, &[(&str, bool)])] = &[
            ("HBsAg", &[("HBsAg", false)]),
            ("Họ và tên*", &[("Họ và tên", false), ("*", true)]),
            ("Cân nặng (kg)*", &[("Cân nặng ", false), ("(kg)*", true)]),
            ("Mạch (lần/phút)", &[("Mạch ", false), ("(lần/phút)", true)]),
            (
                "Không kính - Mắt phải\n(../10)",
                &[("Không kính - Mắt phải\n", false), ("(../10)", true)],
            ),
            (
                "Khám Tai trái - Nói thường\n(m)",
                &[("Khám Tai trái - Nói thường\n", false), ("(m)", true)],
            ),
            (
                "KHÁM SẢN PHỤ KHOA (đối với nữ)",
                &[("KHÁM SẢN PHỤ KHOA ", false), ("(đối với nữ)", true)],
            ),
            (
                "Các bệnh về mắt (nếu có)",
                &[("Các bệnh về mắt ", false), ("(nếu có)", true)],
            ),
            ("Hồng cầu (T/L)", &[("Hồng cầu ", false), ("(T/L)", true)]),
            ("HbA1c (%)", &[("HbA1c ", false), ("(%)", true)]),
            (
                "Creatinin (µmol/l)",
                &[("Creatinin ", false), ("(µmol/l)", true)],
            ),
            (
                "Mã bệnh theo ICD-10*\n(Ghi theo mã ICD-10)",
                &[
                    ("Mã bệnh theo ICD-10", false),
                    ("*", true),
                    ("\n", false),
                    ("(Ghi theo mã ICD-10)", true),
                ],
            ),
            ("Test (unclosed", &[("Test (unclosed", false)]),
            ("", &[]),
        ];

        for &(input, expected) in cases {
            let runs = split_official_header_runs(input);
            assert_eq!(runs.as_slice(), expected, "mismatch for {input:?}");
            assert!(
                runs.iter().all(|(s, _)| !s.is_empty()),
                "empty slice emitted for {input:?}"
            );
            let joined: String = runs.iter().map(|(s, _)| *s).collect();
            assert_eq!(joined, input, "non-lossless split for {input:?}");
        }
    }

    #[test]
    fn guide_sheet_hero_title_is_neutral_by_default_and_appends_brand_label() {
        use std::collections::HashSet;

        use calamine::{Reader, open_workbook_auto};
        use indexmap::IndexMap;
        use serde_json::Value;
        use tempfile::tempdir;

        use crate::mapping::IdentifierSpec;
        use crate::schema::{
            field_by_id_from_fields, patient_detail_targets_from_fields,
            record_info_targets_from_fields, validate_payload_against_schema,
        };

        static FIELDS: [FieldMeta; 2] = [
            FieldMeta {
                id: "identifier.medicalIdentifierCode",
                api_path: "medicalIdentifierCode",
                section: FieldSection::Identifier,
                group: FieldGroup::PatientId,
                kind: FieldKind::String,
                default_value: FieldDefault::None,
                is_desc: false,
                is_money: false,
                soft_range: None,
                export_source: ExportSource::ListSummary,
                label_vi: "Mã định danh",
                label_en: "Identifier",
                hint_vi: "",
                range_label_vi: "",
                examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
            },
            FieldMeta {
                id: "recordInfo.medicalRecordId",
                api_path: "medicalRecordId",
                section: FieldSection::RecordInfo,
                group: FieldGroup::PatientId,
                kind: FieldKind::Integer,
                default_value: FieldDefault::None,
                is_desc: false,
                is_money: false,
                soft_range: None,
                export_source: ExportSource::ListSummary,
                label_vi: "Mã hồ sơ",
                label_en: "Record ID",
                hint_vi: "",
                range_label_vi: "",
                examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
            },
        ];

        struct MinimalSchema;
        impl RecordSchema for MinimalSchema {
            fn module_id(&self) -> &'static str {
                "minimal-test"
            }
            fn fields(&self) -> &'static [FieldMeta] {
                &FIELDS
            }
            fn record_info_targets(&self) -> HashSet<&'static str> {
                record_info_targets_from_fields(&FIELDS)
            }
            fn patient_detail_targets(&self) -> HashSet<&'static str> {
                patient_detail_targets_from_fields(&FIELDS)
            }
            fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
                field_by_id_from_fields(&FIELDS, id)
            }
            fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
                validate_payload_against_schema(self, payload)
            }
        }

        let mut columns = IndexMap::new();
        columns.insert(
            "Mã định danh".to_string(),
            ColumnSpec {
                target: "medicalIdentifierCode".to_string(),
                col_type: ColumnType::Str,
                required: true,
                out_format: "%d/%m/%Y %H:%M:%S".to_string(),
                default_time: None,
                options: Vec::new(),
                strict: None,
            },
        );
        columns.insert(
            "Mã hồ sơ".to_string(),
            ColumnSpec {
                target: "medicalRecordId".to_string(),
                col_type: ColumnType::Int,
                required: false,
                out_format: "%d/%m/%Y %H:%M:%S".to_string(),
                default_time: None,
                options: Vec::new(),
                strict: None,
            },
        );
        let mapping = MappingConfig {
            sheet: None,
            header_row: 2,
            identifier: IdentifierSpec {
                column: "Mã định danh".to_string(),
            },
            columns,
            computed: Default::default(),
            search: Default::default(),
            defaults: Default::default(),
        };

        let dir = tempdir().unwrap();
        let read_guide_texts = |path: &Path| -> Vec<String> {
            let mut wb = open_workbook_auto(path).unwrap();
            let guide = wb.worksheet_range("Hướng dẫn").unwrap();
            guide
                .rows()
                .flat_map(|r| r.iter().map(|c| c.to_string()))
                .collect()
        };

        // 1. Default (`brand_label: None`) renders neutral title
        let neutral_path = dir.path().join("neutral.xlsx");
        make_template_with_catalogs(
            &neutral_path,
            &mapping,
            &MinimalSchema,
            None,
            TemplateOptions::default(),
        )
        .unwrap();
        let neutral_text = read_guide_texts(&neutral_path);
        assert!(
            neutral_text
                .iter()
                .any(|s| s == "HƯỚNG DẪN SỬ DỤNG — MẪU NHẬP LIỆU")
        );

        // 2. Whitespace-only `brand_label` also renders neutral title
        let blank_path = dir.path().join("blank.xlsx");
        make_template_with_catalogs(
            &blank_path,
            &mapping,
            &MinimalSchema,
            None,
            TemplateOptions {
                brand_label: Some("   "),
                ..TemplateOptions::default()
            },
        )
        .unwrap();
        let blank_text = read_guide_texts(&blank_path);
        assert!(
            blank_text
                .iter()
                .any(|s| s == "HƯỚNG DẪN SỬ DỤNG — MẪU NHẬP LIỆU")
        );

        // 3. Explicit `brand_label: Some("DEMO")` appends ` DEMO`
        let demo_path = dir.path().join("demo.xlsx");
        make_template_with_catalogs(
            &demo_path,
            &mapping,
            &MinimalSchema,
            None,
            TemplateOptions {
                mode: TemplateMode::Create,
                examples: false,
                protect: false,
                brand_label: Some("DEMO"),
            },
        )
        .unwrap();
        let demo_text = read_guide_texts(&demo_path);
        assert!(
            demo_text
                .iter()
                .any(|s| s == "HƯỚNG DẪN SỬ DỤNG — MẪU NHẬP LIỆU DEMO")
        );
    }
}
