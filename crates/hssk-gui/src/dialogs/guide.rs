use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{App, InteractiveElement as _, ParentElement as _, Styled as _, Window, div, px};
use hssk_core::ui_settings::Language;

use crate::i18n::{TextKey, tr};

pub struct GuideSection {
    pub heading: &'static str,
    pub body: &'static str,
}

const GUIDE_SECTIONS_VI: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Tổng quan & Sử dụng hợp lệ",
        body: "HSSK Tools đọc từng hàng bệnh nhân từ bảng tính Excel và tạo, cập nhật hoặc xoá hồ sơ khám sức khoẻ trực tiếp qua HTTPS tới cổng hososuckhoe.com.vn bằng tài khoản được uỷ quyền của chính bạn.\n\nMỗi thao tác ghi thật sẽ tạo/sửa/xoá vĩnh viễn trên hệ thống quốc gia. Vì vậy công cụ luôn mặc định ở chế độ Chạy thử (Dry-run) và giới hạn tốc độ gửi tuần tự.",
    },
    GuideSection {
        heading: "2 · Đăng nhập 2 bước & Chế độ ngoại tuyến",
        body: "• Nhập tên đăng nhập và mật khẩu cổng HSSK — ứng dụng gửi yêu cầu xác thực trực tiếp qua API và nhận mã OTP gửi về số điện thoại đăng ký.\n• Nhập đúng mã OTP (giữ nguyên số 0 ở đầu nếu có). Token phiên (Bearer JWT) được lưu an toàn trong Apple Keychain (macOS) hoặc Windows Credential Manager.\n• Thanh tiêu đề hiển thị tên cơ sở y tế (CSYT) và thời gian còn hiệu lực của token (cảnh báo khi còn dưới 5 phút). Bạn có thể Đổi tài khoản hoặc Đăng xuất bất kỳ lúc nào.\n• Chế độ ngoại tuyến cho phép tạo Mẫu Excel và chạy Kiểm tra (Validate) mà không cần đăng nhập.",
    },
    GuideSection {
        heading: "3 · Tạo Mẫu Excel & Điền dữ liệu",
        body: "• Bấm 'Mẫu Excel…' để xuất file .xlsx khớp chính xác với chế độ đang chọn (Tạo mới, Cập nhật hoặc Xoá). Xoá 2 dòng ví dụ nền vàng trước khi chạy thật.\n• Cột 'Mã định danh' là khoá tìm kiếm bệnh nhân (CCCD hoặc số thẻ BHYT, giống ô tìm kiếm trên web).\n• Ngày dùng định dạng dd/MM/yyyy (có thể kèm giờ); số thập phân chấp nhận dấu phẩy (36,8) hoặc dấu chấm (36.8); cột BMI để trống để tự tính.\n• Bạn có thể kéo thả trực tiếp file .xlsx/.xlsm vào cửa sổ làm việc.",
    },
    GuideSection {
        heading: "4 · Kiểm tra ngoại tuyến (Validate)",
        body: "Bấm 'Kiểm tra' (⌘L / Ctrl+L) để rà soát toàn bộ bảng tính mà không gọi mạng. Chỉ các dòng có lỗi (Không hợp lệ — màu đỏ) hoặc cảnh báo (Cảnh báo — màu vàng) mới hiện trong bảng Kết quả. Sửa file Excel và kiểm tra lại tới khi không còn lỗi.",
    },
    GuideSection {
        heading: "5 · Chạy thử (Dry-run) & Đẩy dữ liệu thật",
        body: "• Chạy thử được bật mặc định: công cụ tìm bệnh nhân và dựng payload hoàn chỉnh nhưng KHÔNG gửi yêu cầu ghi/xoá lên máy chủ.\n• Dùng ô Giới hạn (ví dụ: 1) để thử nghiệm 1–2 dòng trước khi chạy cả lô.\n• Khi đã chắc chắn, bỏ tích 'Chạy thử' — dải cảnh báo đỏ PRODUCTION sẽ hiện ra. Bấm nút đỏ và xác nhận hộp thoại (nút Hủy luôn được chọn mặc định để tránh nhấn nhầm Enter).\n• Bấm 'Dừng' (⌘. / Ctrl+.) để dừng an toàn sau dòng đang xử lý; các hàng đã gửi thành công vẫn được giữ.",
    },
    GuideSection {
        heading: "6 · Sổ cái chống trùng & Phục hồi PENDING_VERIFY",
        body: "• Trong chế độ Tạo mới, công cụ ghi sổ cái cục bộ (ledger.jsonl) theo từng cặp (mã định danh, ngày khám) với cơ chế ghi trước (write-ahead).\n• Nếu lần chạy trước bị ngắt giữa chừng ngay lúc đang gửi, dòng đó sẽ mang trạng thái 'Cần kiểm tra lại' (PENDING_VERIFY, nhãn màu vàng hổ phách) và tự động bỏ qua ở lần chạy sau để tránh tạo trùng.\n• Chỉ bật tuỳ chọn 'Gửi lại hàng chờ xác minh (--retry-pending)' SAU KHI bạn đã kiểm tra trực tiếp trên website hososuckhoe.com.vn và xác nhận hồ sơ đó chưa tồn tại.",
    },
    GuideSection {
        heading: "7 · Chế độ Tạo mới, Cập nhật & Xoá",
        body: "• Tạo mới: tạo hồ sơ khám sức khoẻ mới, dùng sổ cái chống trùng và yêu cầu Mã cơ sở y tế (CSYT).\n• Cập nhật: cần cột 'Mã hồ sơ' (medicalRecordId trong mapping.update.yaml); tải chi tiết hồ sơ hiện có rồi ghi đè các trường được điền trong Excel.\n• Xoá: chỉ cần 2 cột 'Mã định danh' và 'Mã hồ sơ'; kiểm tra hồ sơ tồn tại rồi xoá vĩnh viễn.",
    },
    GuideSection {
        heading: "8 · Cài đặt & Ánh xạ cột (Mapping)",
        body: "• Mở Cài đặt (⌘, / Ctrl+,) để chỉnh độ trễ, giới hạn, chạy thử mặc định, kiểm tra cập nhật, tự động dọn báo cáo cũ, ngôn ngữ Tiếng Việt/English (áp dụng ngay) và giá trị mặc định hồ sơ (Cài đặt hồ sơ).\n• Bấm 'Mở file mapping' để chỉnh tên cột tiếng Việt bên trái sao cho khớp file Excel của phòng khám; giữ nguyên trường target bên phải.",
    },
    GuideSection {
        heading: "9 · Xử lý sự cố & Quyền riêng tư",
        body: "• Token hết hạn / Máy chủ bận (429): đăng nhập lại hoặc đợi vài phút rồi chạy lại — các dòng đã gửi tự động bỏ qua.\n• Không thấy bệnh nhân / Trùng nhiều bệnh nhân: đối chiếu lại Mã định danh trên website; công cụ không bao giờ tự đoán.\n• Xuất gói hỗ trợ (Trợ giúp → Xuất gói hỗ trợ…) tạo file zip gồm nhật ký đã che toàn bộ token/mật khẩu/OTP và file mapping; không bao giờ chứa token hay hồ sơ đăng nhập.",
    },
];

const GUIDE_SECTIONS_EN: &[GuideSection] = &[
    GuideSection {
        heading: "1 · Overview & Authorised Use",
        body: "HSSK Tools reads patient rows from Excel spreadsheets and creates, updates, or deletes health-checkup records directly over HTTPS against hososuckhoe.com.vn using your own authorised account.\n\nEvery live write mutates permanent national records, so Dry-run mode is enabled by default and requests are strictly sequential and rate-limited.",
    },
    GuideSection {
        heading: "2 · 2-Step Sign-in & Offline Mode",
        body: "• Enter your HSSK portal username and password — the app authenticates directly against the API and triggers an SMS OTP.\n• Enter the OTP code (preserving leading zeros). Your Bearer JWT is saved securely in Apple Keychain (macOS) or Windows Credential Manager.\n• The header displays your active health facility (CSYT) and live token TTL countdown (warning under 5 minutes). Switch Account or Sign Out at any time.\n• Offline mode lets you generate Excel Templates and run offline Validation without signing in.",
    },
    GuideSection {
        heading: "3 · Excel Templates & Filling Data",
        body: "• Click 'Template…' to export an .xlsx workbook matching the active mode (Create, Update, or Delete). Delete the two yellow example rows before a live push.\n• 'Mã định danh' is the patient search key (CCCD / citizen ID or health insurance number — the same value typed into the portal search box).\n• Dates use dd/MM/yyyy (time optional); decimals accept comma (36,8) or dot (36.8); leave BMI blank to auto-calculate.\n• Drag & drop any .xlsx/.xlsm workbook anywhere onto the workspace.",
    },
    GuideSection {
        heading: "4 · Offline Validation",
        body: "Click 'Validate' (⌘L / Ctrl+L) to inspect your workbook with zero network calls. Only problematic rows appear in Results: INVALID (red) will fail if sent, WARNING (amber) will send with a noted caution. Fix errors and re-validate before pushing.",
    },
    GuideSection {
        heading: "5 · Dry-run & Live Push",
        body: "• Dry-run is ticked by default: patients are resolved and full payloads are assembled without sending writes.\n• Use Limit (e.g. 1) for a small canary test before pushing the full spreadsheet.\n• Unticking Dry-run reveals a red PRODUCTION warning banner and red Start button. Confirming opens a safety dialog with initial focus locked on Cancel so an accidental Enter never fires a live push.\n• Click 'Stop' (⌘. / Ctrl+.) to cancel cleanly after the in-flight row; already-sent rows are preserved.",
    },
    GuideSection {
        heading: "6 · Deduplication Ledger & PENDING_VERIFY Recovery",
        body: "• Create mode records every (identifier, exam-date) pair in a write-ahead local ledger (ledger.jsonl).\n• If a previous push was interrupted mid-flight, affected rows show 'Needs verification' (PENDING_VERIFY, amber pill) and are skipped on subsequent runs to prevent duplicates.\n• Only tick 'Retry pending verification (--retry-pending)' AFTER checking hososuckhoe.com.vn to confirm those records were not already created.",
    },
    GuideSection {
        heading: "7 · Create, Update & Delete Modes",
        body: "• Create: creates new records using the deduplication ledger and requires a resolved Health Facility ID (CSYT).\n• Update: requires a 'Mã hồ sơ' (medicalRecordId) column via mapping.update.yaml; fetches each existing record and overlays non-blank Excel cells.\n• Delete: requires only 'Mã định danh' and 'Mã hồ sơ'; verifies existence and permanently deletes the record.",
    },
    GuideSection {
        heading: "8 · Preferences & Column Mapping",
        body: "• Open Preferences (⌘, / Ctrl+,) to adjust default delay, row limit, dry-run, update checks, launch-time old-report purge, live Vietnamese/English language switching, and default medicalRecordInfo values.\n• Click 'Open mapping' to align Excel header names on the left with your clinic's sheet while keeping API target names intact.",
    },
    GuideSection {
        heading: "9 · Troubleshooting & Privacy",
        body: "• Token expired / Server busy (429): sign in again or wait a few minutes and click Start — already-sent rows are skipped automatically.\n• No patient found / Multiple matches: check the identifier in the portal search box; the tool never guesses.\n• Help → Export support bundle… builds a zip containing secret-redacted logs, mapping files, and version info — never your token or credentials.",
    },
];

pub fn guide_sections(lang: Language) -> &'static [GuideSection] {
    match lang {
        Language::Vi => GUIDE_SECTIONS_VI,
        Language::En => GUIDE_SECTIONS_EN,
    }
}

pub fn open_guide_dialog(lang: Language, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = cx.theme();
        let sections = guide_sections(lang);

        dialog
            .title(tr(lang, TextKey::GuideTitle))
            .width(px(680.0))
            .centered()
            .keyboard(true)
            .child(
                div()
                    .id("guide-dialog-scroll")
                    .h(px(460.0))
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .overflow_y_scrollbar()
                    .child(v_flex().gap(px(16.0)).children(sections.iter().map(|sec| {
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(theme.primary)
                                    .child(sec.heading),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .line_height(px(19.0))
                                    .text_color(theme.foreground)
                                    .child(sec.body),
                            )
                    }))),
            )
            .footer(
                DialogFooter::new().child(
                    Button::new("guide-close")
                        .primary()
                        .label(tr(lang, TextKey::BtnClose))
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }),
                ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_content_has_no_obsolete_playwright_or_polar_references() {
        for lang in [Language::Vi, Language::En] {
            let secs = guide_sections(lang);
            assert_eq!(secs.len(), 9);
            let combined: String = secs
                .iter()
                .map(|s| format!("{}\n{}", s.heading, s.body))
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            assert!(!combined.contains("playwright"));
            assert!(!combined.contains("chromium"));
            assert!(!combined.contains("polar"));
            assert!(combined.contains("otp"));
            assert!(combined.contains("pending_verify"));
        }
    }
}
