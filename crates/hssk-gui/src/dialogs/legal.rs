use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Window, div, px, relative, rems,
};
use hssk_platform::events::Language;

use crate::i18n::{TextKey, tr};

pub fn legal_body(lang: Language, tab: usize) -> &'static str {
    match (lang, tab) {
        (Language::Vi, 0) => {
            "ĐIỀU KHOẢN SỬ DỤNG\n\n\
             HSSK Tools là phần mềm nội bộ dành cho nhân viên cơ sở y tế được uỷ quyền, sử dụng tài khoản hợp lệ trên hệ thống Hồ sơ sức khoẻ quốc gia (hososuckhoe.com.vn).\n\n\
             1. Sử dụng hợp lệ\n\
             • Chỉ sử dụng công cụ này với thông tin đăng nhập thuộc cơ sở y tế của bạn và bạn được uỷ quyền hợp pháp để vận hành.\n\
             • Không xử lý hồ sơ thuộc cơ sở khác hoặc cho mục đích ngoài nhập liệu khám sức khoẻ thường quy.\n\
             • Mỗi lần đẩy dữ liệu thật sẽ tạo, cập nhật hoặc xoá hồ sơ vĩnh viễn trong hệ thống quốc gia. Hãy kiểm tra và chạy thử (Dry-run) trước khi tắt chế độ Chạy thử.\n\n\
             2. Trách nhiệm vận hành\n\
             • Bạn chịu trách nhiệm hoàn toàn về tính chính xác của dữ liệu Excel tải lên.\n\
             • Không chia sẻ tài khoản, mật khẩu, mã OTP hoặc để phiên đang đăng nhập không có người giám sát.\n\
             • Báo cáo ngay cho quản trị viên IT nếu phát hiện hành vi bất thường.\n\n\
             3. Miễn trừ bảo hành\n\
             • Phần mềm được cung cấp nguyên trạng cho vận hành nội bộ, không phải thiết bị y tế được chứng nhận. Thay đổi API từ phía hệ thống quốc gia có thể yêu cầu cập nhật phiên bản mới."
        }
        (Language::En, 0) => {
            "TERMS OF USE\n\n\
             HSSK Tools is internal operational software for authorised clinic staff operating under a valid account on the national health-record portal (hososuckhoe.com.vn).\n\n\
             1. Authorised Use\n\
             • Use this tool only with credentials belonging to your facility that you are lawfully authorised to operate.\n\
             • Do not process records belonging to other facilities or for purposes outside routine health-checkup entry.\n\
             • Each live push permanently creates, updates, or deletes records in the national system. Validate and Dry-run before disabling Dry-run mode.\n\n\
             2. Operator Responsibilities\n\
             • You are solely responsible for the accuracy of uploaded spreadsheet data.\n\
             • Never share credentials or OTP codes, and lock your workstation when stepping away.\n\
             • Report unexpected behaviour or suspected misuse to your IT administrator immediately.\n\n\
             3. No Warranty\n\
             • Provided as-is for internal use; not a certified medical device. Upstream API changes on hososuckhoe.com.vn may require updating this application."
        }
        (Language::Vi, 1) => {
            "CHÍNH SÁCH BẢO MẬT\n\n\
             HSSK Tools xử lý dữ liệu cá nhân (PII) của bệnh nhân chỉ nhằm mục đích tải hồ sơ khám sức khoẻ lên hệ thống quốc gia.\n\n\
             1. Dữ liệu được xử lý\n\
             • Dữ liệu bệnh nhân: họ tên, CCCD/CMND, số BHYT và chỉ số khám đọc từ file Excel của bạn.\n\
             • Thông tin xác thực: đăng nhập trực tiếp 2 bước (tài khoản + mã OTP) qua HTTPS; mật khẩu và OTP chỉ nằm tạm thời trong bộ nhớ được xoá sạch ngay sau khi xác thực và không bao giờ lưu xuống đĩa.\n\
             • Token phiên (Bearer JWT) được lưu trong Apple Keychain (macOS) hoặc Windows Credential Manager (hoặc tệp dự phòng quyền chủ sở hữu 0600).\n\
             • Hồ sơ người vận hành: tên hiển thị và Mã cơ sở y tế (CSYT) lưu cục bộ.\n\n\
             2. Cách sử dụng & Lưu trữ\n\
             • Mọi dữ liệu bệnh nhân truyền trực tiếp tới api.hososuckhoe.com.vn qua HTTPS. Không có máy chủ trung gian, phân tích hay telemetry bên thứ ba.\n\
             • Sổ cái cục bộ (hssk.db) và thư mục báo cáo chạy chứa dữ liệu nhạy cảm — quản lý theo quy định của cơ sở y tế và Nghị định 13/2023/NĐ-CP."
        }
        (Language::En, 1) => {
            "PRIVACY POLICY\n\n\
             HSSK Tools processes patient personally identifiable information (PII) solely to submit health-checkup records to the national portal.\n\n\
             1. Data Processed\n\
             • Patient PII: identifiers (CCCD/BHYT) and examination measurements read from your local Excel file.\n\
             • Authentication: direct 2-step HTTPS sign-in (credentials + SMS OTP). Passwords and OTP codes live only briefly in zeroized memory and are never written to disk or logs.\n\
             • Session Bearer JWT is persisted in Apple Keychain (macOS) or Windows Credential Manager (with owner-only 0600 file fallback).\n\
             • Operator profile: display name and Health Facility ID (CSYT) cached locally.\n\n\
             2. Usage & Storage\n\
             • Patient data is transmitted directly to api.hososuckhoe.com.vn over HTTPS. No intermediary servers, cloud storage, analytics, or telemetry exist.\n\
             • Local run reports and the deduplication ledger remain on your workstation and must be handled in compliance with Decree 13/2023/ND-CP and clinic retention policies."
        }
        (Language::Vi, _) => {
            "BẢO MẬT\n\n\
             1. Xác thực & Lưu trữ Token\n\
             • Xác thực 2 bước trực tiếp qua HTTPS tới api.hososuckhoe.com.vn; mọi chuyển hướng HTTP bất thường trong lúc đăng nhập đều bị chặn tự động.\n\
             • Token Bearer JWT được lưu trong Apple Keychain / Windows Credential Manager; thời hạn token được giải mã cục bộ và hiển thị theo từng giây.\n\
             • Nếu máy chủ trả về 401 Unauthorized khi chạy lô, ứng dụng dừng ngay lập tức và lưu báo cáo sạch sẽ.\n\n\
             2. An toàn tốc độ & Nhật ký\n\
             • Yêu cầu gửi tuần tự có độ trễ + jitter ngẫu nhiên, exponential backoff khi gặp 429/5xx và circuit breaker khi lỗi liên tiếp.\n\
             • Tệp nhật ký và gói hỗ trợ tự động che toàn bộ token, mật khẩu và mã OTP.\n\n\
             3. Cập nhật có xác minh\n\
             • Trình tải bản cập nhật chỉ chấp nhận URL HTTPS của GitHub Releases và bắt buộc kiểm tra khớp tuyệt đối kích thước tệp + mã băm SHA-256 trước khi cho phép cài đặt."
        }
        (Language::En, _) => {
            "SECURITY\n\n\
             1. Authentication & Token Storage\n\
             • Direct 2-step HTTPS sign-in against api.hososuckhoe.com.vn; unexpected HTTP redirects during authentication are automatically rejected.\n\
             • Session Bearer JWTs are stored in Apple Keychain / Windows Credential Manager; expiry is decoded locally with a 1-second TTL ticker.\n\
             • An HTTP 401 Unauthorized response during a batch aborts cleanly with full partial reports.\n\n\
             2. Rate Safety & Log Redaction\n\
             • Requests execute sequentially with configurable delay + jitter, exponential backoff on 429/5xx, and a circuit breaker on repeated failures.\n\
             • Local logs and exported support bundles automatically redact Bearer tokens, passwords, and OTP codes.\n\n\
             3. Verified Updates\n\
             • Assisted update downloads enforce GitHub HTTPS host allowlists and fail-closed SHA-256 + byte-size verification before handoff."
        }
    }
}

struct LegalDialogBody {
    lang: Language,
    active_tab: usize,
}

impl Render for LegalDialogBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let body = legal_body(lang, self.active_tab);

        v_flex()
            .gap_3()
            .child(
                TabBar::new("legal-dialog-tabs")
                    .underline()
                    .with_size(Size::Small)
                    .selected_index(self.active_tab)
                    .on_click(cx.listener(|this, idx: &usize, _window, cx| {
                        this.active_tab = *idx;
                        cx.notify();
                    }))
                    .child(Tab::new().label(tr(lang, TextKey::TabTerms)))
                    .child(Tab::new().label(tr(lang, TextKey::TabPrivacy)))
                    .child(Tab::new().label(tr(lang, TextKey::TabSecurity))),
            )
            .child(
                div()
                    .id("legal-dialog-scroll")
                    .h(rems(22.5))
                    .rounded(theme.radius_tokens().lg)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .p_4()
                            .text_xs()
                            .line_height(relative(1.65))
                            .text_color(theme.foreground)
                            .child(body),
                    ),
            )
    }
}

pub fn open_legal_dialog(lang: Language, initial_tab: usize, window: &mut Window, cx: &mut App) {
    let body_view = cx.new(|_| LegalDialogBody {
        lang,
        active_tab: initial_tab.min(2),
    });

    window.open_dialog(cx, move |dialog, _window, _cx| {
        dialog
            .title(tr(lang, TextKey::LegalInfoTitle))
            // Documented API exception: Dialog::width requires Pixels.
            .width(px(640.0))
            .centered()
            .keyboard(true)
            .child(body_view.clone())
            .footer(
                DialogFooter::new().child(
                    Button::new("legal-close")
                        .secondary()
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
    fn legal_tabs_reflect_keychain_and_contain_no_polar_or_chromium_wording() {
        for lang in [Language::Vi, Language::En] {
            for tab in 0..=2 {
                let text = legal_body(lang, tab).to_lowercase();
                assert!(!text.trim().is_empty());
                assert!(
                    !text.contains("polar"),
                    "unexpected polar text in tab {tab}"
                );
                assert!(
                    !text.contains("refund"),
                    "unexpected refund text in tab {tab}"
                );
                assert!(
                    !text.contains("chromium"),
                    "unexpected chromium text in tab {tab}"
                );
                assert!(
                    !text.contains("ledger.jsonl"),
                    "obsolete ledger.jsonl reference in tab {tab}"
                );
            }
            assert!(legal_body(lang, 1).contains("Keychain"));
            assert!(legal_body(lang, 2).contains("SHA-256"));
        }
    }
}
