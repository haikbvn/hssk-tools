//! Centralized Excel design tokens, section styles, page setup helpers, and format builders.
//!
//! Shared across template generation, batch reports (`results.xlsx`, `failed_rows.xlsx`),
//! streaming exports, and autofill workbooks. Module-agnostic: contains no domain field names.

use rust_xlsxwriter::{
    Color, Format, FormatAlign, FormatBorder, FormatUnderline, Url, Worksheet, XlsxError,
};

use crate::schema::TemplateSection;

/// Primary workbook font family used across all generated Excel sheets.
pub const FONT_NAME: &str = "Arial";

// ── Brand & semantic palette ─────────────────────────────────────────────────
pub const HERO_BG: u32 = 0x1F4E79;
pub const LINK_BLUE: u32 = 0x1F4E79;
pub const SUBTITLE_BG: u32 = 0xF7F8FA;
pub const GUIDE_HEADING_RULE: u32 = 0x0F766E;
pub const GUIDE_TBL_HDR_BG: u32 = 0xDCE9F5;

pub const TEXT_DARK: u32 = 0x0F172A;
pub const TEXT_PRIMARY: u32 = 0x1F2933;
pub const TEXT_BODY: u32 = 0x334155;
pub const TEXT_SUBTITLE: u32 = 0x475569;
pub const TEXT_HINT: u32 = 0x5F6B76;
pub const TEXT_MUTED: u32 = 0x64748B;
pub const TEXT_REQ_CRIMSON: u32 = 0xB91C1C;

pub const FILL_WHITE: u32 = 0xFFFFFF;
pub const FILL_HINT: u32 = 0xF7F8FA;
pub const FILL_AUTO: u32 = 0xEDEFF2;

pub const BORDER_GRID: u32 = 0xC9CED4;
pub const BORDER_HAIRLINE: u32 = 0xE2E8F0;
pub const BORDER_LIGHT: u32 = 0xCBD5E1;
pub const BORDER_SECTION: u32 = 0x94A3B8;
pub const BORDER_ROSE: u32 = 0xFDA4AF;

pub const FILL_ERR_HEADER: u32 = 0xFEE2E2;
pub const FILL_ERR_SOFT: u32 = 0xFEF2F2;
pub const FILL_WARN_SOFT: u32 = 0xFEF3C7;
pub const COLOR_WARN: u32 = 0x92400E;
pub const FILL_OK_SOFT: u32 = 0xDCFCE7;
pub const COLOR_OK: u32 = 0x166534;
pub const FILL_SKIP_SOFT: u32 = 0xF1F5F9;

pub const TAB_DATA: u32 = 0x1F4E79;
pub const TAB_GUIDE: u32 = 0x5F6B76;
pub const TAB_ERROR: u32 = 0xB91C1C;

/// Excel paper size constant for A4 (`9`).
pub const PAPER_A4: u8 = 9;

// ── Standard Excel number formats ────────────────────────────────────────────
pub const FMT_TEXT: &str = "@";
pub const FMT_DATE: &str = "dd/mm/yyyy";
pub const FMT_DATETIME: &str = "dd/mm/yyyy hh:mm";
pub const FMT_INT: &str = "0";
pub const FMT_FLOAT: &str = "0.0";
pub const FMT_MONEY: &str = "#,##0";

/// Visual palette and label for a [`TemplateSection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionStyle {
    pub label: &'static str,
    pub banner_fill: u32,
    pub header_fill: u32,
    pub header_text: u32,
}

/// Return the canonical color palette and section banner label for `sec`.
pub fn section_style(sec: TemplateSection) -> SectionStyle {
    match sec {
        TemplateSection::AdminInfo => SectionStyle {
            label: "THÔNG TIN HÀNH CHÍNH",
            banner_fill: 0x1F4E79,
            header_fill: 0xDCE9F5,
            header_text: TEXT_PRIMARY,
        },
        TemplateSection::PhysicalExam => SectionStyle {
            label: "KHÁM THỂ LỰC",
            banner_fill: 0x2E7D6B,
            header_fill: 0xD8EFE8,
            header_text: TEXT_PRIMARY,
        },
        TemplateSection::ClinicalExam => SectionStyle {
            label: "KHÁM LÂM SÀNG",
            banner_fill: 0x7A4E9B,
            header_fill: 0xE9DFF2,
            header_text: TEXT_PRIMARY,
        },
        TemplateSection::Conclusion => SectionStyle {
            label: "KẾT LUẬN",
            banner_fill: 0xB5651D,
            header_fill: 0xF7E6D3,
            header_text: TEXT_PRIMARY,
        },
    }
}

/// Convert a 0-based Excel column index (`0` -> `"A"`, `26` -> `"AA"`) to column letters.
pub fn col_to_excel_letter(col_zero_based: u16) -> String {
    let mut n = u32::from(col_zero_based) + 1;
    let mut chars = Vec::new();
    while n > 0 {
        let rem = ((n - 1) % 26) as u8;
        chars.push((b'A' + rem) as char);
        n = (n - 1) / 26;
    }
    chars.reverse();
    chars.into_iter().collect()
}

/// Build an internal workbook hyperlink (`internal:'Sheet'!Cell`) with display text and tooltip.
pub fn internal_sheet_url(sheet_name: &str, cell_ref: &str, text: &str, tip: &str) -> Url {
    let escaped = sheet_name.replace('\'', "''");
    Url::new(format!("internal:'{escaped}'!{cell_ref}"))
        .set_text(text)
        .set_tip(tip)
}

/// Write a section banner label across `first_col..=last_col`, avoiding `merge_range` on 1-col spans.
pub fn write_banner_span(
    ws: &mut Worksheet,
    row: u32,
    first_col: u16,
    last_col: u16,
    label: &str,
    fmt: &Format,
) -> Result<(), XlsxError> {
    if first_col >= last_col {
        ws.write_string_with_format(row, first_col, label, fmt)?;
    } else {
        ws.merge_range(row, first_col, row, last_col, label, fmt)?;
    }
    Ok(())
}

/// Configure standard landscape A4 print/view settings and repeating header rows on a data sheet.
pub fn configure_data_sheet_page(
    ws: &mut Worksheet,
    tab_rgb: u32,
    repeat_start_row: u32,
    repeat_end_row: u32,
) -> Result<(), XlsxError> {
    ws.set_tab_color(Color::RGB(tab_rgb));
    ws.set_screen_gridlines(false);
    ws.set_zoom(100);
    ws.set_paper_size(PAPER_A4);
    ws.set_landscape();
    ws.set_repeat_rows(repeat_start_row, repeat_end_row)?;
    ws.set_print_fit_to_pages(1, 0);
    ws.set_footer("&CTrang &P / &N");
    Ok(())
}

/// Configure standard portrait A4 print/view settings on a guide or summary sheet.
pub fn configure_summary_sheet_page(ws: &mut Worksheet, tab_rgb: u32) {
    ws.set_tab_color(Color::RGB(tab_rgb));
    ws.set_screen_gridlines(false);
    ws.set_zoom(100);
    ws.set_paper_size(PAPER_A4);
    ws.set_portrait();
    ws.set_print_fit_to_pages(1, 0);
}

// ── Format builders ──────────────────────────────────────────────────────────

/// Top-row group banner format (bold 11pt white Arial on `fill_rgb` with white side dividers).
pub fn banner_format(fill_rgb: u32) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(11.0)
        .set_font_color(Color::RGB(FILL_WHITE))
        .set_background_color(Color::RGB(fill_rgb))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_border_left(FormatBorder::Medium)
        .set_border_left_color(Color::RGB(FILL_WHITE))
        .set_border_right(FormatBorder::Medium)
        .set_border_right_color(Color::RGB(FILL_WHITE))
}

/// Section-tinted column header format (bold 10pt Arial, thin `#C9CED4` grid, wrapped & centered).
pub fn group_header_format(fill_rgb: u32, text_rgb: u32) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(text_rgb))
        .set_background_color(Color::RGB(fill_rgb))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_GRID))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

/// Generic data-table header format with thin `#C9CED4` grid and a medium `bottom_accent_rgb` rule.
pub fn table_header_format(fill_rgb: u32, text_rgb: u32, bottom_accent_rgb: u32) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(text_rgb))
        .set_background_color(Color::RGB(fill_rgb))
        .set_border_left(FormatBorder::Thin)
        .set_border_left_color(Color::RGB(BORDER_GRID))
        .set_border_right(FormatBorder::Thin)
        .set_border_right_color(Color::RGB(BORDER_GRID))
        .set_border_top(FormatBorder::Thin)
        .set_border_top_color(Color::RGB(BORDER_GRID))
        .set_border_bottom(FormatBorder::Medium)
        .set_border_bottom_color(Color::RGB(bottom_accent_rgb))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

/// Inline hint row format (8pt italic `#F7F8FA` background, crimson bold for required columns).
pub fn hint_row_format(is_required: bool, bottom_accent: u32) -> Format {
    let fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_italic()
        .set_font_size(8.0)
        .set_background_color(Color::RGB(FILL_HINT))
        .set_border_left(FormatBorder::Thin)
        .set_border_left_color(Color::RGB(BORDER_GRID))
        .set_border_right(FormatBorder::Thin)
        .set_border_right_color(Color::RGB(BORDER_GRID))
        .set_border_top(FormatBorder::Thin)
        .set_border_top_color(Color::RGB(BORDER_GRID))
        .set_border_bottom(FormatBorder::Medium)
        .set_border_bottom_color(Color::RGB(bottom_accent))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap();

    if is_required {
        fmt.set_bold().set_font_color(Color::RGB(TEXT_REQ_CRIMSON))
    } else {
        fmt.set_font_color(Color::RGB(TEXT_HINT))
    }
}

/// Standard editable or auto-computed data cell format (white `#FFFFFF` or `#EDEFF2` for auto).
pub fn data_cell_format(
    num_fmt: Option<&str>,
    align: FormatAlign,
    wrap_text: bool,
    is_auto: bool,
    unlocked: bool,
) -> Format {
    let mut fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(if is_auto { TEXT_MUTED } else { TEXT_PRIMARY }))
        .set_background_color(Color::RGB(if is_auto { FILL_AUTO } else { FILL_WHITE }))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_GRID))
        .set_align(align)
        .set_align(FormatAlign::VerticalCenter);

    if wrap_text {
        fmt = fmt.set_text_wrap();
    }
    if let Some(nf) = num_fmt {
        fmt = fmt.set_num_format(nf);
    }
    if unlocked {
        fmt = fmt.set_unlocked();
    }
    fmt
}

/// Example data row format (10pt italic muted gray Arial on white or `#EDEFF2` for auto columns).
pub fn example_cell_format(
    num_fmt: Option<&str>,
    align: FormatAlign,
    wrap_text: bool,
    is_auto: bool,
    unlocked: bool,
) -> Format {
    let mut fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_italic()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_MUTED))
        .set_background_color(Color::RGB(if is_auto { FILL_AUTO } else { FILL_WHITE }))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_GRID))
        .set_align(align)
        .set_align(FormatAlign::VerticalCenter);

    if wrap_text {
        fmt = fmt.set_text_wrap();
    }
    if let Some(nf) = num_fmt {
        fmt = fmt.set_num_format(nf);
    }
    if unlocked {
        fmt = fmt.set_unlocked();
    }
    fmt
}

/// Hero title banner format for guide and report summary sheets (13pt bold white Arial).
pub fn hero_title_format(bg_rgb: u32) -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(13.0)
        .set_font_color(Color::RGB(FILL_WHITE))
        .set_background_color(Color::RGB(bg_rgb))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1)
}

/// Hero subtitle bar format (10pt Arial on `#F7F8FA` with thin `#CBD5E1` bottom divider).
pub fn hero_subtitle_format() -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_SUBTITLE))
        .set_background_color(Color::RGB(SUBTITLE_BG))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_LIGHT))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1)
}

/// Section heading format for guide and summary sheets (11pt bold Arial with teal bottom rule).
pub fn section_heading_format() -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(11.0)
        .set_font_color(Color::RGB(TEXT_DARK))
        .set_border_bottom(FormatBorder::Medium)
        .set_border_bottom_color(Color::RGB(GUIDE_HEADING_RULE))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
}

/// Guide/summary table header format on `#DCE9F5` with light top and slate bottom rules.
pub fn guide_table_header_format(align: FormatAlign) -> Format {
    let fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_DARK))
        .set_background_color(Color::RGB(GUIDE_TBL_HDR_BG))
        .set_border_top(FormatBorder::Thin)
        .set_border_top_color(Color::RGB(BORDER_LIGHT))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_SECTION))
        .set_align(align)
        .set_align(FormatAlign::VerticalCenter);

    if align == FormatAlign::Left {
        fmt.set_indent(1)
    } else {
        fmt
    }
}

/// Key/label column format for guide/summary key-value tables (bold 10pt `#0F172A` on white).
pub fn guide_key_format() -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_DARK))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1)
}

/// Body text format for guide/summary tables (10pt `#334155` on white, wrapped, hairline bottom).
pub fn guide_body_format() -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_BODY))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

/// Hyperlink cell format for internal navigation links (10pt `#1F4E79`, single underline).
pub fn link_format(align: FormatAlign, bold: bool) -> Format {
    let mut fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_underline(FormatUnderline::Single)
        .set_font_color(Color::RGB(LINK_BLUE))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(align)
        .set_align(FormatAlign::VerticalCenter);

    if bold {
        fmt = fmt.set_bold();
    }
    if align == FormatAlign::Left {
        fmt = fmt.set_indent(1);
    }
    fmt
}

/// Semantic status pill/badge format for report status cells (`OK`, `WARN`, `ERR`, `SKIP`).
pub fn semantic_pill_format(bg_rgb: u32, text_rgb: u32, bold: bool, align: FormatAlign) -> Format {
    let fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(text_rgb))
        .set_background_color(Color::RGB(bg_rgb))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_GRID))
        .set_align(align)
        .set_align(FormatAlign::VerticalCenter);

    if bold { fmt.set_bold() } else { fmt }
}

/// Diagnostic error cell format for failed-rows exports (`#FEF2F2` fill, crimson text, wrapped).
pub fn error_cell_format() -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_REQ_CRIMSON))
        .set_background_color(Color::RGB(FILL_ERR_SOFT))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_GRID))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

/// Format for cells populated by offline record-ID autofill (`#DCFCE7` fill, `#166534` bold text).
pub fn autofill_filled_format() -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_bold()
        .set_font_size(10.0)
        .set_font_color(Color::RGB(COLOR_OK))
        .set_background_color(Color::RGB(FILL_OK_SOFT))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_GRID))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_num_format(FMT_INT)
}

/// Format for unmatched record-ID cells flagged during autofill (`#FEF3C7` fill, `#92400E` text).
pub fn autofill_missing_format() -> Format {
    Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(COLOR_WARN))
        .set_background_color(Color::RGB(FILL_WARN_SOFT))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_GRID))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn col_to_excel_letter_covers_single_and_double_letters() {
        assert_eq!(col_to_excel_letter(0), "A");
        assert_eq!(col_to_excel_letter(25), "Z");
        assert_eq!(col_to_excel_letter(26), "AA");
        assert_eq!(col_to_excel_letter(51), "AZ");
    }

    #[test]
    fn section_style_matches_exact_palette() {
        let admin = section_style(TemplateSection::AdminInfo);
        assert_eq!(admin.banner_fill, 0x1F4E79);
        assert_eq!(admin.header_fill, 0xDCE9F5);

        let phys = section_style(TemplateSection::PhysicalExam);
        assert_eq!(phys.banner_fill, 0x2E7D6B);
        assert_eq!(phys.header_fill, 0xD8EFE8);

        let clin = section_style(TemplateSection::ClinicalExam);
        assert_eq!(clin.banner_fill, 0x7A4E9B);
        assert_eq!(clin.header_fill, 0xE9DFF2);

        let conc = section_style(TemplateSection::Conclusion);
        assert_eq!(conc.banner_fill, 0xB5651D);
        assert_eq!(conc.header_fill, 0xF7E6D3);
    }

    #[test]
    fn internal_sheet_url_writes_cleanly_to_worksheet() {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        let url = internal_sheet_url("Dữ liệu", "E2", "Mở", "Tip");
        let quoted = internal_sheet_url("O'Brien", "A1", "Go", "Tip");
        ws.write_url(0, 0, &url).unwrap();
        ws.write_url(1, 0, &quoted).unwrap();
        assert!(wb.save_to_buffer().is_ok());
    }
}
