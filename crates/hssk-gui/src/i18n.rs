#![allow(dead_code)] // Phase 2-4 results/batch renderers live here alongside active Phase 1 strings.

use std::sync::LazyLock;

use hssk_core::errors::AuthError;
use hssk_core::events::{
    LogEvent, LogStatus, MessageCode, Msg, RowStatus, render_en, render_log_en, render_status_en,
};
use hssk_core::ui_settings::Language;
use regex::Regex;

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

/// Bilingual renderer for `hssk_core::events::Msg`, matching `tests/golden/vi_messages_golden.json`.
pub fn render_msg(msg: &Msg, lang: Language) -> String {
    if lang == Language::En {
        return render_en(msg);
    }

    match msg.code {
        MessageCode::ReadingFile => format!("Đang đọc tệp {}...", msg.str_param("path")),
        MessageCode::RowsLoaded => format!("Đã nạp {} dòng.", msg.num_param("count")),
        MessageCode::RowsLimited => format!("Giới hạn {} dòng đầu.", msg.num_param("limit")),
        MessageCode::StopOnErrorBanner => {
            "Chế độ dừng khi gặp lỗi: sẽ dừng ngay ở lỗi đầu tiên.".to_string()
        }
        MessageCode::ConfirmProceed => format!(
            "Tiếp tục thực hiện {} trên {} dòng?",
            msg.str_param("action"),
            msg.num_param("count")
        ),
        MessageCode::Cancelled => "Người dùng đã hủy.".to_string(),
        MessageCode::NothingToExecute => "Không có dữ liệu cần thực hiện.".to_string(),
        MessageCode::SavedResults => format!("Đã lưu kết quả vào {}.", msg.str_param("path")),

        MessageCode::DryRunBanner => {
            "CHẠY THỬ — chỉ xem trước dữ liệu, KHÔNG gửi yêu cầu lên máy chủ.".to_string()
        }
        MessageCode::NoValidRows => "Không có dòng hợp lệ để xử lý.".to_string(),
        MessageCode::RowWillSend => {
            format!(
                "Dòng {}: sẽ gửi {}.",
                msg.num_param("row"),
                msg.str_param("summary")
            )
        }
        MessageCode::RowSkipped => {
            format!(
                "Dòng {}: bỏ qua ({}).",
                msg.num_param("row"),
                msg.str_param("reason")
            )
        }
        MessageCode::RowError => {
            format!(
                "Dòng {}: lỗi ({}).",
                msg.num_param("row"),
                msg.str_param("detail")
            )
        }

        MessageCode::PromptBrowserLogin => {
            "Cần đăng nhập trình duyệt để lấy token xác thực.".to_string()
        }
        MessageCode::OpeningPortal => format!("Đang mở {}...", msg.str_param("url")),
        MessageCode::PortalOpened => {
            "Vui lòng đăng nhập trên cổng và nhập OTP nếu được yêu cầu.".to_string()
        }
        MessageCode::BrowserLoginWaiting => "Đang chờ hoàn tất đăng nhập...".to_string(),
        MessageCode::TokenCaptured => "Đã lưu token xác thực.".to_string(),

        MessageCode::AuthSigningIn => "Đang đăng nhập...".to_string(),
        MessageCode::AuthOtpSent => format!(
            "Đã gửi mã OTP tới số {}. Vui lòng nhập mã xác thực.",
            msg.str_param("phone")
        ),
        MessageCode::AuthVerifyingOtp => "Đang xác thực mã OTP...".to_string(),
        MessageCode::AuthFetchingProfile => "Đang tải hồ sơ cơ sở y tế...".to_string(),
        MessageCode::AuthLoggedIn => format!("Đã đăng nhập: {}.", msg.str_param("identity")),
        MessageCode::AuthProfileUnavailable => {
            "Đã đăng nhập; tạm thời chưa tải được hồ sơ cơ sở y tế.".to_string()
        }
        MessageCode::AuthLoggedOut => "Đã đăng xuất và xóa thông tin xác thực cục bộ.".to_string(),

        MessageCode::PrecheckTokenValid => format!(
            "Phiên đăng nhập hợp lệ (còn ~{} phút).",
            msg.num_param("minutes")
        ),
        MessageCode::PrecheckTokenExpiring => format!(
            "Phiên đăng nhập sắp hết hạn (còn ~{} phút).",
            msg.num_param("minutes")
        ),
        MessageCode::PrecheckTokenMissing => {
            "Chưa có token đăng nhập. Vui lòng đăng nhập trước.".to_string()
        }
        MessageCode::PrecheckTokenExpired => {
            "Token đăng nhập đã hết hạn. Vui lòng đăng nhập lại.".to_string()
        }
        MessageCode::PrecheckDryRunOk => {
            "Sẵn sàng chạy thử (không phát sinh yêu cầu mạng).".to_string()
        }

        MessageCode::ErrorNetwork => format!("Lỗi kết nối mạng: {}", msg.str_param("detail")),
        MessageCode::ErrorAuthExpired => {
            "Phiên đăng nhập đã hết hạn hoặc bị máy chủ từ chối (401/403).".to_string()
        }
        MessageCode::ErrorServerRejected => {
            format!("Máy chủ từ chối yêu cầu: {}", msg.str_param("detail"))
        }
        MessageCode::ErrorRateLimited => {
            "Máy chủ giới hạn tần suất (429). Vui lòng đợi trước khi thử lại.".to_string()
        }
        MessageCode::ErrorCircuitBreaker => {
            format!("Đã dừng do gặp {} lỗi liên tiếp.", msg.num_param("count"))
        }
        MessageCode::ErrorExcelInvalid => {
            format!("Tệp Excel không hợp lệ: {}", msg.str_param("detail"))
        }
        MessageCode::ErrorInvalidRowsAbort => format!(
            "Có {} dòng không hợp lệ; đã hủy trước khi gửi dữ liệu.",
            msg.num_param("count")
        ),
        MessageCode::ErrorConfig => {
            format!("Lỗi cấu hình: {}", msg.str_param("detail"))
        }
        MessageCode::ErrorUnknown => format!("Lỗi không mong muốn: {}", msg.str_param("detail")),
    }
}

pub fn render_log(ev: &LogEvent, lang: Language) -> String {
    if lang == Language::En {
        return render_log_en(ev);
    }
    let status = match ev.status {
        LogStatus::Ok => "THÀNH CÔNG",
        LogStatus::Skipped => "BỎ QUA",
        LogStatus::Error => "LỖI",
        LogStatus::DryRun => "CHẠY THỬ",
    };
    let detail = ev
        .detail
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| format!(" - {s}"))
        .unwrap_or_default();
    format!("[{} dòng {}] {}{}", ev.sheet, ev.row, status, detail)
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
        RowStatus::Invalid => "Không hợp lệ",
        RowStatus::NoPatient => "Không thấy bệnh nhân",
        RowStatus::MultiMatch => "Trùng nhiều bệnh nhân",
        RowStatus::Failed => "Thất bại",
        RowStatus::AuthExpired => "Token hết hạn",
        RowStatus::RateLimited => "Máy chủ bận",
    }
}

static RE_MULTI_MATCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+) patients match '([^']+)'(; skipping)?$").unwrap());
static RE_NO_PATIENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^no patient found for '([^']+)'$").unwrap());
static RE_MATCH_NO_PID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^match for '([^']+)' has no patientId field$").unwrap());
static RE_CANNOT_PARSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^'([^']+)': cannot parse '([^']+)' as ([^ ]+) \(([^)]+)\)$").unwrap()
});
static RE_RANGE_WARN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^⚠ ([^=]+)=([^ ]+) outside expected range (.+)$").unwrap());
static RE_DATE_BEFORE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([^ ]+) \(([^)]+)\) is before ([^ ]+) \(([^)]+)\)$").unwrap());
static RE_MISSING_REQ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^missing required column '([^']+)'$").unwrap());
static RE_MISSING_COLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^Excel (.+?) is missing mapped column\(s\): \[(.+?)\]\.").unwrap()
});
static RE_DUP_COLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^Excel (.+?) has duplicate mapped column header\(s\): \[(.+?)\]\.").unwrap()
});
static RE_UNMAPPED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^ignoring (\d+) unmapped Excel column\(s\): (.+)$").unwrap());
static RE_RETRY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^retry in ([^ ]+) \(attempt (\d+)\)$").unwrap());
static RE_NO_RID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^row (\d+): no record id in server response$").unwrap());
static RE_LEDGER_CORRUPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d+) unreadable ledger line\(s\) — those rows may be re-sent$").unwrap()
});
static RE_SAVED_SEARCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^saved search response for row (\d+) \(([^)]+)\)$").unwrap());
static RE_TOKEN_SHORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^token may expire before this batch finishes \(~(\d+) min needed, ~(\d+) min left\) — consider logging in again first$",
    )
    .unwrap()
});

/// Translate raw engine messages/coercion warnings/log lines to VI or EN,
/// matching `tests/golden/vi_messages_golden.json`.
pub fn translate_raw_message(kind: &str, raw: &str, lang: Language) -> String {
    let trimmed = raw.trim();
    match (kind, lang) {
        ("message", _) => translate_row_message(trimmed, lang),
        ("coerce", _) => translate_coerce_message(trimmed, lang),
        ("log", _) => translate_log_message(trimmed, lang),
        ("login", _) => translate_login_message(trimmed, lang),
        _ => translate_row_message(trimmed, lang),
    }
}

fn translate_row_message(raw: &str, lang: Language) -> String {
    if let Some(rest) = raw.strip_prefix("created — ") {
        if let Some(who) = rest.strip_suffix(" (no record id returned)") {
            return match lang {
                Language::Vi => format!("Đã tạo — {who} (không nhận được mã hồ sơ)"),
                Language::En => format!("Created — {who} (no record id returned)"),
            };
        }
        return match lang {
            Language::Vi => format!("Đã tạo — {rest}"),
            Language::En => format!("Created — {rest}"),
        };
    }
    if raw == "created (no record id returned)" {
        return match lang {
            Language::Vi => "Đã tạo (không nhận được mã hồ sơ)".to_string(),
            Language::En => "Created (no record id returned)".to_string(),
        };
    }
    if raw == "created" {
        return match lang {
            Language::Vi => "Đã tạo".to_string(),
            Language::En => "Created".to_string(),
        };
    }
    if let Some(who) = raw.strip_prefix("updated — ") {
        return match lang {
            Language::Vi => format!("Đã cập nhật — {who}"),
            Language::En => format!("Updated — {who}"),
        };
    }
    if raw == "updated" {
        return match lang {
            Language::Vi => "Đã cập nhật".to_string(),
            Language::En => "Updated".to_string(),
        };
    }
    if let Some(who) = raw.strip_prefix("deleted — ") {
        return match lang {
            Language::Vi => format!("Đã xoá — {who}"),
            Language::En => format!("Deleted — {who}"),
        };
    }
    if raw == "deleted" {
        return match lang {
            Language::Vi => "Đã xoá".to_string(),
            Language::En => "Deleted".to_string(),
        };
    }
    if let Some(who) = raw.strip_prefix("payload built (not sent) — ") {
        return match lang {
            Language::Vi => format!("Đã dựng dữ liệu (chưa gửi) — {who}"),
            Language::En => format!("Payload built (not sent) — {who}"),
        };
    }
    if raw == "payload built (not sent)" {
        return match lang {
            Language::Vi => "Đã dựng dữ liệu (chưa gửi)".to_string(),
            Language::En => "Payload built (not sent)".to_string(),
        };
    }
    if raw == "already processed" {
        return match lang {
            Language::Vi => "Đã xử lý trước đó".to_string(),
            Language::En => "Already processed".to_string(),
        };
    }
    if raw == "identifier is blank" {
        return match lang {
            Language::Vi => "Mã định danh trống".to_string(),
            Language::En => "Identifier is blank".to_string(),
        };
    }
    if raw == "medicalRecordId is blank" {
        return match lang {
            Language::Vi => "medicalRecordId trống".to_string(),
            Language::En => "medicalRecordId is blank".to_string(),
        };
    }
    if let Some(rest) = raw.strip_prefix("coercion error: ") {
        return match lang {
            Language::Vi => format!("Lỗi chuyển đổi: {rest}"),
            Language::En => format!("Coercion error: {rest}"),
        };
    }
    if let Some(rest) = raw.strip_prefix("fetch detail: ") {
        return match lang {
            Language::Vi => format!("Lỗi lấy chi tiết: {rest}"),
            Language::En => format!("Fetch detail: {rest}"),
        };
    }
    if lang == Language::En {
        return raw.to_string();
    }
    if let Some(c) = RE_NO_PATIENT.captures(raw) {
        return format!("không tìm thấy bệnh nhân với '{}'", &c[1]);
    }
    if let Some(c) = RE_MULTI_MATCH.captures(raw) {
        let suffix = if c.get(3).is_some() { "; bỏ qua" } else { "" };
        return format!("{} bệnh nhân khớp với '{}'{}", &c[1], &c[2], suffix);
    }
    if let Some(c) = RE_MATCH_NO_PID.captures(raw) {
        return format!("khớp với '{}' không có trường patientId", &c[1]);
    }
    raw.to_string()
}

fn translate_coerce_message(raw: &str, lang: Language) -> String {
    if let Some(c) = RE_MISSING_COLS.captures(raw) {
        let file = &c[1];
        let cols = &c[2];
        return match lang {
            Language::Vi => format!(
                "File {file} thiếu cột bắt buộc: {cols} — dùng nút 'Mẫu Excel…' để tạo file đúng chế độ đã chọn."
            ),
            Language::En => format!(
                "Excel {file} is missing required column(s): {cols} — use the Template button to generate a file for the selected mode."
            ),
        };
    }
    if let Some(c) = RE_DUP_COLS.captures(raw) {
        let file = &c[1];
        let cols = &c[2];
        return match lang {
            Language::Vi => format!(
                "File {file} có tiêu đề cột bị trùng: {cols} — chỉ cột ngoài cùng bên phải được đọc; hãy đổi tên hoặc xoá cột trùng."
            ),
            Language::En => format!(
                "Excel {file} has duplicate column header(s): {cols} — only the right-most copy would be read; rename or remove the duplicates."
            ),
        };
    }
    if lang == Language::En {
        return raw.to_string();
    }
    if let Some(c) = RE_CANNOT_PARSE.captures(raw) {
        return format!(
            "'{}': không thể đọc '{}' thành {} ({})",
            &c[1], &c[2], &c[3], &c[4]
        );
    }
    if let Some(c) = RE_RANGE_WARN.captures(raw) {
        return format!("⚠ {}={} nằm ngoài phạm vi {}", &c[1], &c[2], &c[3]);
    }
    if let Some(c) = RE_DATE_BEFORE.captures(raw) {
        return format!("{} ({}) trước {} ({})", &c[1], &c[2], &c[3], &c[4]);
    }
    if let Some(c) = RE_MISSING_REQ.captures(raw) {
        return format!("thiếu cột bắt buộc '{}'", &c[1]);
    }
    if let Some(c) = RE_UNMAPPED.captures(raw) {
        return format!(
            "bỏ qua {} cột Excel không có trong file mapping: {}",
            &c[1], &c[2]
        );
    }
    raw.to_string()
}

fn translate_log_message(raw: &str, lang: Language) -> String {
    if lang == Language::En {
        return raw.to_string();
    }
    if raw == "Logged first search response for inspection." {
        return "Đã ghi phản hồi tìm kiếm đầu tiên để kiểm tra.".to_string();
    }
    if let Some(c) = RE_RETRY.captures(raw) {
        return format!("thử lại sau {} (lần {})", &c[1], &c[2]);
    }
    if let Some(c) = RE_NO_RID.captures(raw) {
        return format!("dòng {}: máy chủ không trả về mã hồ sơ", &c[1]);
    }
    if let Some(c) = RE_LEDGER_CORRUPT.captures(raw) {
        return format!(
            "{} dòng nhật ký gửi (ledger) không đọc được — các hàng đó có thể bị gửi lại",
            &c[1]
        );
    }
    if let Some(c) = RE_SAVED_SEARCH.captures(raw) {
        return format!("đã lưu phản hồi tìm kiếm cho dòng {} ({})", &c[1], &c[2]);
    }
    if let Some(c) = RE_UNMAPPED.captures(raw) {
        return format!(
            "bỏ qua {} cột Excel không có trong file mapping: {}",
            &c[1], &c[2]
        );
    }
    if let Some(c) = RE_TOKEN_SHORT.captures(raw) {
        return format!(
            "⚠ Token có thể hết hạn trước khi chạy xong lô này (cần ~{} phút, còn ~{} phút) — nên đăng nhập lại trước khi chạy",
            &c[1], &c[2]
        );
    }
    raw.to_string()
}

fn translate_login_message(raw: &str, lang: Language) -> String {
    if lang == Language::En {
        return raw.to_string();
    }
    match raw {
        "Please log in in the browser window…" => {
            "Vui lòng đăng nhập trong cửa sổ trình duyệt…".to_string()
        }
        "Token captured." => "Đã lấy token.".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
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
    fn golden_vi_messages_match_fixture() {
        let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/vi_messages_golden.json");
        let raw = fs::read_to_string(&golden_path).expect("golden fixture must exist");
        let doc: Value = serde_json::from_str(&raw).expect("valid golden json");

        let messages = doc["messages"].as_object().expect("messages map");
        assert_eq!(messages.len(), 35);
        for (id, entry) in messages {
            let kind = entry["kind"].as_str().unwrap();
            let raw_text = entry["raw"].as_str().unwrap();
            let expected_vi = entry["vi"].as_str().unwrap();
            let expected_en = entry["en"].as_str().unwrap();
            assert_eq!(
                translate_raw_message(kind, raw_text, Language::Vi),
                expected_vi,
                "VI mismatch for {id}"
            );
            assert_eq!(
                translate_raw_message(kind, raw_text, Language::En),
                expected_en,
                "EN mismatch for {id}"
            );
        }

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

        // Also smoke-check render_msg for structured events in both languages
        let auth_msg = Msg::new(MessageCode::AuthOtpSent).with("phone", "0976xxxxxx");
        assert!(render_msg(&auth_msg, Language::Vi).contains("0976xxxxxx"));
        assert!(render_msg(&auth_msg, Language::En).contains("0976xxxxxx"));
    }
}
