//! Generate a fill-in Excel template (`.xlsx`) whose headers match a [`MappingConfig`].
//!
//! Mirrors `src/hssk/excel/template.py`: `"Dữ liệu"` + `"Hướng dẫn"` sheets, color-coded
//! headers with hover notes, frozen row 1, autofilter, collapsible `*Desc` column group,
//! 1000-row styled & unlocked data block, example rows, data validations, and sheet protection.

use std::fs;
use std::path::{Path, PathBuf};

use rust_xlsxwriter::{
    Color, DataValidation, DataValidationErrorStyle, DataValidationRule, ExcelDateTime, Format,
    FormatAlign, FormatBorder, Formula, Note, ProtectionOptions, Workbook, Worksheet, XlsxError,
};

use crate::errors::HsskError;
use crate::excel::coerce::{RANGES, range_for_target};
use crate::mapping::{ColumnSpec, ColumnType, MappingConfig};

// ── Shared fill + text-color constants (reused by guide-sheet legend) ────────
const FILL_ID: u32 = 0xFFE699; // light amber — identifier
const FILL_REQ: u32 = 0xFFC7CE; // light red   — required
const FILL_OPT: u32 = 0xDDEBF7; // light blue  — optional
const FILL_EXAMPLE: u32 = 0xFFF2CC; // pale yellow — example rows

const COLOR_ID: u32 = 0x7F6000; // dark amber text
const COLOR_REQ: u32 = 0x9C0006; // dark red text
const COLOR_OPT: u32 = 0x1F4E78; // dark navy text
const COLOR_EXAMPLE: u32 = 0x595959; // dark gray italic text

const COLOR_BORDER_THIN: u32 = 0xBFBFBF;
const COLOR_BORDER_MED: u32 = 0x808080;
const COLOR_GUIDE_TAB: u32 = 0xFFC000;

/// Rows 2..(1 + DATA_ROWS) (0-based 1..=DATA_ROWS) are the editable data block.
pub const DATA_ROWS: u32 = 1000;

const FMT_TEXT: &str = "@";
const FMT_DATETIME: &str = "dd/mm/yyyy hh:mm";
const FMT_INT: &str = "0";

const NORMAL: &str = "Bình thường";

const CODE_INT_TARGETS: &[&str] = &[
    "typeOfExamination",
    "reasonCode",
    "treatmentResultId",
    "dischargeStatusId",
];

const EYE_TARGETS: &[&str] = &[
    "leftEyeGlasses",
    "leftEyeNoGlasses",
    "rightEyeGlasses",
    "rightEyeNoGlasses",
];

const CIRC_TARGETS: &[&str] = &["waistCircumference", "chestCircumference"];

#[derive(Debug, Clone)]
enum ExampleVal {
    None,
    Str(&'static str),
    Int(i64),
    Float(f64),
    DateTime(u16, u8, u8, u8, u8, u8),
}

impl ExampleVal {
    fn formatted_for_note(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Str(s) => Some((*s).to_string()),
            Self::Int(i) => Some(i.to_string()),
            Self::Float(f) => Some(format!("{f}")),
            Self::DateTime(y, m, d, hh, mm, _ss) => {
                Some(format!("{d:02}/{m:02}/{y:04} {hh:02}:{mm:02}"))
            }
        }
    }
}

fn type_hint(t: ColumnType) -> &'static str {
    match t {
        ColumnType::Str => "Chữ",
        ColumnType::Int => "Số nguyên",
        ColumnType::Float => "Số thập phân",
        ColumnType::StrNum => "Số",
        ColumnType::Datetime => "Ngày dd/mm/yyyy",
        ColumnType::List => "Danh sách (mỗi mục một dòng, hoặc phân tách bằng ;)",
    }
}

fn field_hint(target: &str) -> Option<&'static str> {
    match target {
        "medicalIdentifierCode" => Some(
            "Mã tra cứu bệnh nhân: CCCD / số thẻ BHYT / mã định danh (giống ô tìm kiếm trên web).",
        ),
        "medicalRecordId" => Some(
            "Mã hồ sơ trên hệ thống — lấy từ cột 'Mã hồ sơ' trong danh sách hồ sơ trên web. Dùng cho chế độ Cập nhật / Xoá.",
        ),
        "examinationDate" => Some("Ngày khám. Bỏ trống giờ sẽ dùng giờ mặc định trong cấu hình."),
        "finishExaminationDate" => Some("Ngày/giờ kết thúc khám. Phải sau 'Ngày khám'."),
        "typeOfExamination" => Some("Mã loại khám. Mặc định: 100 (khám ngoại trú)."),
        "reasonCode" => Some("Mã lý do khám. Mặc định: 93."),
        "reasonsMedicalexamination" => Some("Lý do khám, ví dụ 'Khám sức khoẻ'."),
        "symptoms" => Some("Triệu chứng, ví dụ 'Không'."),
        "bodySkinDesc" | "bodyOtherDesc" | "heartDesc" | "respiratoryDesc" | "digestDesc"
        | "urologyDesc" | "nerveDesc" | "osteoarthritisDesc" | "endocrineDesc" | "bloodDesc"
        | "surgeryDesc" | "earNoseThroatDesc" | "toothDesc" | "dermatologyDesc"
        | "nutritionDesc" | "motionDesc" | "physicalDesc" | "organsOtherDesc" => {
            Some("Để trống = 'Bình thường'.")
        }
        "maternityDesc" => Some("Để trống = 'Bình thường'. Điền N/A nếu không áp dụng."),
        "eyeDesc" => Some("Mô tả khám mắt (phân biệt với thị lực số). Để trống = 'Bình thường'."),
        "diagnosesDischarge" => Some("Chẩn đoán ra viện, ví dụ '0000 - Bình thường'."),
        "diagnosesDischargeList" => Some(
            "Danh sách chẩn đoán. Để trống sẽ tự sao chép từ cột 'Chẩn đoán'. Nhiều mục: mỗi mục một dòng hoặc phân tách bằng ;",
        ),
        "noteDisease" => Some("Ghi chú bệnh lý, ví dụ 'Không'."),
        "treatmentDirection" => Some("Hướng điều trị. Để trống = 'Bình thường'."),
        "treatmentResultId" => Some("Mã kết quả điều trị (số nguyên). Mặc định: 3."),
        "dischargeStatusId" => Some("Mã tình trạng ra viện (số nguyên). Mặc định: 1."),
        "doctorName" => Some("Tên bác sĩ. Để trống dùng giá trị mặc định trong cấu hình."),
        "pulse" => Some("Mạch (lần/phút), ví dụ 80."),
        "temperature" => Some("Nhiệt độ °C, ví dụ 36.8."),
        "bloodPressureMax" => Some("Huyết áp tối đa (tâm thu), ví dụ 110."),
        "bloodPressureMin" => Some("Huyết áp tối thiểu (tâm trương), ví dụ 70."),
        "breath" => Some("Nhịp thở (lần/phút), ví dụ 20."),
        "weight" => Some("Cân nặng (kg)."),
        "height" => Some("Chiều cao (cm)."),
        "bmi" => Some("ĐỂ TRỐNG để tự tính từ cân nặng & chiều cao."),
        "waistCircumference" => Some("Vòng bụng (cm)."),
        "chestCircumference" => Some("Vòng ngực (cm)."),
        "leftEyeGlasses" => Some("Thị lực mắt trái (có kính)."),
        "leftEyeNoGlasses" => Some("Thị lực mắt trái (không kính)."),
        "rightEyeGlasses" => Some("Thị lực mắt phải (có kính)."),
        "rightEyeNoGlasses" => Some("Thị lực mắt phải (không kính)."),
        _ => None,
    }
}

fn example_pair(target: &str) -> [ExampleVal; 2] {
    match target {
        "medicalIdentifierCode" => [
            ExampleVal::Str("027148003240"),
            ExampleVal::Str("2720551044"),
        ],
        "medicalRecordId" => [ExampleVal::Int(388261169), ExampleVal::Int(388261170)],
        "examinationDate" => [
            ExampleVal::DateTime(2026, 6, 17, 7, 0, 0),
            ExampleVal::DateTime(2026, 6, 17, 7, 30, 0),
        ],
        "finishExaminationDate" => [
            ExampleVal::DateTime(2026, 6, 17, 8, 30, 0),
            ExampleVal::DateTime(2026, 6, 17, 9, 0, 0),
        ],
        "typeOfExamination" => [ExampleVal::Int(100), ExampleVal::Int(100)],
        "reasonCode" => [ExampleVal::Int(93), ExampleVal::Int(93)],
        "reasonsMedicalexamination" => [
            ExampleVal::Str("Khám sức khoẻ"),
            ExampleVal::Str("Khám sức khoẻ"),
        ],
        "symptoms" | "noteDisease" => [ExampleVal::Str("Không"), ExampleVal::Str("Không")],
        "bodySkinDesc" | "bodyOtherDesc" | "heartDesc" | "respiratoryDesc" | "digestDesc"
        | "urologyDesc" | "nerveDesc" | "osteoarthritisDesc" | "endocrineDesc" | "bloodDesc"
        | "surgeryDesc" | "maternityDesc" | "earNoseThroatDesc" | "toothDesc" | "eyeDesc"
        | "dermatologyDesc" | "nutritionDesc" | "motionDesc" | "physicalDesc"
        | "organsOtherDesc" | "treatmentDirection" => {
            [ExampleVal::Str(NORMAL), ExampleVal::Str(NORMAL)]
        }
        "diagnosesDischarge" | "diagnosesDischargeList" => [
            ExampleVal::Str("0000 - Bình thường"),
            ExampleVal::Str("0000 - Bình thường"),
        ],
        "treatmentResultId" => [ExampleVal::Int(3), ExampleVal::Int(3)],
        "dischargeStatusId" => [ExampleVal::Int(1), ExampleVal::Int(1)],
        "doctorName" => [
            ExampleVal::Str("Nguyễn Thị Hoa"),
            ExampleVal::Str("Nguyễn Thị Hoa"),
        ],
        "pulse" => [ExampleVal::Int(80), ExampleVal::Int(78)],
        "temperature" => [ExampleVal::Float(36.8), ExampleVal::Float(37.0)],
        "bloodPressureMax" => [ExampleVal::Int(110), ExampleVal::Int(120)],
        "bloodPressureMin" => [ExampleVal::Int(70), ExampleVal::Int(80)],
        "breath" => [ExampleVal::Int(20), ExampleVal::Int(19)],
        "weight" => [ExampleVal::Int(18), ExampleVal::Int(55)],
        "height" => [ExampleVal::Int(140), ExampleVal::Int(160)],
        "bmi" => [ExampleVal::None, ExampleVal::None],
        "waistCircumference" => [ExampleVal::Int(60), ExampleVal::Int(72)],
        "chestCircumference" => [ExampleVal::Int(60), ExampleVal::Int(80)],
        "leftEyeGlasses" | "rightEyeGlasses" => [ExampleVal::Int(10), ExampleVal::Int(10)],
        "leftEyeNoGlasses" => [ExampleVal::Int(10), ExampleVal::Int(8)],
        "rightEyeNoGlasses" => [ExampleVal::Int(10), ExampleVal::Int(9)],
        _ => [ExampleVal::None, ExampleVal::None],
    }
}

fn number_format(spec: &ColumnSpec, is_identifier: bool) -> Option<&'static str> {
    if is_identifier || matches!(spec.col_type, ColumnType::Str | ColumnType::List) {
        Some(FMT_TEXT)
    } else if spec.col_type == ColumnType::Datetime {
        Some(FMT_DATETIME)
    } else if spec.col_type == ColumnType::Int {
        Some(FMT_INT)
    } else {
        None
    }
}

fn col_to_excel_letter(col_zero_based: u16) -> String {
    let mut n = (col_zero_based as u32) + 1;
    let mut chars = Vec::new();
    while n > 0 {
        let rem = ((n - 1) % 26) as u8;
        chars.push((b'A' + rem) as char);
        n = (n - 1) / 26;
    }
    chars.reverse();
    chars.into_iter().collect()
}

fn format_bound(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn vitals_ranges_line() -> String {
    let label = |k: &str| match k {
        "pulse" => Some("Mạch (lần/phút)"),
        "temperature" => Some("Nhiệt độ (°C)"),
        "bloodPressureMax" => Some("HA tối đa (mmHg)"),
        "bloodPressureMin" => Some("HA tối thiểu (mmHg)"),
        "breath" => Some("Nhịp thở (lần/phút)"),
        "weight" => Some("Cân nặng (kg)"),
        "height" => Some("Chiều cao (cm)"),
        _ => None,
    };
    RANGES
        .iter()
        .filter_map(|(k, (lo, hi))| {
            label(k).map(|lbl| format!("{lbl} {}–{}", format_bound(*lo), format_bound(*hi)))
        })
        .collect::<Vec<_>>()
        .join("  ")
}

fn guide_lines() -> Vec<String> {
    let ranges_line = vitals_ranges_line();
    vec![
        "HƯỚNG DẪN".to_string(),
        String::new(),
        "• Mỗi dòng = 1 bệnh nhân (1 lần khám sức khoẻ).".to_string(),
        "• KHÔNG đổi tên các cột ở dòng tiêu đề — ứng dụng dựa vào đó để đọc dữ liệu. \
         Dòng tiêu đề được khoá (bảo vệ); chọn Review → Unprotect Sheet nếu cần sửa cấu trúc."
            .to_string(),
        "• Màu cột tiêu đề: CAM = mã định danh (bắt buộc, dùng tìm bệnh nhân); \
         ĐỎ = bắt buộc (để trống sẽ bị lỗi); XANH = tuỳ chọn (để trống dùng giá trị mặc định)."
            .to_string(),
        "• Cột 'Mã định danh': nhập CCCD hoặc số thẻ BHYT để tìm bệnh nhân (giống ô tìm \
         kiếm trên web). Không cần là mã định danh y tế."
            .to_string(),
        "• Ngày: định dạng dd/mm/yyyy, có thể kèm giờ. Để trống giờ sẽ dùng giờ mặc định."
            .to_string(),
        "• Số thập phân: có thể dùng dấu phẩy hoặc dấu chấm (36,8 hoặc 36.8 đều hợp lệ)."
            .to_string(),
        "• Cột 'BMI': để TRỐNG, ứng dụng tự tính từ cân nặng và chiều cao.".to_string(),
        "• Mẫu hỗ trợ tối đa 1000 dòng dữ liệu có kiểm tra (validation). \
         Để nhập thêm: chọn Review → Unprotect Sheet."
            .to_string(),
        "⚠️ XOÁ các dòng ví dụ (nền vàng nhạt) trước khi chạy thật — nếu không, chúng sẽ bị \
         đẩy lên hệ thống như bệnh nhân thật."
            .to_string(),
        "• Di chuột vào ô tiêu đề để xem chú thích và ví dụ từng cột.".to_string(),
        String::new(),
        format!(
            "• Khoảng tham chiếu sinh hiệu (cảnh báo nếu ngoài khoảng, không chặn): {ranges_line}."
        ),
        String::new(),
        "Quy trình: Mở app → Đăng nhập → Chọn Excel → Validate → Dry-run (xem trước) → bỏ \
         Dry-run, Limit=1 để thử 1 bệnh nhân → kiểm tra trên web → chạy toàn bộ."
            .to_string(),
    ]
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

fn header_format(fill_rgb: u32, font_rgb: u32) -> Format {
    Format::new()
        .set_bold()
        .set_font_size(12)
        .set_font_color(Color::RGB(font_rgb))
        .set_background_color(Color::RGB(fill_rgb))
        .set_border_left(FormatBorder::Thin)
        .set_border_left_color(Color::RGB(COLOR_BORDER_THIN))
        .set_border_right(FormatBorder::Thin)
        .set_border_right_color(Color::RGB(COLOR_BORDER_THIN))
        .set_border_top(FormatBorder::Thin)
        .set_border_top_color(Color::RGB(COLOR_BORDER_THIN))
        .set_border_bottom(FormatBorder::Medium)
        .set_border_bottom_color(Color::RGB(COLOR_BORDER_MED))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

fn data_cell_format(num_fmt: Option<&str>, protect: bool, is_example: bool) -> Format {
    let mut fmt = Format::new()
        .set_font_size(12)
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(COLOR_BORDER_THIN));
    if let Some(nf) = num_fmt {
        fmt = fmt.set_num_format(nf);
    }
    if protect {
        fmt = fmt.set_unlocked();
    }
    if is_example {
        fmt = fmt
            .set_italic()
            .set_font_color(Color::RGB(COLOR_EXAMPLE))
            .set_background_color(Color::RGB(FILL_EXAMPLE));
    }
    fmt
}

fn add_validations(
    ws: &mut Worksheet,
    mapping: &MappingConfig,
    headers: &[&String],
    exam_date_col: Option<&str>,
) -> Result<(), XlsxError> {
    let first_data_row: u32 = 1; // Excel row 2
    let last_data_row: u32 = DATA_ROWS; // Excel row 1001

    for (c_idx, header) in headers.iter().enumerate() {
        let spec = &mapping.columns[*header];
        let target = spec.target.as_str();
        let col = c_idx as u16;
        let letter = col_to_excel_letter(col);

        let dv: Option<DataValidation> = if CODE_INT_TARGETS.contains(&target) {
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
        } else if let Some((lo, hi)) = range_for_target(target)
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
        } else if let Some((lo, hi)) = range_for_target(target)
            && matches!(spec.col_type, ColumnType::Float | ColumnType::StrNum)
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
                    .allow_whole_number(DataValidationRule::Between(20, 250))
                    .ignore_blank(true)
                    .show_error_message(true)
                    .set_error_style(DataValidationErrorStyle::Warning)
                    .set_error_title(truncate_title(header))?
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
                format!("=OR(${letter}2=\"\",${exam_col}2=\"\",${letter}2>=${exam_col}2)");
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
        };

        if let Some(rule) = dv {
            ws.add_data_validation(first_data_row, col, last_data_row, col, &rule)?;
        }
    }

    Ok(())
}

fn apply_protection(ws: &mut Worksheet) {
    // rust_xlsxwriter ProtectionOptions uses "allow" polarity:
    // true = allowed in protected sheet, false = blocked.
    let options = ProtectionOptions {
        select_locked_cells: true,
        select_unlocked_cells: true,
        format_cells: true,
        format_columns: true,
        format_rows: true,
        insert_rows: true,
        delete_rows: true,
        insert_columns: false, // block: would break the column contract
        delete_columns: false, // block: would break the column contract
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
    fmt: &Format,
) -> Result<(), XlsxError> {
    match val {
        ExampleVal::None => {
            ws.write_blank(row, col, fmt)?;
        }
        ExampleVal::Str(s) => {
            ws.write_string_with_format(row, col, *s, fmt)?;
        }
        ExampleVal::Int(i) => {
            ws.write_number_with_format(row, col, *i as f64, fmt)?;
        }
        ExampleVal::Float(f) => {
            ws.write_number_with_format(row, col, *f, fmt)?;
        }
        ExampleVal::DateTime(y, m, d, hh, mm, ss) => {
            let dt = ExcelDateTime::from_ymd(*y, *m, *d)?.and_hms(u16::from(*hh), *mm, *ss)?;
            ws.write_datetime_with_format(row, col, &dt, fmt)?;
        }
    }
    Ok(())
}

fn build_workbook(
    mapping: &MappingConfig,
    examples: bool,
    protect: bool,
) -> Result<Workbook, XlsxError> {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu")?;

    let headers: Vec<&String> = mapping.columns.keys().collect();
    let id_col = mapping.identifier.column.as_str();

    let fmt_hdr_id = header_format(FILL_ID, COLOR_ID);
    let fmt_hdr_req = header_format(FILL_REQ, COLOR_REQ);
    let fmt_hdr_opt = header_format(FILL_OPT, COLOR_OPT);

    let mut exam_date_col: Option<String> = None;

    // ── Header row (row 0) ────────────────────────────────────────────────────
    for (c_idx, header) in headers.iter().enumerate() {
        let col = c_idx as u16;
        let spec = &mapping.columns[*header];

        let hdr_fmt = if header.as_str() == id_col {
            &fmt_hdr_id
        } else if spec.required {
            &fmt_hdr_req
        } else {
            &fmt_hdr_opt
        };
        ws.write_string_with_format(0, col, header.as_str(), hdr_fmt)?;

        let mut note_text = format!(
            "Trường API: {}\nKiểu: {}",
            spec.target,
            type_hint(spec.col_type)
        );
        if spec.required || header.as_str() == id_col {
            note_text.push_str("\n(Bắt buộc)");
        }
        if let Some(hint) = field_hint(&spec.target) {
            note_text.push('\n');
            note_text.push_str(hint);
        }
        let ex_pair = example_pair(&spec.target);
        if let Some(ex_str) = ex_pair[0].formatted_for_note() {
            note_text.push_str(&format!("\nVí dụ: {ex_str}"));
        }
        if header.as_str() == id_col {
            note_text
                .push_str("\n\nXem sheet 'Hướng dẫn' (tab màu cam phía dưới) để biết cách điền.");
        }
        let note = Note::new(note_text).set_author("hssk-tools");
        ws.insert_note(0, col, &note)?;

        if spec.target == "examinationDate" {
            exam_date_col = Some(col_to_excel_letter(col));
        }

        let max_ex_len = ex_pair
            .iter()
            .filter_map(ExampleVal::formatted_for_note)
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(0);
        let width = (header.chars().count() + 4)
            .max(max_ex_len + 2)
            .clamp(12, 40) as f64;
        ws.set_column_width(col, width)?;
    }

    ws.set_freeze_panes(1, 0)?;
    if !headers.is_empty() {
        ws.autofilter(0, 0, 0, (headers.len() - 1) as u16)?;
    }

    // ── Collapsible organ-description group ───────────────────────────────────
    let desc_indices: Vec<usize> = headers
        .iter()
        .enumerate()
        .filter_map(|(i, h)| mapping.columns[*h].target.ends_with("Desc").then_some(i))
        .collect();
    if let (Some(&first), Some(&last)) = (desc_indices.first(), desc_indices.last())
        && last - first + 1 == desc_indices.len()
    {
        ws.group_columns(first as u16, last as u16)?;
    }

    // ── Data block (0-based rows 1..=DATA_ROWS) + example rows (rows 1..=2) ──
    let col_data_fmts: Vec<Format> = headers
        .iter()
        .map(|h| {
            let spec = &mapping.columns[*h];
            data_cell_format(number_format(spec, h.as_str() == id_col), protect, false)
        })
        .collect();

    let col_example_fmts: Vec<Format> = headers
        .iter()
        .map(|h| {
            let spec = &mapping.columns[*h];
            data_cell_format(number_format(spec, h.as_str() == id_col), protect, true)
        })
        .collect();

    let example_start_row: u32 = if examples { 3 } else { 1 };

    if examples {
        let example_note = "DÒNG VÍ DỤ — XOÁ dòng này trước khi chạy thật. Nếu giữ lại, dữ liệu ví dụ \
                            sẽ bị đẩy lên hệ thống như dữ liệu thật.";
        for i in 0..2usize {
            let row = (i + 1) as u32; // Excel rows 2 and 3
            for (c_idx, header) in headers.iter().enumerate() {
                let col = c_idx as u16;
                let spec = &mapping.columns[*header];
                let ex_pair = example_pair(&spec.target);
                write_example_cell(ws, row, col, &ex_pair[i], &col_example_fmts[c_idx])?;
            }
            let note = Note::new(example_note).set_author("hssk-tools");
            ws.insert_note(row, 0, &note)?;
        }
    }

    for row in example_start_row..=DATA_ROWS {
        for (c_idx, fmt) in col_data_fmts.iter().enumerate() {
            ws.write_blank(row, c_idx as u16, fmt)?;
        }
    }

    // ── Data validations ──────────────────────────────────────────────────────
    add_validations(ws, mapping, &headers, exam_date_col.as_deref())?;

    // ── Sheet protection ──────────────────────────────────────────────────────
    if protect {
        apply_protection(ws);
    }

    // ── Guide sheet ───────────────────────────────────────────────────────────
    let guide = wb.add_worksheet();
    guide.set_name("Hướng dẫn")?;
    guide.set_tab_color(Color::RGB(COLOR_GUIDE_TAB));
    guide.set_column_width(0, 110.0)?;
    guide.set_column_width(1, 30.0)?;

    let fmt_title = Format::new()
        .set_bold()
        .set_font_size(14)
        .set_text_wrap()
        .set_align(FormatAlign::Top);
    let fmt_warn = Format::new()
        .set_bold()
        .set_font_size(12)
        .set_font_color(Color::RGB(COLOR_REQ))
        .set_text_wrap()
        .set_align(FormatAlign::Top);
    let fmt_body = Format::new()
        .set_font_size(12)
        .set_text_wrap()
        .set_align(FormatAlign::Top);

    let lines = guide_lines();
    for (r_idx, line) in lines.iter().enumerate() {
        let row = r_idx as u32;
        let fmt = if r_idx == 0 {
            &fmt_title
        } else if line.starts_with("⚠️") {
            &fmt_warn
        } else {
            &fmt_body
        };
        guide.write_string_with_format(row, 0, line, fmt)?;
    }

    let legend_start = (lines.len() + 1) as u32;
    let fmt_legend_title = Format::new().set_bold().set_font_size(12);
    guide.write_string_with_format(legend_start, 0, "Chú giải màu tiêu đề:", &fmt_legend_title)?;

    let legend_items = [
        (
            FILL_ID,
            COLOR_ID,
            "CAM — Mã định danh (bắt buộc, dùng tìm bệnh nhân)",
        ),
        (FILL_REQ, COLOR_REQ, "ĐỎ — Bắt buộc (để trống sẽ bị lỗi)"),
        (
            FILL_OPT,
            COLOR_OPT,
            "XANH — Tuỳ chọn (để trống dùng giá trị mặc định)",
        ),
    ];
    for (offset, (fill, text_color, label)) in legend_items.iter().enumerate() {
        let row = legend_start + 1 + (offset as u32);
        let swatch_fmt = Format::new()
            .set_background_color(Color::RGB(*fill))
            .set_align(FormatAlign::Center);
        let label_fmt = Format::new()
            .set_bold()
            .set_font_size(12)
            .set_font_color(Color::RGB(*text_color));
        guide.write_string_with_format(row, 0, "   ", &swatch_fmt)?;
        guide.write_string_with_format(row, 1, *label, &label_fmt)?;
    }

    Ok(wb)
}

/// Write an `.xlsx` template with one column per mapped Excel header, plus a `"Hướng dẫn"` guide sheet.
pub fn make_template(
    mapping: &MappingConfig,
    out_path: &Path,
    examples: bool,
    protect: bool,
) -> Result<PathBuf, HsskError> {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut wb = build_workbook(mapping, examples, protect)
        .map_err(|e| HsskError::Config(format!("Failed to build Excel template: {e}")))?;
    wb.save(out_path).map_err(|e| {
        HsskError::Config(format!(
            "Failed to write Excel template {}: {e}",
            out_path.display()
        ))
    })?;

    Ok(out_path.to_path_buf())
}
