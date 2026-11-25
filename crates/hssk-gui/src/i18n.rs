#![allow(dead_code)] // Phase 2-4 results/batch renderers live here alongside active Phase 1 strings.

use hssk_core::errors::AuthError;
use hssk_core::events::{
    EventParams, LogEvent, MessageCode, Msg, RowStatus, param_is_truthy, param_joined_repr,
    param_text, render_en_parts, render_status_en,
};
use hssk_core::ui_settings::Language;

/// Translates static UI strings across Vietnamese (`Language::Vi`) and English (`Language::En`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKey {
    AppTitle,
    AppSubtitle,
    LangSwitchLabel,

    // Terms & Consent screen
    TermsTitle,
    TermsSubtitle,
    TermsTabResponsibility,
    TermsTabPrivacy,
    TermsTabSecurity,
    TermsBodyResponsibility,
    TermsBodyPrivacy,
    TermsBodySecurity,
    TermsAccept,
    TermsDecline,

    // 2-Step Sign-in screen
    LoginTitle,
    LoginSubtitle,
    StepCredentials,
    StepOtp,
    UsernameLabel,
    UsernamePlaceholder,
    PasswordLabel,
    PasswordPlaceholder,
    SignInCta,
    SigningInCta,
    OtpTitle,
    OtpSentHintPrefix,
    OtpLabel,
    OtpPlaceholder,
    OtpHint,
    VerifyOtpCta,
    VerifyingOtpCta,
    BackCta,
    ResendOtpCta,
    ContinueOfflineCta,
    CancelSwitchCta,
    AuthErrTitle,

    // Workspace header & Phase 1 shell
    StepperPickFile,
    StepperValidate,
    StepperRun,
    SessionOnline,
    SessionOffline,
    SessionExpiring,
    SessionExpired,
    ProfileUnavailableBadge,
    RetryProfileCta,
    SwitchAccountCta,
    SignOutCta,
    SignInHeaderCta,
    DryRunSafetyPill,
    WorkspaceHeroTitle,
    WorkspaceHeroBody,
    WorkspaceSafetyNoteTitle,
    WorkspaceSafetyNoteBody,
    OfflineToolsCardTitle,
    OfflineToolsCardBody,
    PhaseStatusTitle,
    PhaseStatusBody,
}

pub fn tr(lang: Language, key: TextKey) -> &'static str {
    match (lang, key) {
        (Language::Vi, TextKey::AppTitle) => "HSSK Tools",
        (Language::En, TextKey::AppTitle) => "HSSK Tools",

        (Language::Vi, TextKey::AppSubtitle) => "Công cụ nhập liệu Hồ sơ sức khỏe an toàn",
        (Language::En, TextKey::AppSubtitle) => "Clinical Health Record Batch Safety Tool",

        (Language::Vi, TextKey::LangSwitchLabel) => "EN",
        (Language::En, TextKey::LangSwitchLabel) => "VI",

        // Terms
        (Language::Vi, TextKey::TermsTitle) => "Điều khoản sử dụng & Cam kết an toàn",
        (Language::En, TextKey::TermsTitle) => "Terms of Use & Operational Safety",

        (Language::Vi, TextKey::TermsSubtitle) => {
            "Vui lòng đọc kỹ trước khi sử dụng công cụ với dữ liệu cơ sở y tế."
        }
        (Language::En, TextKey::TermsSubtitle) => {
            "Please review these safety and privacy terms before working with clinical data."
        }

        (Language::Vi, TextKey::TermsTabResponsibility) => "Trách nhiệm",
        (Language::En, TextKey::TermsTabResponsibility) => "Responsibility",

        (Language::Vi, TextKey::TermsTabPrivacy) => "Quyền riêng tư",
        (Language::En, TextKey::TermsTabPrivacy) => "Privacy",

        (Language::Vi, TextKey::TermsTabSecurity) => "Bảo mật",
        (Language::En, TextKey::TermsTabSecurity) => "Security",

        (Language::Vi, TextKey::TermsBodyResponsibility) => {
            "1. Công cụ hỗ trợ tạo, cập nhật hoặc xóa hàng loạt hồ sơ sức khỏe từ bảng tính Excel.\n\n\
             2. Mặc định mọi lượt chạy đều ở chế độ CHẠY THỬ (Dry-run) — không gửi dữ liệu thật cho tới khi bạn chủ động tắt Chạy thử và xác nhận.\n\n\
             3. Người vận hành chịu trách nhiệm kiểm tra kết quả sau chạy thử, đảm bảo đúng mã định danh, đúng cơ sở y tế (CSYT) và đúng phạm vi dữ liệu trước khi ghi thật."
        }
        (Language::En, TextKey::TermsBodyResponsibility) => {
            "1. This application automates bulk creation, updates, and deletion of health-checkup records from Excel spreadsheets.\n\n\
             2. All runs default to DRY-RUN mode — no live portal mutations occur unless you explicitly switch off Dry-run and confirm.\n\n\
             3. Operators are solely responsible for verifying dry-run reports, patient identifiers, and active health facility (CSYT) before committing live changes."
        }

        (Language::Vi, TextKey::TermsBodyPrivacy) => {
            "1. Ứng dụng giao tiếp trực tiếp qua HTTPS tới cổng api.hososuckhoe.com.vn của bạn.\n\n\
             2. Không gửi dữ liệu bệnh nhân hay thông tin đăng nhập tới bất kỳ máy chủ trung gian hoặc dịch vụ bên thứ ba nào.\n\n\
             3. Mật khẩu và mã OTP chỉ tồn tại tạm thời trong bộ nhớ khi đăng nhập và không bao giờ được lưu xuống đĩa hay tệp nhật ký."
        }
        (Language::En, TextKey::TermsBodyPrivacy) => {
            "1. All clinical and authentication traffic goes directly over HTTPS to api.hososuckhoe.com.vn.\n\n\
             2. Patient spreadsheets, credentials, and tokens are never transmitted to any intermediary server or third-party telemetry.\n\n\
             3. Passwords and OTP codes are held only briefly in zeroized memory during sign-in and are never written to disk or logs."
        }

        (Language::Vi, TextKey::TermsBodySecurity) => {
            "1. Token phiên làm việc (Bearer JWT) được lưu an toàn trong Apple Keychain (macOS) hoặc Windows Credential Manager.\n\n\
             2. Chuyển hướng HTTP bất ngờ trong quá trình xác thực bị từ chối tự động; tệp nhật ký cục bộ tự động che toàn bộ token, mật khẩu và OTP.\n\n\
             3. Bạn có thể chuyển đổi tài khoản hoặc đăng xuất bất kỳ lúc nào để xóa sạch token và thông tin CSYT đã lưu."
        }
        (Language::En, TextKey::TermsBodySecurity) => {
            "1. Session Bearer JWTs are stored in Apple Keychain (macOS) or Windows Credential Manager.\n\n\
             2. Unexpected HTTP redirects during authentication are automatically rejected, and local log files redact all tokens, passwords, and OTPs.\n\n\
             3. You can switch accounts or sign out at any time to wipe the stored token and cached facility profile."
        }

        (Language::Vi, TextKey::TermsAccept) => "Tôi đồng ý & Tiếp tục",
        (Language::En, TextKey::TermsAccept) => "Accept & Continue",

        (Language::Vi, TextKey::TermsDecline) => "Không đồng ý (Thoát)",
        (Language::En, TextKey::TermsDecline) => "Decline & Exit",

        // Login
        (Language::Vi, TextKey::LoginTitle) => "Đăng nhập cổng HSSK",
        (Language::En, TextKey::LoginTitle) => "Sign in to HSSK Portal",

        (Language::Vi, TextKey::LoginSubtitle) => {
            "Xác thực trực tiếp hai bước với hệ thống Hồ sơ sức khỏe."
        }
        (Language::En, TextKey::LoginSubtitle) => {
            "Direct two-step portal authentication via API and SMS verification."
        }

        (Language::Vi, TextKey::StepCredentials) => "1. Tài khoản",
        (Language::En, TextKey::StepCredentials) => "1. Credentials",

        (Language::Vi, TextKey::StepOtp) => "2. Mã OTP",
        (Language::En, TextKey::StepOtp) => "2. Verification",

        (Language::Vi, TextKey::UsernameLabel) => "Tên đăng nhập",
        (Language::En, TextKey::UsernameLabel) => "Username",

        (Language::Vi, TextKey::UsernamePlaceholder) => "Ví dụ: admin_20045_hssk",
        (Language::En, TextKey::UsernamePlaceholder) => "e.g. admin_20045_hssk",

        (Language::Vi, TextKey::PasswordLabel) => "Mật khẩu",
        (Language::En, TextKey::PasswordLabel) => "Password",

        (Language::Vi, TextKey::PasswordPlaceholder) => "Nhập mật khẩu cổng HSSK",
        (Language::En, TextKey::PasswordPlaceholder) => "Enter portal password",

        (Language::Vi, TextKey::SignInCta) => "Tiếp tục nhận mã OTP",
        (Language::En, TextKey::SignInCta) => "Continue & Send OTP",

        (Language::Vi, TextKey::SigningInCta) => "Đang xác thực tài khoản...",
        (Language::En, TextKey::SigningInCta) => "Verifying credentials...",

        (Language::Vi, TextKey::OtpTitle) => "Nhập mã xác thực OTP",
        (Language::En, TextKey::OtpTitle) => "Enter Verification Code",

        (Language::Vi, TextKey::OtpSentHintPrefix) => "Mã OTP đã được gửi tới số:",
        (Language::En, TextKey::OtpSentHintPrefix) => "Verification code sent to:",

        (Language::Vi, TextKey::OtpLabel) => "Mã OTP (giữ nguyên số 0 ở đầu nếu có)",
        (Language::En, TextKey::OtpLabel) => "OTP code (leading zeros preserved)",

        (Language::Vi, TextKey::OtpPlaceholder) => "Nhập mã 6 chữ số",
        (Language::En, TextKey::OtpPlaceholder) => "6-digit verification code",

        (Language::Vi, TextKey::OtpHint) => "Nhấn Enter để xác nhận hoặc Esc để quay lại.",
        (Language::En, TextKey::OtpHint) => "Press Enter to verify or Esc to go back.",

        (Language::Vi, TextKey::VerifyOtpCta) => "Xác nhận & Đăng nhập",
        (Language::En, TextKey::VerifyOtpCta) => "Verify & Sign In",

        (Language::Vi, TextKey::VerifyingOtpCta) => "Đang kiểm tra OTP...",
        (Language::En, TextKey::VerifyingOtpCta) => "Verifying OTP...",

        (Language::Vi, TextKey::BackCta) => "Quay lại",
        (Language::En, TextKey::BackCta) => "Back",

        (Language::Vi, TextKey::ResendOtpCta) => "Gửi lại OTP",
        (Language::En, TextKey::ResendOtpCta) => "Resend OTP",

        (Language::Vi, TextKey::ContinueOfflineCta) => {
            "Tiếp tục ngoại tuyến (Kiểm tra / Tạo file mẫu)"
        }
        (Language::En, TextKey::ContinueOfflineCta) => "Continue offline (Validate / Template)",

        (Language::Vi, TextKey::CancelSwitchCta) => "Hủy, quay lại phiên hiện tại",
        (Language::En, TextKey::CancelSwitchCta) => "Cancel & return to session",

        (Language::Vi, TextKey::AuthErrTitle) => "Không thể hoàn tất đăng nhập",
        (Language::En, TextKey::AuthErrTitle) => "Sign-in did not complete",

        // Workspace shell
        (Language::Vi, TextKey::StepperPickFile) => "Chọn file",
        (Language::En, TextKey::StepperPickFile) => "Pick File",

        (Language::Vi, TextKey::StepperValidate) => "Kiểm tra",
        (Language::En, TextKey::StepperValidate) => "Validate",

        (Language::Vi, TextKey::StepperRun) => "Chạy",
        (Language::En, TextKey::StepperRun) => "Execute",

        (Language::Vi, TextKey::SessionOnline) => "Phiên đang hoạt động",
        (Language::En, TextKey::SessionOnline) => "Authenticated",

        (Language::Vi, TextKey::SessionOffline) => "Chế độ ngoại tuyến",
        (Language::En, TextKey::SessionOffline) => "Offline Mode",

        (Language::Vi, TextKey::SessionExpiring) => "Sắp hết hạn",
        (Language::En, TextKey::SessionExpiring) => "Expiring Soon",

        (Language::Vi, TextKey::SessionExpired) => "Phiên đã hết hạn",
        (Language::En, TextKey::SessionExpired) => "Session Expired",

        (Language::Vi, TextKey::ProfileUnavailableBadge) => "Chưa tải được hồ sơ CSYT",
        (Language::En, TextKey::ProfileUnavailableBadge) => "Facility profile unavailable",

        (Language::Vi, TextKey::RetryProfileCta) => "Thử tải hồ sơ",
        (Language::En, TextKey::RetryProfileCta) => "Retry Profile",

        (Language::Vi, TextKey::SwitchAccountCta) => "Đổi tài khoản",
        (Language::En, TextKey::SwitchAccountCta) => "Switch Account",

        (Language::Vi, TextKey::SignOutCta) => "Đăng xuất",
        (Language::En, TextKey::SignOutCta) => "Sign Out",

        (Language::Vi, TextKey::SignInHeaderCta) => "Đăng nhập",
        (Language::En, TextKey::SignInHeaderCta) => "Sign In",

        (Language::Vi, TextKey::DryRunSafetyPill) => "Mặc định: Chạy thử an toàn",
        (Language::En, TextKey::DryRunSafetyPill) => "Default: Safe Dry-Run",

        (Language::Vi, TextKey::WorkspaceHeroTitle) => "Không gian làm việc lâm sàng GPUI",
        (Language::En, TextKey::WorkspaceHeroTitle) => "Clinical GPUI Workspace",

        (Language::Vi, TextKey::WorkspaceHeroBody) => {
            "Hệ thống xác thực trực tiếp 2 bước (Sign-in → OTP) và lưu trữ token an toàn trong Keychain/Credential Manager đã sẵn sàng. Quản lý phiên, đếm ngược thời hạn token và chuyển đổi tài khoản đang hoạt động."
        }
        (Language::En, TextKey::WorkspaceHeroBody) => {
            "Direct 2-step authentication (Sign-in → OTP) and native Keychain/Credential Manager persistence are active. Live session TTL tracking, profile hydration, and account switching are ready."
        }

        (Language::Vi, TextKey::WorkspaceSafetyNoteTitle) => "Nguyên tắc an toàn vận hành",
        (Language::En, TextKey::WorkspaceSafetyNoteTitle) => "Safety Guardrails",

        (Language::Vi, TextKey::WorkspaceSafetyNoteBody) => {
            "Chế độ Chạy thử (Dry-run) luôn được bật mặc định. Không gửi yêu cầu ghi/xóa thật lên cổng API trừ khi người dùng chủ động chuyển sang Chạy thật và xác nhận."
        }
        (Language::En, TextKey::WorkspaceSafetyNoteBody) => {
            "Dry-run mode stays enabled by default. Live portal writes and deletes remain blocked until you explicitly switch to Live mode and confirm."
        }

        (Language::Vi, TextKey::OfflineToolsCardTitle) => {
            "Công cụ ngoại tuyến (Không cần đăng nhập)"
        }
        (Language::En, TextKey::OfflineToolsCardTitle) => "Offline Tools (No Sign-in Required)",

        (Language::Vi, TextKey::OfflineToolsCardBody) => {
            "Kiểm tra bảng tính Excel và sinh file mẫu sẽ được kết nối từ hssk-core ở Giai đoạn 2–4."
        }
        (Language::En, TextKey::OfflineToolsCardBody) => {
            "Excel validation and template generation workflows will wire into hssk-core in Phases 2–4."
        }

        (Language::Vi, TextKey::PhaseStatusTitle) => "Trạng thái nền tảng Giai đoạn 1",
        (Language::En, TextKey::PhaseStatusTitle) => "Phase 1 Foundation Status",

        (Language::Vi, TextKey::PhaseStatusBody) => {
            "Giai đoạn 1 hoàn tất phần lõi cấu hình, bảo mật Keychain, xóa hoàn toàn Polar licensing, CLI login/logout và giao diện GPUI Điều khoản / Đăng nhập 2 bước / Khung làm việc."
        }
        (Language::En, TextKey::PhaseStatusBody) => {
            "Phase 1 completes core settings, OS keyring compatibility, full Polar licensing removal, CLI login/logout, and the redesigned GPUI Terms / 2-step Login / Workspace shell."
        }
    }
}

/// Format an `AuthError` concisely and actionably for the GUI alert banner.
pub fn format_auth_error(lang: Language, err: &AuthError, retry_countdown: Option<u64>) -> String {
    match (lang, err) {
        (Language::Vi, AuthError::InvalidCredentials { .. }) => {
            "Tên đăng nhập hoặc mật khẩu chưa chính xác. Vui lòng kiểm tra lại.".to_string()
        }
        (Language::En, AuthError::InvalidCredentials { .. }) => {
            "Invalid username or password. Please check and try again.".to_string()
        }
        (Language::Vi, AuthError::OtpRejected { .. }) => {
            "Mã OTP không đúng. Vui lòng kiểm tra tin nhắn và nhập lại (giữ nguyên số 0 ở đầu)."
                .to_string()
        }
        (Language::En, AuthError::OtpRejected { .. }) => {
            "Incorrect OTP code. Please check your SMS and re-enter (keep leading zeros)."
                .to_string()
        }
        (Language::Vi, AuthError::OtpExpired { .. }) => {
            "Mã OTP đã hết hạn. Vui lòng bấm \"Gửi lại OTP\" để nhận mã mới.".to_string()
        }
        (Language::En, AuthError::OtpExpired { .. }) => {
            "This OTP code has expired. Click \"Resend OTP\" to request a new code.".to_string()
        }
        (Language::Vi, AuthError::RateLimited { retry_after_secs, .. }) => {
            let secs = retry_countdown.or(*retry_after_secs);
            match secs {
                Some(s) if s > 0 => format!(
                    "Bạn đã thử quá nhiều lần. Vui lòng đợi {s} giây rồi thử lại."
                ),
                _ => "Máy chủ giới hạn tần suất (429). Vui lòng đợi một lát rồi thử lại."
                    .to_string(),
            }
        }
        (Language::En, AuthError::RateLimited { retry_after_secs, .. }) => {
            let secs = retry_countdown.or(*retry_after_secs);
            match secs {
                Some(s) if s > 0 => format!(
                    "Too many sign-in attempts. Please wait {s}s before retrying."
                ),
                _ => "Rate limited by server (429). Please wait a moment and try again."
                    .to_string(),
            }
        }
        (Language::Vi, AuthError::Timeout) => {
            "Hết thời gian chờ kết nối; chưa rõ máy chủ đã gửi/xác nhận xong hay chưa. Vui lòng kiểm tra SMS hoặc thử lại."
                .to_string()
        }
        (Language::En, AuthError::Timeout) => {
            "Request timed out; sign-in outcome is unknown. Check your SMS or try again."
                .to_string()
        }
        (Language::Vi, AuthError::UnexpectedRedirect { status }) => format!(
            "Phát hiện chuyển hướng HTTP bất thường ({status}). Đã chặn để bảo vệ thông tin đăng nhập."
        ),
        (Language::En, AuthError::UnexpectedRedirect { status }) => format!(
            "Blocked unexpected HTTP redirect ({status}) during authentication."
        ),
        (Language::Vi, AuthError::UnsupportedTokenType { got }) => format!(
            "Định dạng token máy chủ trả về không hỗ trợ ({got}). Vui lòng thử đăng nhập lại."
        ),
        (Language::En, AuthError::UnsupportedTokenType { got }) => format!(
            "Unsupported token type returned by server ({got})."
        ),
        (Language::Vi, AuthError::PersistenceFailed { .. }) => {
            "Đăng nhập thành công nhưng không thể lưu token vào Keychain/tệp bảo mật trên máy."
                .to_string()
        }
        (Language::En, AuthError::PersistenceFailed { .. }) => {
            "Authentication succeeded, but saving the token to Keychain or local storage failed."
                .to_string()
        }
        (Language::Vi, AuthError::ChallengeFailed { message }) => {
            format!("Máy chủ từ chối yêu cầu đăng nhập: {message}")
        }
        (Language::En, AuthError::ChallengeFailed { message }) => {
            format!("Sign-in challenge failed: {message}")
        }
        (Language::Vi, AuthError::MalformedResponse { detail }) => {
            format!("Phản hồi máy chủ không đúng định dạng: {detail}")
        }
        (Language::En, AuthError::MalformedResponse { detail }) => {
            format!("Malformed server response: {detail}")
        }
        (Language::Vi, AuthError::InsecureEndpoint { url }) => {
            format!("Từ chối kết nối không an toàn tới {url} (yêu cầu HTTPS).")
        }
        (Language::En, AuthError::InsecureEndpoint { url }) => {
            format!("Refusing non-HTTPS endpoint: {url}.")
        }
        (Language::Vi, AuthError::Network { detail }) => {
            format!("Lỗi kết nối mạng: {detail}")
        }
        (Language::En, AuthError::Network { detail }) => {
            format!("Network error: {detail}")
        }
        (Language::Vi, AuthError::Cancelled) => "Đã hủy đăng nhập.".to_string(),
        (Language::En, AuthError::Cancelled) => "Sign-in cancelled.".to_string(),
    }
}

/// Format remaining TTL seconds compactly (`2h 15m` / `14p 30s`).
pub fn format_ttl(lang: Language, rem_secs: Option<i64>) -> String {
    let Some(secs) = rem_secs else {
        return match lang {
            Language::Vi => "Không rõ hạn".to_string(),
            Language::En => "Unknown TTL".to_string(),
        };
    };
    if secs <= 0 {
        return tr(lang, TextKey::SessionExpired).to_string();
    }
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    let s = secs % 60;
    match lang {
        Language::Vi => {
            if hours > 0 {
                format!("Còn {hours}g {mins}p")
            } else {
                format!("Còn {mins}p {s:02}s")
            }
        }
        Language::En => {
            if hours > 0 {
                format!("{hours}h {mins}m left")
            } else {
                format!("{mins}m {s:02}s left")
            }
        }
    }
}

/// Bilingual renderer for `hssk_core::events::Msg`, matching `src/hssk_gui/render.py`.
pub fn render_msg(msg: &Msg, lang: Language) -> String {
    render_parts(Some(msg.code), &msg.params, msg.detail.as_deref(), lang)
}

/// Bilingual renderer for `hssk_core::events::LogEvent`, matching `src/hssk_gui/render.py`.
pub fn render_log(ev: &LogEvent, lang: Language) -> String {
    render_parts(ev.code, &ev.params, ev.detail.as_deref(), lang)
}

/// Join multiple row outcome messages with `"; "`, matching `src/hssk_gui/render.py:render_all`.
pub fn render_all(msgs: &[Msg], lang: Language) -> String {
    msgs.iter()
        .map(|m| render_msg(m, lang))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Render a validation row's combined errors + warnings (`"⚠ "` prefix on warnings).
pub fn render_validation_row(errors: &[Msg], warnings: &[Msg], lang: Language) -> String {
    errors
        .iter()
        .map(|e| render_msg(e, lang))
        .chain(
            warnings
                .iter()
                .map(|w| format!("⚠ {}", render_msg(w, lang))),
        )
        .collect::<Vec<_>>()
        .join("; ")
}

fn render_parts(
    code: Option<MessageCode>,
    params: &EventParams,
    detail: Option<&str>,
    lang: Language,
) -> String {
    let d = detail.unwrap_or("");
    let Some(c) = code else {
        return render_en_parts(None, params, detail);
    };

    if matches!(c, MessageCode::RowSearchFailed | MessageCode::Passthrough) {
        return render_en_parts(Some(c), params, detail);
    }

    match c {
        MessageCode::RowCreated
        | MessageCode::RowUpdated
        | MessageCode::RowDeleted
        | MessageCode::RowDryRun => {
            let verb = match (c, lang) {
                (MessageCode::RowCreated, Language::Vi) => "Đã tạo",
                (MessageCode::RowCreated, Language::En) => "Created",
                (MessageCode::RowUpdated, Language::Vi) => "Đã cập nhật",
                (MessageCode::RowUpdated, Language::En) => "Updated",
                (MessageCode::RowDeleted, Language::Vi) => "Đã xoá",
                (MessageCode::RowDeleted, Language::En) => "Deleted",
                (MessageCode::RowDryRun, Language::Vi) => "Đã dựng dữ liệu (chưa gửi)",
                (MessageCode::RowDryRun, Language::En) => "Payload built (not sent)",
                _ => unreachable!(),
            };
            let mut out = verb.to_string();
            let who = param_text(params, "who");
            if !who.is_empty() {
                out = format!("{out} — {who}");
            }
            if param_is_truthy(params, "no_record_id") {
                let suffix = match lang {
                    Language::Vi => "không nhận được mã hồ sơ",
                    Language::En => "no record id returned",
                };
                out = format!("{out} ({suffix})");
            }
            out
        }
        MessageCode::RowAlreadyProcessed => match lang {
            Language::Vi => "Đã xử lý trước đó".to_string(),
            Language::En => "Already processed".to_string(),
        },
        MessageCode::RowPendingVerify => match lang {
            Language::Vi => "Lần gửi trước bị gián đoạn — kiểm tra trên website xem hồ sơ đã tồn tại chưa trước khi gửi lại".to_string(),
            Language::En => "Interrupted while sending previously — check on the website whether the record exists before re-sending".to_string(),
        },
        MessageCode::RowIdBlank => match lang {
            Language::Vi => "Mã định danh trống".to_string(),
            Language::En => "Identifier is blank".to_string(),
        },
        MessageCode::RowRecordIdBlank => match lang {
            Language::Vi => "medicalRecordId trống".to_string(),
            Language::En => "medicalRecordId is blank".to_string(),
        },
        MessageCode::RowCoerceError => match lang {
            Language::Vi => format!("Lỗi chuyển đổi: {d}"),
            Language::En => format!("Coercion error: {d}"),
        },
        MessageCode::RowFetchDetailFailed => match lang {
            Language::Vi => format!("Lỗi lấy chi tiết: {d}"),
            Language::En => format!("Fetch detail: {d}"),
        },
        MessageCode::RowPayloadInvalid => match lang {
            Language::Vi => format!("Dữ liệu gửi không hợp lệ: {d}"),
            Language::En => format!("Payload failed validation: {d}"),
        },
        MessageCode::RowNoPatient => {
            let query = param_text(params, "query");
            match lang {
                Language::Vi => format!("không tìm thấy bệnh nhân với {query}"),
                Language::En => format!("no patient found for {query}"),
            }
        }
        MessageCode::RowMultiMatch => {
            let count = param_text(params, "count");
            let query = param_text(params, "query");
            let base = match lang {
                Language::Vi => format!("{count} bệnh nhân khớp với {query}"),
                Language::En => format!("{count} patients match {query}"),
            };
            if param_is_truthy(params, "skipping") {
                match lang {
                    Language::Vi => format!("{base}; bỏ qua"),
                    Language::En => format!("{base}; skipping"),
                }
            } else {
                base
            }
        }
        MessageCode::RowMatchNoPatientId => {
            let query = param_text(params, "query");
            match lang {
                Language::Vi => format!("khớp với {query} không có trường patientId"),
                Language::En => format!("match for {query} has no patientId field"),
            }
        }
        MessageCode::CoerceCannotParse => {
            let col = param_text(params, "col");
            let value = param_text(params, "value");
            let ty = param_text(params, "type");
            match lang {
                Language::Vi => format!("{col}: không thể đọc {value} thành {ty} ({d})"),
                Language::En => format!("{col}: cannot parse {value} as {ty} ({d})"),
            }
        }
        MessageCode::CoerceMissingRequired => {
            let col = param_text(params, "col");
            match lang {
                Language::Vi => format!("thiếu cột bắt buộc {col}"),
                Language::En => format!("missing required column {col}"),
            }
        }
        MessageCode::CoerceRange => {
            let target = param_text(params, "target");
            let value = param_text(params, "value");
            let lo = param_text(params, "lo");
            let hi = param_text(params, "hi");
            match lang {
                Language::Vi => format!("{target}={value} nằm ngoài phạm vi {lo}–{hi}"),
                Language::En => format!("{target}={value} outside expected range {lo}–{hi}"),
            }
        }
        MessageCode::CoerceDateBefore => {
            let finish = param_text(params, "finish");
            let start = param_text(params, "start");
            match lang {
                Language::Vi => format!("finishExaminationDate ({finish}) trước examinationDate ({start})"),
                Language::En => format!("finishExaminationDate ({finish}) is before examinationDate ({start})"),
            }
        }
        MessageCode::FileMissingColumns => {
            let name = param_text(params, "name");
            let cols = param_joined_repr(params, "missing");
            match lang {
                Language::Vi => format!(
                    "File {name} thiếu cột bắt buộc: {cols} — dùng nút 'Mẫu Excel…' để tạo file đúng chế độ đã chọn."
                ),
                Language::En => format!(
                    "Excel {name} is missing required column(s): {cols} — use the Template button to generate a file for the selected mode."
                ),
            }
        }
        MessageCode::FileDuplicateColumns => {
            let name = param_text(params, "name");
            let cols = param_joined_repr(params, "dups");
            match lang {
                Language::Vi => format!(
                    "File {name} có tiêu đề cột bị trùng: {cols} — chỉ cột ngoài cùng bên phải được đọc; hãy đổi tên hoặc xoá cột trùng."
                ),
                Language::En => format!(
                    "Excel {name} has duplicate column header(s): {cols} — only the right-most copy would be read; rename or remove the duplicates."
                ),
            }
        }
        MessageCode::LogUnmappedColumns => {
            let n = param_text(params, "n");
            let cols = param_text(params, "cols");
            match lang {
                Language::Vi => format!("bỏ qua {n} cột Excel không có trong file mapping: {cols}"),
                Language::En => format!("ignoring {n} unmapped Excel column(s): {cols}"),
            }
        }
        MessageCode::LogFirstSearchSaved => match lang {
            Language::Vi => "Đã ghi phản hồi tìm kiếm đầu tiên để kiểm tra.".to_string(),
            Language::En => "Logged first search response for inspection.".to_string(),
        },
        MessageCode::LogRetry => {
            let delay = param_text(params, "delay");
            let attempt = param_text(params, "attempt");
            match lang {
                Language::Vi => format!("thử lại sau {delay}s (lần {attempt})"),
                Language::En => format!("retry in {delay}s (attempt {attempt})"),
            }
        }
        MessageCode::LogNoRecordId => {
            let row = param_text(params, "row");
            match lang {
                Language::Vi => format!("dòng {row}: máy chủ không trả về mã hồ sơ"),
                Language::En => format!("row {row}: no record id in server response"),
            }
        }
        MessageCode::LogLedgerCorrupt => {
            let n = param_text(params, "n");
            match lang {
                Language::Vi => {
                    format!("{n} dòng nhật ký gửi (ledger) không đọc được — các hàng đó có thể bị gửi lại")
                }
                Language::En => format!("{n} unreadable ledger line(s) — those rows may be re-sent"),
            }
        }
        MessageCode::LogSearchSavedRow => {
            let row = param_text(params, "row");
            let filename = param_text(params, "filename");
            match lang {
                Language::Vi => format!("đã lưu phản hồi tìm kiếm cho dòng {row} ({filename})"),
                Language::En => format!("saved search response for row {row} ({filename})"),
            }
        }
        MessageCode::LogTokenShort => {
            let needed = param_text(params, "needed");
            let left = param_text(params, "left");
            match lang {
                Language::Vi => format!(
                    "⚠ Token có thể hết hạn trước khi chạy xong lô này (cần ~{needed} phút, còn ~{left} phút) — nên đăng nhập lại trước khi chạy"
                ),
                Language::En => format!(
                    "token may expire before this batch finishes (~{needed} min needed, ~{left} min left) — consider logging in again first"
                ),
            }
        }
        MessageCode::LogDrift => {
            let endpoint = param_text(params, "endpoint");
            match lang {
                Language::Vi => format!(
                    "⚠ Phản hồi máy chủ từ {endpoint} không nhận dạng được — API của website có thể đã thay đổi. Hãy chạy thử và kiểm tra kết quả trước khi gửi thật."
                ),
                Language::En => format!(
                    "⚠ Server response from {endpoint} was not recognised — the website's API may have changed. Dry-run and check the results before committing."
                ),
            }
        }
        MessageCode::LoginWaiting => match lang {
            Language::Vi => "Vui lòng đăng nhập trong cửa sổ trình duyệt…".to_string(),
            Language::En => "Please log in in the browser window…".to_string(),
        },
        MessageCode::LoginTokenCaptured => match lang {
            Language::Vi => "Đã lấy token.".to_string(),
            Language::En => "Token captured.".to_string(),
        },
        MessageCode::RowSearchFailed | MessageCode::Passthrough => unreachable!(),
    }
}

/// Bilingual status label matching `src/hssk_gui/render.py` and `tests/golden/vi_messages_golden.json`.
pub fn translate_status(status: RowStatus, lang: Language) -> &'static str {
    if lang == Language::En {
        return render_status_en(status);
    }
    match status {
        RowStatus::Created => "Đã tạo",
        RowStatus::Updated => "Đã cập nhật",
        RowStatus::Deleted => "Đã xoá",
        RowStatus::DryRunOk => "Chạy thử OK",
        RowStatus::SkippedAlready => "Bỏ qua (đã gửi)",
        RowStatus::PendingVerify => "Cần kiểm tra lại",
        RowStatus::Invalid => "Không hợp lệ",
        RowStatus::NoPatient => "Không thấy bệnh nhân",
        RowStatus::MultiMatch => "Trùng nhiều bệnh nhân",
        RowStatus::Failed => "Thất bại",
        RowStatus::AuthExpired => "Token hết hạn",
        RowStatus::RateLimited => "Máy chủ bận",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hssk_core::events::render_en;
    use serde_json::{Value, json};
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn all_text_keys_non_empty_in_vi_and_en() {
        let keys = [
            TextKey::AppTitle,
            TextKey::AppSubtitle,
            TextKey::LangSwitchLabel,
            TextKey::TermsTitle,
            TextKey::TermsSubtitle,
            TextKey::TermsTabResponsibility,
            TextKey::TermsTabPrivacy,
            TextKey::TermsTabSecurity,
            TextKey::TermsBodyResponsibility,
            TextKey::TermsBodyPrivacy,
            TextKey::TermsBodySecurity,
            TextKey::TermsAccept,
            TextKey::TermsDecline,
            TextKey::LoginTitle,
            TextKey::LoginSubtitle,
            TextKey::StepCredentials,
            TextKey::StepOtp,
            TextKey::UsernameLabel,
            TextKey::UsernamePlaceholder,
            TextKey::PasswordLabel,
            TextKey::PasswordPlaceholder,
            TextKey::SignInCta,
            TextKey::SigningInCta,
            TextKey::OtpTitle,
            TextKey::OtpSentHintPrefix,
            TextKey::OtpLabel,
            TextKey::OtpPlaceholder,
            TextKey::OtpHint,
            TextKey::VerifyOtpCta,
            TextKey::VerifyingOtpCta,
            TextKey::BackCta,
            TextKey::ResendOtpCta,
            TextKey::ContinueOfflineCta,
            TextKey::CancelSwitchCta,
            TextKey::AuthErrTitle,
            TextKey::StepperPickFile,
            TextKey::StepperValidate,
            TextKey::StepperRun,
            TextKey::SessionOnline,
            TextKey::SessionOffline,
            TextKey::SessionExpiring,
            TextKey::SessionExpired,
            TextKey::ProfileUnavailableBadge,
            TextKey::RetryProfileCta,
            TextKey::SwitchAccountCta,
            TextKey::SignOutCta,
            TextKey::SignInHeaderCta,
            TextKey::DryRunSafetyPill,
            TextKey::WorkspaceHeroTitle,
            TextKey::WorkspaceHeroBody,
            TextKey::WorkspaceSafetyNoteTitle,
            TextKey::WorkspaceSafetyNoteBody,
            TextKey::OfflineToolsCardTitle,
            TextKey::OfflineToolsCardBody,
            TextKey::PhaseStatusTitle,
            TextKey::PhaseStatusBody,
        ];

        for key in keys {
            assert!(
                !tr(Language::Vi, key).trim().is_empty(),
                "missing VI for {key:?}"
            );
            assert!(
                !tr(Language::En, key).trim().is_empty(),
                "missing EN for {key:?}"
            );
        }
    }

    #[test]
    fn golden_vi_messages_and_typed_events_match_fixture() {
        let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/vi_messages_golden.json");
        let raw = fs::read_to_string(&golden_path).expect("golden fixture must exist");
        let doc: Value = serde_json::from_str(&raw).expect("valid golden json");

        let who = "Nguyễn Thị Hoa";
        let q = "'027148003240'";
        let cases: Vec<(&str, Msg)> = vec![
            ("row_created_bare", Msg::new(MessageCode::RowCreated)),
            (
                "row_created_who",
                Msg::new(MessageCode::RowCreated).with("who", who),
            ),
            ("row_updated_bare", Msg::new(MessageCode::RowUpdated)),
            (
                "row_updated_who",
                Msg::new(MessageCode::RowUpdated).with("who", who),
            ),
            ("row_deleted_bare", Msg::new(MessageCode::RowDeleted)),
            (
                "row_deleted_who",
                Msg::new(MessageCode::RowDeleted).with("who", who),
            ),
            ("row_dryrun_bare", Msg::new(MessageCode::RowDryRun)),
            (
                "row_dryrun_who",
                Msg::new(MessageCode::RowDryRun).with("who", who),
            ),
            (
                "row_created_no_rid",
                Msg::new(MessageCode::RowCreated)
                    .with("who", who)
                    .with("no_record_id", true),
            ),
            (
                "row_created_bare_no_rid",
                Msg::new(MessageCode::RowCreated).with("no_record_id", true),
            ),
            ("row_already", Msg::new(MessageCode::RowAlreadyProcessed)),
            ("row_id_blank", Msg::new(MessageCode::RowIdBlank)),
            (
                "row_recordid_blank",
                Msg::new(MessageCode::RowRecordIdBlank),
            ),
            (
                "row_fetch_detail",
                Msg::new(MessageCode::RowFetchDetailFailed).with_detail("HTTP 404"),
            ),
            (
                "row_no_patient",
                Msg::new(MessageCode::RowNoPatient).with("query", q),
            ),
            (
                "row_multi_match",
                Msg::new(MessageCode::RowMultiMatch)
                    .with("count", 2)
                    .with("query", q),
            ),
            (
                "row_multi_match_skip",
                Msg::new(MessageCode::RowMultiMatch)
                    .with("count", 2)
                    .with("query", q)
                    .with("skipping", true),
            ),
            (
                "row_match_no_pid",
                Msg::new(MessageCode::RowMatchNoPatientId).with("query", q),
            ),
            (
                "coerce_cannot_parse",
                Msg::new(MessageCode::CoerceCannotParse)
                    .with("col", "'Tuổi'")
                    .with("value", "'abc'")
                    .with("type", "int")
                    .with_detail("invalid"),
            ),
            (
                "coerce_range_warn",
                Msg::new(MessageCode::CoerceRange)
                    .with("target", "Mạch")
                    .with("value", 250)
                    .with("lo", 30)
                    .with("hi", 200),
            ),
            (
                "coerce_date_before",
                Msg::new(MessageCode::CoerceDateBefore)
                    .with("finish", "17/06/2026")
                    .with("start", "18/06/2026"),
            ),
            (
                "coerce_missing_required",
                Msg::new(MessageCode::CoerceMissingRequired).with("col", "'Mã định danh'"),
            ),
            (
                "file_missing_columns",
                Msg::new(MessageCode::FileMissingColumns)
                    .with("name", "foo.xlsx")
                    .with("missing", json!(["Mã hồ sơ"]))
                    .with("headers", json!(["A", "B"])),
            ),
            (
                "file_duplicate_columns",
                Msg::new(MessageCode::FileDuplicateColumns)
                    .with("name", "foo.xlsx")
                    .with("dups", json!(["X"])),
            ),
            (
                "coerce_unmapped",
                Msg::new(MessageCode::LogUnmappedColumns)
                    .with("n", 2)
                    .with("cols", "'A', 'B'"),
            ),
            (
                "log_first_search",
                Msg::new(MessageCode::LogFirstSearchSaved),
            ),
            (
                "log_retry",
                Msg::new(MessageCode::LogRetry)
                    .with("delay", "2.5")
                    .with("attempt", 3),
            ),
            (
                "log_no_record_id",
                Msg::new(MessageCode::LogNoRecordId).with("row", 5),
            ),
            (
                "log_ledger_corrupt",
                Msg::new(MessageCode::LogLedgerCorrupt).with("n", 3),
            ),
            (
                "log_saved_search",
                Msg::new(MessageCode::LogSearchSavedRow)
                    .with("row", 5)
                    .with("filename", "search_response_row_5.json"),
            ),
            (
                "log_unmapped",
                Msg::new(MessageCode::LogUnmappedColumns)
                    .with("n", 2)
                    .with("cols", "'A', 'B'"),
            ),
            (
                "log_token_short",
                Msg::new(MessageCode::LogTokenShort)
                    .with("needed", 10)
                    .with("left", 5),
            ),
            ("login_waiting", Msg::new(MessageCode::LoginWaiting)),
            ("login_captured", Msg::new(MessageCode::LoginTokenCaptured)),
        ];

        let messages = doc["messages"].as_object().expect("messages map");
        assert_eq!(messages.len(), 35);
        for (id, msg) in &cases {
            let entry = &messages[*id];
            let expected_raw = entry["raw"].as_str().unwrap().trim_start_matches("⚠ ");
            let expected_vi = entry["vi"].as_str().unwrap();
            let expected_en = entry["en"].as_str().unwrap();
            assert_eq!(render_en(msg), expected_raw, "raw mismatch for {id}");
            if *id == "coerce_range_warn" {
                assert_eq!(
                    render_validation_row(&[], std::slice::from_ref(msg), Language::Vi),
                    expected_vi,
                    "VI warning mismatch for {id}"
                );
                assert_eq!(
                    render_validation_row(&[], std::slice::from_ref(msg), Language::En),
                    expected_en,
                    "EN warning mismatch for {id}"
                );
            } else {
                assert_eq!(
                    render_msg(msg, Language::Vi),
                    expected_vi,
                    "VI mismatch for {id}"
                );
                assert_eq!(
                    render_msg(msg, Language::En),
                    expected_en,
                    "EN mismatch for {id}"
                );
            }
        }

        // row_coercion_error renders raw detail verbatim in GUI (matching test_gui_i18n.py)
        let coerce_err = Msg::new(MessageCode::RowCoerceError)
            .with_detail("'Tuổi': cannot parse 'abc' as int (bad)");
        assert_eq!(
            render_en(&coerce_err),
            messages["row_coercion_error"]["raw"].as_str().unwrap()
        );
        assert_eq!(
            render_msg(&coerce_err, Language::Vi),
            "Lỗi chuyển đổi: 'Tuổi': cannot parse 'abc' as int (bad)"
        );
        assert_eq!(
            render_msg(&coerce_err, Language::En),
            "Coercion error: 'Tuổi': cannot parse 'abc' as int (bad)"
        );

        // Newer codes not in pre-refactor golden: ROW_PENDING_VERIFY, ROW_PAYLOAD_INVALID, LOG_DRIFT
        let pending = Msg::new(MessageCode::RowPendingVerify);
        assert_eq!(
            render_msg(&pending, Language::Vi),
            "Lần gửi trước bị gián đoạn — kiểm tra trên website xem hồ sơ đã tồn tại chưa trước khi gửi lại"
        );
        assert_eq!(
            render_msg(&pending, Language::En),
            "Interrupted while sending previously — check on the website whether the record exists before re-sending"
        );

        let invalid_payload = Msg::new(MessageCode::RowPayloadInvalid)
            .with_detail("medicalRecordInfo.symptomss: Extra inputs");
        assert_eq!(
            render_msg(&invalid_payload, Language::Vi),
            "Dữ liệu gửi không hợp lệ: medicalRecordInfo.symptomss: Extra inputs"
        );
        assert_eq!(
            render_msg(&invalid_payload, Language::En),
            "Payload failed validation: medicalRecordInfo.symptomss: Extra inputs"
        );

        let drift = LogEvent::new(Some(MessageCode::LogDrift))
            .with("endpoint", "/api/v1/report/patient/search");
        assert_eq!(
            render_log(&drift, Language::Vi),
            "⚠ Phản hồi máy chủ từ /api/v1/report/patient/search không nhận dạng được — API của website có thể đã thay đổi. Hãy chạy thử và kiểm tra kết quả trước khi gửi thật."
        );
        assert_eq!(
            render_log(&drift, Language::En),
            "⚠ Server response from /api/v1/report/patient/search was not recognised — the website's API may have changed. Dry-run and check the results before committing."
        );

        let raw_log = LogEvent::new(None).with_detail("some raw diagnostic");
        assert_eq!(render_log(&raw_log, Language::Vi), "some raw diagnostic");
        assert_eq!(render_log(&raw_log, Language::En), "some raw diagnostic");

        let passthrough = Msg::new(MessageCode::Passthrough).with_detail("raw passthrough");
        assert_eq!(render_msg(&passthrough, Language::Vi), "raw passthrough");

        let search_failed = Msg::new(MessageCode::RowSearchFailed).with_detail("HTTP 500");
        assert_eq!(render_msg(&search_failed, Language::Vi), "search: HTTP 500");
        assert_eq!(render_msg(&search_failed, Language::En), "search: HTTP 500");

        let all_joined = render_all(
            &[
                Msg::new(MessageCode::CoerceMissingRequired).with("col", "'X'"),
                Msg::new(MessageCode::CoerceCannotParse)
                    .with("col", "'Tuổi'")
                    .with("value", "'a'")
                    .with("type", "int")
                    .with_detail("e"),
            ],
            Language::Vi,
        );
        assert_eq!(
            all_joined,
            "thiếu cột bắt buộc 'X'; 'Tuổi': không thể đọc 'a' thành int (e)"
        );

        // Status translations: 11 golden + PendingVerify = 12 variants
        let statuses = doc["statuses"].as_object().expect("statuses map");
        assert_eq!(statuses.len(), 11);
        for (key, entry) in statuses {
            let status: RowStatus = serde_json::from_value(Value::String(key.clone()))
                .unwrap_or_else(|e| panic!("missing RowStatus variant {key}: {e}"));
            let expected_vi = entry["vi"].as_str().unwrap();
            let expected_en = entry["en"].as_str().unwrap();
            assert_eq!(
                translate_status(status, Language::Vi),
                expected_vi,
                "status VI {key}"
            );
            assert_eq!(
                translate_status(status, Language::En),
                expected_en,
                "status EN {key}"
            );
        }
        assert_eq!(
            translate_status(RowStatus::PendingVerify, Language::Vi),
            "Cần kiểm tra lại"
        );
        assert_eq!(
            translate_status(RowStatus::PendingVerify, Language::En),
            "Needs verification"
        );
    }
}
