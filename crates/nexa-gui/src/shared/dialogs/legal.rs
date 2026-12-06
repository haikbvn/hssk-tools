use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Window, div, relative, rems,
};
use nexa_platform::events::Language;

use crate::i18n::{TextKey, tr};
use crate::shared::theme::dialog_width;

pub fn legal_body(lang: Language, tab: usize) -> &'static str {
    match (lang, tab) {
        (Language::Vi, 0) => {
            "ĐIỀU KHOẢN SỬ DỤNG\n\n\
             Nexa là phần mềm máy tính để bàn dạng mô-đun kết hợp các tiện ích xử lý tệp ngoại tuyến và các công cụ tích hợp cổng dịch vụ dành cho người vận hành được uỷ quyền.\n\n\
             1. Sử dụng hợp lệ\n\
             • Chỉ sử dụng các công cụ tích hợp cổng với tài khoản hợp lệ mà tổ chức của bạn được uỷ quyền vận hành.\n\
             • Mọi công cụ ghi dữ liệu lên cổng ngoài đều mặc định ở chế độ CHẠY THỬ (Dry-run). Hãy kiểm tra và chạy thử trước khi tắt chế độ Chạy thử và xác nhận gửi thật.\n\
             • Các tiện ích ngoại tuyến chạy hoàn toàn cục bộ trên tệp bạn chọn và không tự ý tải dữ liệu lên mạng.\n\n\
             2. Trách nhiệm vận hành\n\
             • Bạn chịu trách nhiệm hoàn toàn về tính chính xác của dữ liệu đầu vào và phạm vi thao tác trước khi thực thi thật.\n\
             • Không chia sẻ mật khẩu, mã OTP hoặc để phiên đang đăng nhập không có người giám sát.\n\
             • Báo cáo ngay cho quản trị viên IT nếu phát hiện hành vi bất thường.\n\n\
             3. Miễn trừ bảo hành\n\
             • Phần mềm được cung cấp nguyên trạng cho vận hành nội bộ, không phải thiết bị y tế được chứng nhận. Thay đổi API từ phía cổng dịch vụ bên ngoài có thể yêu cầu cập nhật phiên bản mới."
        }
        (Language::En, 0) => {
            "TERMS OF USE\n\n\
             Nexa is modular desktop software combining local offline utilities and portal integration tools for authorised operators.\n\n\
             1. Authorised Use\n\
             • Use portal integration tools only with valid credentials belonging to your organisation that you are lawfully authorised to operate.\n\
             • Every portal mutation tool defaults to DRY-RUN mode. Validate and Dry-run before disabling Dry-run mode and confirming live execution.\n\
             • Offline utilities run strictly locally on the files you select and never upload data on their own.\n\n\
             2. Operator Responsibilities\n\
             • You are solely responsible for verifying input data accuracy and operational scope before committing live changes.\n\
             • Never share credentials or OTP codes, and lock your workstation when stepping away.\n\
             • Report unexpected behaviour or suspected misuse to your IT administrator immediately.\n\n\
             3. No Warranty\n\
             • Provided as-is for internal use; not a certified medical device. Upstream API changes on external portals may require updating Nexa."
        }
        (Language::Vi, 1) => {
            "CHÍNH SÁCH BẢO MẬT\n\n\
             Nexa xử lý tệp cục bộ và dữ liệu nghiệp vụ chỉ nhằm thực thi đúng công cụ bạn chủ động khởi chạy.\n\n\
             1. Dữ liệu được xử lý\n\
             • Tệp làm việc cục bộ: bảng tính, tài liệu và cấu hình ánh xạ bạn chọn trên máy tính.\n\
             • Thông tin xác thực theo từng nhà cung cấp: mật khẩu và mã OTP chỉ nằm tạm thời trong bộ nhớ được xoá sạch ngay sau khi xác thực và không bao giờ lưu xuống đĩa hay tệp nhật ký.\n\
             • Bí mật phiên làm việc được lưu riêng theo từng nhà cung cấp trong Apple Keychain (macOS) hoặc Windows Credential Manager (với tệp dự phòng quyền chủ sở hữu 0600).\n\n\
             2. Cách sử dụng & Lưu trữ\n\
             • Công cụ ngoại tuyến không gửi dữ liệu ra mạng; công cụ cổng chỉ truyền dữ liệu trực tiếp qua HTTPS tới địa chỉ dịch vụ đã khai báo. Không có máy chủ trung gian, phân tích hay telemetry bên thứ ba.\n\
             • Cơ sở dữ liệu cục bộ (nexa.db) và thư mục báo cáo chạy nằm hoàn toàn trên máy trạm của bạn, không bao giờ chứa token hay mật khẩu — hãy quản lý theo quy định bảo vệ dữ liệu của tổ chức và Nghị định 13/2023/NĐ-CP."
        }
        (Language::En, 1) => {
            "PRIVACY POLICY\n\n\
             Nexa processes local files and operational records solely to execute the tools you explicitly run.\n\n\
             1. Data Processed\n\
             • Local working files: spreadsheets, documents, and column mappings you select on your workstation.\n\
             • Per-provider authentication: passwords and OTP codes live only briefly in zeroized memory during sign-in and are never written to disk or logs.\n\
             • Provider session secrets are persisted per provider in Apple Keychain (macOS) or Windows Credential Manager (with an owner-only 0600 file fallback).\n\n\
             2. Usage & Storage\n\
             • Offline tools make no network calls; portal tools communicate directly over HTTPS with their declared endpoints. No intermediary servers, cloud storage, analytics, or telemetry exist.\n\
             • The local SQLite WAL database (nexa.db) and run reports remain on your workstation and never store tokens or passwords — manage them in compliance with Decree 13/2023/ND-CP and your organisation's retention policies."
        }
        (Language::Vi, _) => {
            "BẢO MẬT\n\n\
             1. Xác thực & Kho bí mật theo nhà cung cấp\n\
             • Xác thực trực tiếp qua HTTPS tới máy chủ đích của từng công cụ; mọi chuyển hướng HTTP bất thường trong lúc đăng nhập đều bị chặn tự động.\n\
             • Token và bí mật phiên được lưu cô lập theo từng nhà cung cấp trong Apple Keychain / Windows Credential Manager (hoặc tệp 0600) và không bao giờ ghi vào nexa.db.\n\
             • Phản hồi 401 Unauthorized trong lúc chạy lô sẽ dừng ngay lập tức và lưu báo cáo sạch sẽ.\n\n\
             2. An toàn tốc độ, khoá tiến trình & Nhật ký\n\
             • Mọi yêu cầu cổng chạy tuần tự với độ trễ + jitter ngẫu nhiên, exponential backoff khi gặp 429/5xx và circuit breaker khi lỗi liên tiếp; khoá theo từng công cụ ngăn chạy trùng trên cùng sổ cái.\n\
             • Tệp nhật ký và gói hỗ trợ tự động che toàn bộ token, mật khẩu và mã OTP, đồng thời loại trừ thư mục secrets/ và nexa.db*.\n\n\
             3. Cập nhật có xác minh\n\
             • Trình tải bản cập nhật chỉ chấp nhận URL HTTPS của GitHub Releases và bắt buộc kiểm tra khớp tuyệt đối kích thước tệp + mã băm SHA-256 trước khi cho phép cài đặt."
        }
        (Language::En, _) => {
            "SECURITY\n\n\
             1. Authentication & Per-Provider Secret Vault\n\
             • Direct HTTPS sign-in against each tool's declared portal endpoint; unexpected HTTP redirects during authentication are automatically rejected.\n\
             • Session tokens and secrets are stored isolated per provider in Apple Keychain / Windows Credential Manager (or owner-only 0600 fallback) and are never written into nexa.db.\n\
             • An HTTP 401 Unauthorized response during a batch aborts cleanly with full partial reports.\n\n\
             2. Rate Safety, Per-Tool Locking & Log Redaction\n\
             • Portal requests execute sequentially with configurable delay + jitter, exponential backoff on 429/5xx, and a circuit breaker on repeated failures; per-tool locks prevent concurrent runs from racing the deduplication ledger.\n\
             • Local logs and exported support bundles automatically redact Bearer tokens, passwords, and OTP codes, and exclude secrets/ and nexa.db*.\n\n\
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
                    .h(rems(20.0))
                    .max_h(rems(22.5))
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
    if window.has_active_dialog(cx) {
        return;
    }
    let body_view = cx.new(|_| LegalDialogBody {
        lang,
        active_tab: initial_tab.min(2),
    });

    window.open_dialog(cx, move |dialog, window, _cx| {
        dialog
            .title(tr(lang, TextKey::LegalInfoTitle))
            // Documented API exception: Dialog::width requires Pixels.
            .width(dialog_width(640.0, window))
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
    fn legal_tabs_reflect_nexa_keychain_and_contain_no_polar_or_chromium_wording() {
        for lang in [Language::Vi, Language::En] {
            for tab in 0..=2 {
                let raw = legal_body(lang, tab);
                let text = raw.to_lowercase();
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
                assert!(
                    !text.contains("hssk.db"),
                    "obsolete hssk.db reference in tab {tab}"
                );
                assert!(
                    !text.contains("hssk tools"),
                    "obsolete HSSK Tools reference in tab {tab}"
                );
            }
            assert!(legal_body(lang, 0).contains("Nexa"));
            assert!(legal_body(lang, 1).contains("Keychain"));
            assert!(legal_body(lang, 1).contains("nexa.db"));
            assert!(legal_body(lang, 2).contains("SHA-256"));
        }
    }
}
