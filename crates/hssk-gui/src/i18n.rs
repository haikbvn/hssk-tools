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

    // Workspace header & safety stepper
    GuiAlreadyRunning,
    StepperLogin,
    StepperFile,
    StepperValidated,
    StepperDryRun,
    StepperCommit,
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
    LiveModeSafetyPill,

    // Menus & toolbar
    MenuFile,
    MenuOpenExcel,
    MenuOpenRecent,
    MenuRecentEmpty,
    MenuOpenReportsRoot,
    MenuPurgeReports,
    MenuSettings,
    MenuPreferences,
    MenuHelp,
    MenuUserGuide,
    MenuSupportBundle,
    MenuTerms,
    MenuPrivacy,
    MenuSecurity,
    MenuSponsor,
    MenuAbout,
    MenuQuit,
    FooterSponsor,

    // Data & Run control cards
    GroupData,
    GroupRun,
    GroupResults,
    BtnChooseExcel,
    LblNoFile,
    BtnRecentFiles,
    BtnTemplate,
    BtnOpenMapping,
    BtnValidate,
    DropOverlayHint,
    DropInvalidFile,
    LblMode,
    ModeCreate,
    ModeUpdate,
    ModeDelete,
    LblDelay,
    LblLimit,
    ChkDryRun,
    ChkRetryPending,
    TipRetryPending,
    BtnStartDryRun,
    BtnStartCreateLive,
    BtnStartUpdateLive,
    BtnStartDeleteLive,
    BtnStop,
    BannerProductionCreate,
    BannerProductionUpdate,
    BannerProductionDelete,
    TipMode,
    TipDelay,
    TipLimit,
    TipDryRun,
    TipChooseExcel,
    TipValidate,
    TipStop,
    TipStartReady,
    TipStartBusy,
    TipStartNeedLogin,
    TipStartNeedFile,
    TipStartNeedBoth,
    TipStartNeedFacility,
    InlineFacilityMissing,

    // Progress, counters, results table & filters
    ColRow,
    ColIdentifier,
    ColStatus,
    ColPatientId,
    ColRecordId,
    ColMessage,
    CounterOk,
    CounterSkipped,
    CounterFailed,
    CounterAborted,
    CounterValid,
    CounterWarns,
    CounterInvalid,
    PhFilter,
    ChkProblemsOnly,
    FilterAllStatuses,
    TipStatusFilter,
    BtnClearLog,
    LogPlaceholder,
    EmptyResults,
    BtnExportCsv,
    BtnOpenResults,
    BtnOpenReport,
    CtxCopyCell,
    CtxCopyRow,
    CtxCopyAll,
    ValStatusInvalid,
    ValStatusWarning,
    MsgNoIssues,
    LblAbortedToken,
    LblAbortedServer,
    LblCancelled,
    LblError,
    MsgTokenExpiredAbort,
    MsgRateLimitedAbort,
    MsgRunCancelled,
    LogTokenLow,
    LogTokenExpired,

    // Maintenance, updates & close guard
    DlgPurgeTitle,
    MsgPurgeNone,
    MsgPurgeDone,
    MsgAutoPurgeDone,
    DlgStillStopping,
    MsgStillStopping,
    DlgTemplateError,
    DlgTemplateCreated,
    DlgValidation,
    DlgMappingError,
    DlgRunFailed,
    MsgUpdateNeedsRecordId,
    MsgDeleteNeedsRecordId,
    UpdateLink,
    UpdateDownloadInstall,
    UpdateDownloaded,
    UpdateVerifyFailed,
    UpdateDownloadFailed,
    UpdateOpenInBrowser,
    UpdateCancel,
    UpdateInstallWinTitle,
    UpdateInstallWinConfirm,
    UpdateInstallMacHint,

    // Dialogs (Confirm Production, Preferences, Guide, Legal, Sponsor, Support, About)
    DlgConfirmPushTitle,
    MsgConfirmPushCreate,
    MsgConfirmPushUpdate,
    MsgConfirmPushDelete,
    MsgNotValidatedWarn,
    BtnConfirmPush,
    BtnCancel,
    BtnOk,
    BtnApply,
    BtnClose,
    BtnYes,
    BtnNo,

    DlgPrefsTitle,
    TabGeneral,
    TabRecordDefaults,
    GrpRunDefaults,
    GrpAppSettings,
    LblDelayRows,
    LblRowLimit,
    ChkDryRunDefault,
    ChkCheckUpdates,
    TipCheckUpdates,
    ChkAutoPurge,
    TipAutoPurge,
    DlgAutoPurgeEnableTitle,
    LblLanguage,
    TipLanguage,
    NoteRecordDefaults,
    GrpRecordDefaults,
    TipFacilityLocked,
    PhNotLoggedIn,
    BtnRestoreRunDefaults,
    BtnRestoreRecordDefaults,
    MsgPrefsApplied,
    DlgDiscardTitle,
    MsgDiscardChanges,
    BtnDiscard,
    BtnKeepEditing,

    GuideTitle,
    LegalInfoTitle,
    TabTerms,
    TabPrivacy,
    TabSecurity,

    SponsorTitle,
    SponsorIntro,
    SponsorMomoCaption,
    SponsorMomoDetails,
    SponsorThanks,

    DlgSupportTitle,
    MsgSupportIntro,
    ChkSupportEvents,
    BtnExportSupport,

    AboutTitle,
    AboutDescription,
    AboutOpenPortal,

    BtnReloadMapping,
    BtnCopy,
}

/// Every [`TextKey`] variant — kept in lockstep for exhaustive VI/EN coverage tests.
#[cfg(test)]
pub const ALL_TEXT_KEYS: &[TextKey] = &[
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
    TextKey::GuiAlreadyRunning,
    TextKey::StepperLogin,
    TextKey::StepperFile,
    TextKey::StepperValidated,
    TextKey::StepperDryRun,
    TextKey::StepperCommit,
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
    TextKey::LiveModeSafetyPill,
    TextKey::MenuFile,
    TextKey::MenuOpenExcel,
    TextKey::MenuOpenRecent,
    TextKey::MenuRecentEmpty,
    TextKey::MenuOpenReportsRoot,
    TextKey::MenuPurgeReports,
    TextKey::MenuSettings,
    TextKey::MenuPreferences,
    TextKey::MenuHelp,
    TextKey::MenuUserGuide,
    TextKey::MenuSupportBundle,
    TextKey::MenuTerms,
    TextKey::MenuPrivacy,
    TextKey::MenuSecurity,
    TextKey::MenuSponsor,
    TextKey::MenuAbout,
    TextKey::MenuQuit,
    TextKey::FooterSponsor,
    TextKey::GroupData,
    TextKey::GroupRun,
    TextKey::GroupResults,
    TextKey::BtnChooseExcel,
    TextKey::LblNoFile,
    TextKey::BtnRecentFiles,
    TextKey::BtnTemplate,
    TextKey::BtnOpenMapping,
    TextKey::BtnValidate,
    TextKey::DropOverlayHint,
    TextKey::DropInvalidFile,
    TextKey::LblMode,
    TextKey::ModeCreate,
    TextKey::ModeUpdate,
    TextKey::ModeDelete,
    TextKey::LblDelay,
    TextKey::LblLimit,
    TextKey::ChkDryRun,
    TextKey::ChkRetryPending,
    TextKey::TipRetryPending,
    TextKey::BtnStartDryRun,
    TextKey::BtnStartCreateLive,
    TextKey::BtnStartUpdateLive,
    TextKey::BtnStartDeleteLive,
    TextKey::BtnStop,
    TextKey::BannerProductionCreate,
    TextKey::BannerProductionUpdate,
    TextKey::BannerProductionDelete,
    TextKey::TipMode,
    TextKey::TipDelay,
    TextKey::TipLimit,
    TextKey::TipDryRun,
    TextKey::TipChooseExcel,
    TextKey::TipValidate,
    TextKey::TipStop,
    TextKey::TipStartReady,
    TextKey::TipStartBusy,
    TextKey::TipStartNeedLogin,
    TextKey::TipStartNeedFile,
    TextKey::TipStartNeedBoth,
    TextKey::TipStartNeedFacility,
    TextKey::InlineFacilityMissing,
    TextKey::ColRow,
    TextKey::ColIdentifier,
    TextKey::ColStatus,
    TextKey::ColPatientId,
    TextKey::ColRecordId,
    TextKey::ColMessage,
    TextKey::CounterOk,
    TextKey::CounterSkipped,
    TextKey::CounterFailed,
    TextKey::CounterAborted,
    TextKey::CounterValid,
    TextKey::CounterWarns,
    TextKey::CounterInvalid,
    TextKey::PhFilter,
    TextKey::ChkProblemsOnly,
    TextKey::FilterAllStatuses,
    TextKey::TipStatusFilter,
    TextKey::BtnClearLog,
    TextKey::LogPlaceholder,
    TextKey::EmptyResults,
    TextKey::BtnExportCsv,
    TextKey::BtnOpenResults,
    TextKey::BtnOpenReport,
    TextKey::CtxCopyCell,
    TextKey::CtxCopyRow,
    TextKey::CtxCopyAll,
    TextKey::ValStatusInvalid,
    TextKey::ValStatusWarning,
    TextKey::MsgNoIssues,
    TextKey::LblAbortedToken,
    TextKey::LblAbortedServer,
    TextKey::LblCancelled,
    TextKey::LblError,
    TextKey::MsgTokenExpiredAbort,
    TextKey::MsgRateLimitedAbort,
    TextKey::MsgRunCancelled,
    TextKey::LogTokenLow,
    TextKey::LogTokenExpired,
    TextKey::DlgPurgeTitle,
    TextKey::MsgPurgeNone,
    TextKey::MsgPurgeDone,
    TextKey::MsgAutoPurgeDone,
    TextKey::DlgStillStopping,
    TextKey::MsgStillStopping,
    TextKey::DlgTemplateError,
    TextKey::DlgTemplateCreated,
    TextKey::DlgValidation,
    TextKey::DlgMappingError,
    TextKey::DlgRunFailed,
    TextKey::MsgUpdateNeedsRecordId,
    TextKey::MsgDeleteNeedsRecordId,
    TextKey::UpdateLink,
    TextKey::UpdateDownloadInstall,
    TextKey::UpdateDownloaded,
    TextKey::UpdateVerifyFailed,
    TextKey::UpdateDownloadFailed,
    TextKey::UpdateOpenInBrowser,
    TextKey::UpdateCancel,
    TextKey::UpdateInstallWinTitle,
    TextKey::UpdateInstallWinConfirm,
    TextKey::UpdateInstallMacHint,
    TextKey::DlgConfirmPushTitle,
    TextKey::MsgConfirmPushCreate,
    TextKey::MsgConfirmPushUpdate,
    TextKey::MsgConfirmPushDelete,
    TextKey::MsgNotValidatedWarn,
    TextKey::BtnConfirmPush,
    TextKey::BtnCancel,
    TextKey::BtnOk,
    TextKey::BtnApply,
    TextKey::BtnClose,
    TextKey::BtnYes,
    TextKey::BtnNo,
    TextKey::DlgPrefsTitle,
    TextKey::TabGeneral,
    TextKey::TabRecordDefaults,
    TextKey::GrpRunDefaults,
    TextKey::GrpAppSettings,
    TextKey::LblDelayRows,
    TextKey::LblRowLimit,
    TextKey::ChkDryRunDefault,
    TextKey::ChkCheckUpdates,
    TextKey::TipCheckUpdates,
    TextKey::ChkAutoPurge,
    TextKey::TipAutoPurge,
    TextKey::DlgAutoPurgeEnableTitle,
    TextKey::LblLanguage,
    TextKey::TipLanguage,
    TextKey::NoteRecordDefaults,
    TextKey::GrpRecordDefaults,
    TextKey::TipFacilityLocked,
    TextKey::PhNotLoggedIn,
    TextKey::BtnRestoreRunDefaults,
    TextKey::BtnRestoreRecordDefaults,
    TextKey::MsgPrefsApplied,
    TextKey::DlgDiscardTitle,
    TextKey::MsgDiscardChanges,
    TextKey::BtnDiscard,
    TextKey::BtnKeepEditing,
    TextKey::GuideTitle,
    TextKey::LegalInfoTitle,
    TextKey::TabTerms,
    TextKey::TabPrivacy,
    TextKey::TabSecurity,
    TextKey::SponsorTitle,
    TextKey::SponsorIntro,
    TextKey::SponsorMomoCaption,
    TextKey::SponsorMomoDetails,
    TextKey::SponsorThanks,
    TextKey::DlgSupportTitle,
    TextKey::MsgSupportIntro,
    TextKey::ChkSupportEvents,
    TextKey::BtnExportSupport,
    TextKey::AboutTitle,
    TextKey::AboutDescription,
    TextKey::AboutOpenPortal,
    TextKey::BtnReloadMapping,
    TextKey::BtnCopy,
];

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

        // Workspace shell & Safety Stepper
        (Language::Vi, TextKey::GuiAlreadyRunning) => {
            "HSSK Tools đang chạy. Vui lòng dùng cửa sổ đang mở."
        }
        (Language::En, TextKey::GuiAlreadyRunning) => {
            "HSSK Tools is already running. Please use the window that is already open."
        }

        (Language::Vi, TextKey::StepperLogin) => "Đăng nhập",
        (Language::En, TextKey::StepperLogin) => "Login",

        (Language::Vi, TextKey::StepperFile) => "File",
        (Language::En, TextKey::StepperFile) => "File",

        (Language::Vi, TextKey::StepperValidated) => "Đã kiểm tra",
        (Language::En, TextKey::StepperValidated) => "Validated",

        (Language::Vi, TextKey::StepperDryRun) => "Chạy thử",
        (Language::En, TextKey::StepperDryRun) => "Dry-run",

        (Language::Vi, TextKey::StepperCommit) => "Gửi thật",
        (Language::En, TextKey::StepperCommit) => "Commit",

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

        (Language::Vi, TextKey::DryRunSafetyPill) => "Chạy thử an toàn",
        (Language::En, TextKey::DryRunSafetyPill) => "Safe Dry-Run",

        (Language::Vi, TextKey::LiveModeSafetyPill) => "CHẾ ĐỘ GỬI THẬT",
        (Language::En, TextKey::LiveModeSafetyPill) => "LIVE PRODUCTION",

        // Menus & toolbar
        (Language::Vi, TextKey::MenuFile) => "Tệp",
        (Language::En, TextKey::MenuFile) => "File",

        (Language::Vi, TextKey::MenuOpenExcel) => "Chọn file Excel…",
        (Language::En, TextKey::MenuOpenExcel) => "Choose Excel…",

        (Language::Vi, TextKey::MenuOpenRecent) => "Mở gần đây",
        (Language::En, TextKey::MenuOpenRecent) => "Open recent",

        (Language::Vi, TextKey::MenuRecentEmpty) => "(chưa có file nào)",
        (Language::En, TextKey::MenuRecentEmpty) => "(no recent files)",

        (Language::Vi, TextKey::MenuOpenReportsRoot) => "Mở thư mục báo cáo (tất cả các lần chạy)",
        (Language::En, TextKey::MenuOpenReportsRoot) => "Open reports folder (all runs)",

        (Language::Vi, TextKey::MenuPurgeReports) => "Xoá báo cáo cũ…",
        (Language::En, TextKey::MenuPurgeReports) => "Purge old reports…",

        (Language::Vi, TextKey::MenuSettings) => "Cài đặt",
        (Language::En, TextKey::MenuSettings) => "Settings",

        (Language::Vi, TextKey::MenuPreferences) => "Cài đặt…",
        (Language::En, TextKey::MenuPreferences) => "Preferences…",

        (Language::Vi, TextKey::MenuHelp) => "Trợ giúp",
        (Language::En, TextKey::MenuHelp) => "Help",

        (Language::Vi, TextKey::MenuUserGuide) => "Hướng dẫn sử dụng",
        (Language::En, TextKey::MenuUserGuide) => "User Guide",

        (Language::Vi, TextKey::MenuSupportBundle) => "Xuất gói hỗ trợ…",
        (Language::En, TextKey::MenuSupportBundle) => "Export support bundle…",

        (Language::Vi, TextKey::MenuTerms) => "Điều khoản sử dụng",
        (Language::En, TextKey::MenuTerms) => "Terms of Use",

        (Language::Vi, TextKey::MenuPrivacy) => "Chính sách bảo mật",
        (Language::En, TextKey::MenuPrivacy) => "Privacy Policy",

        (Language::Vi, TextKey::MenuSecurity) => "Bảo mật",
        (Language::En, TextKey::MenuSecurity) => "Security",

        (Language::Vi, TextKey::MenuSponsor) => "Ủng hộ nhà phát triển…",
        (Language::En, TextKey::MenuSponsor) => "Support the Developer…",

        (Language::Vi, TextKey::MenuAbout) => "Về HSSK Tools",
        (Language::En, TextKey::MenuAbout) => "About HSSK Tools",

        (Language::Vi, TextKey::MenuQuit) => "Thoát HSSK Tools",
        (Language::En, TextKey::MenuQuit) => "Quit HSSK Tools",

        (Language::Vi, TextKey::FooterSponsor) => "Ủng hộ nhà phát triển",
        (Language::En, TextKey::FooterSponsor) => "Support the developer",

        // Data & Run control cards
        (Language::Vi, TextKey::GroupData) => "1 · Dữ liệu Excel",
        (Language::En, TextKey::GroupData) => "1 · Excel Data",

        (Language::Vi, TextKey::GroupRun) => "2 · Thiết lập & Chạy",
        (Language::En, TextKey::GroupRun) => "2 · Run Controls",

        (Language::Vi, TextKey::GroupResults) => "Kết quả",
        (Language::En, TextKey::GroupResults) => "Results",

        (Language::Vi, TextKey::BtnChooseExcel) => "Chọn file Excel…",
        (Language::En, TextKey::BtnChooseExcel) => "Choose Excel…",

        (Language::Vi, TextKey::LblNoFile) => "Chưa chọn file — kéo thả file .xlsx vào đây",
        (Language::En, TextKey::LblNoFile) => "No file selected — drag & drop an .xlsx here",

        (Language::Vi, TextKey::BtnRecentFiles) => "Gần đây",
        (Language::En, TextKey::BtnRecentFiles) => "Recent",

        (Language::Vi, TextKey::BtnTemplate) => "Mẫu Excel…",
        (Language::En, TextKey::BtnTemplate) => "Template…",

        (Language::Vi, TextKey::BtnOpenMapping) => "Mở file mapping",
        (Language::En, TextKey::BtnOpenMapping) => "Open mapping",

        (Language::Vi, TextKey::BtnValidate) => "Kiểm tra",
        (Language::En, TextKey::BtnValidate) => "Validate",

        (Language::Vi, TextKey::DropOverlayHint) => "Thả file Excel (.xlsx / .xlsm) để nạp",
        (Language::En, TextKey::DropOverlayHint) => "Drop an Excel file (.xlsx / .xlsm) to load",

        (Language::Vi, TextKey::DropInvalidFile) => {
            "Chỉ hỗ trợ file bảng tính Excel (.xlsx hoặc .xlsm)."
        }
        (Language::En, TextKey::DropInvalidFile) => {
            "Only Excel workbooks (.xlsx or .xlsm) are supported."
        }

        (Language::Vi, TextKey::LblMode) => "Chế độ:",
        (Language::En, TextKey::LblMode) => "Mode:",

        (Language::Vi, TextKey::ModeCreate) => "Tạo mới",
        (Language::En, TextKey::ModeCreate) => "Create",

        (Language::Vi, TextKey::ModeUpdate) => "Cập nhật",
        (Language::En, TextKey::ModeUpdate) => "Update",

        (Language::Vi, TextKey::ModeDelete) => "Xoá",
        (Language::En, TextKey::ModeDelete) => "Delete",

        (Language::Vi, TextKey::LblDelay) => "Độ trễ (s):",
        (Language::En, TextKey::LblDelay) => "Delay (s):",

        (Language::Vi, TextKey::LblLimit) => "Giới hạn (0 = tất cả):",
        (Language::En, TextKey::LblLimit) => "Limit (0 = all):",

        (Language::Vi, TextKey::ChkDryRun) => "Chạy thử (không gửi)",
        (Language::En, TextKey::ChkDryRun) => "Dry-run (don't send)",

        (Language::Vi, TextKey::ChkRetryPending) => "Gửi lại hàng chờ xác minh (--retry-pending)",
        (Language::En, TextKey::ChkRetryPending) => "Retry pending verification (--retry-pending)",

        (Language::Vi, TextKey::TipRetryPending) => {
            "Chỉ bật sau khi bạn đã kiểm tra trên website hososuckhoe.com.vn và chắc chắn các hồ sơ ở trạng thái 'Cần kiểm tra lại' chưa tồn tại — nếu đã tồn tại, gửi lại sẽ tạo trùng!"
        }
        (Language::En, TextKey::TipRetryPending) => {
            "Only enable after checking hososuckhoe.com.vn to confirm 'Needs verification' rows do not already exist — otherwise re-sending will create duplicates!"
        }

        (Language::Vi, TextKey::BtnStartDryRun) => "Bắt đầu chạy thử",
        (Language::En, TextKey::BtnStartDryRun) => "Start dry-run",

        (Language::Vi, TextKey::BtnStartCreateLive) => "⚠ ĐẨY DỮ LIỆU THẬT",
        (Language::En, TextKey::BtnStartCreateLive) => "⚠ PUSH live records",

        (Language::Vi, TextKey::BtnStartUpdateLive) => "⚠ CẬP NHẬT DỮ LIỆU THẬT",
        (Language::En, TextKey::BtnStartUpdateLive) => "⚠ UPDATE live records",

        (Language::Vi, TextKey::BtnStartDeleteLive) => "⚠ XOÁ HỒ SƠ THẬT",
        (Language::En, TextKey::BtnStartDeleteLive) => "⚠ DELETE live records",

        (Language::Vi, TextKey::BtnStop) => "Dừng",
        (Language::En, TextKey::BtnStop) => "Stop",

        (Language::Vi, TextKey::BannerProductionCreate) => {
            "⚠ PRODUCTION — đang gửi hồ sơ y tế THẬT lên hososuckhoe.com.vn"
        }
        (Language::En, TextKey::BannerProductionCreate) => {
            "⚠ PRODUCTION — this sends LIVE medical records to hososuckhoe.com.vn"
        }

        (Language::Vi, TextKey::BannerProductionUpdate) => {
            "⚠ PRODUCTION — đang CẬP NHẬT hồ sơ y tế THẬT trên hososuckhoe.com.vn"
        }
        (Language::En, TextKey::BannerProductionUpdate) => {
            "⚠ PRODUCTION — this UPDATES LIVE medical records on hososuckhoe.com.vn"
        }

        (Language::Vi, TextKey::BannerProductionDelete) => {
            "⚠ PRODUCTION — đang XOÁ VĨNH VIỄN hồ sơ y tế THẬT trên hososuckhoe.com.vn"
        }
        (Language::En, TextKey::BannerProductionDelete) => {
            "⚠ PRODUCTION — this PERMANENTLY DELETES LIVE medical records on hososuckhoe.com.vn"
        }

        (Language::Vi, TextKey::TipMode) => {
            "Tạo hồ sơ mới, Cập nhật hoặc Xoá hồ sơ có sẵn (Cập nhật/Xoá cần cột medicalRecordId)."
        }
        (Language::En, TextKey::TipMode) => {
            "Create new records, Update existing ones, or Delete existing ones (Update/Delete need a medicalRecordId column)."
        }

        (Language::Vi, TextKey::TipDelay) => {
            "Số giây chờ giữa các dòng (0.2–10.0s). Tăng lên nếu máy chủ giới hạn tốc độ."
        }
        (Language::En, TextKey::TipDelay) => {
            "Seconds to wait between rows (0.2–10.0s). Increase if the server rate-limits you."
        }

        (Language::Vi, TextKey::TipLimit) => {
            "Chỉ xử lý tối đa số dòng này (0 = tất cả). Tiện cho lần chạy thử nhanh."
        }
        (Language::En, TextKey::TipLimit) => {
            "Process at most this many rows (0 = all rows). Handy for a quick test run."
        }

        (Language::Vi, TextKey::TipDryRun) => {
            "Khi bật, không gửi gì cả — chỉ dựng và ghi dữ liệu để kiểm tra."
        }
        (Language::En, TextKey::TipDryRun) => {
            "When ticked, nothing is sent — payloads are built and written for inspection only."
        }

        (Language::Vi, TextKey::TipChooseExcel) => "Chọn file Excel cần tải lên.",
        (Language::En, TextKey::TipChooseExcel) => "Choose the Excel file to upload.",

        (Language::Vi, TextKey::TipValidate) => "Kiểm tra file ngoại tuyến — không gọi mạng.",
        (Language::En, TextKey::TipValidate) => "Check the file offline — no network calls.",

        (Language::Vi, TextKey::TipStop) => "Dừng sau dòng đang xử lý.",
        (Language::En, TextKey::TipStop) => "Stop after the row currently being processed.",

        (Language::Vi, TextKey::TipStartReady) => "Bắt đầu xử lý file đã chọn.",
        (Language::En, TextKey::TipStartReady) => "Start processing the selected file.",

        (Language::Vi, TextKey::TipStartBusy) => "Đang có một thao tác chạy.",
        (Language::En, TextKey::TipStartBusy) => "An operation is already running.",

        (Language::Vi, TextKey::TipStartNeedLogin) => "Đăng nhập trước để bật nút Bắt đầu.",
        (Language::En, TextKey::TipStartNeedLogin) => "Sign in first to enable Start.",

        (Language::Vi, TextKey::TipStartNeedFile) => "Chọn file Excel để bật nút Bắt đầu.",
        (Language::En, TextKey::TipStartNeedFile) => "Choose an Excel file to enable Start.",

        (Language::Vi, TextKey::TipStartNeedBoth) => {
            "Đăng nhập và chọn file Excel để bật nút Bắt đầu."
        }
        (Language::En, TextKey::TipStartNeedBoth) => {
            "Sign in and choose an Excel file to enable Start."
        }

        (Language::Vi, TextKey::TipStartNeedFacility) => {
            "Chưa có Mã cơ sở y tế (CSYT). Hãy bấm 'Thử tải hồ sơ' hoặc đặt healthfacilitiesId trong mapping.yaml."
        }
        (Language::En, TextKey::TipStartNeedFacility) => {
            "Missing Health Facility ID (CSYT). Click 'Retry Profile' or set healthfacilitiesId in mapping.yaml."
        }

        (Language::Vi, TextKey::InlineFacilityMissing) => {
            "Chưa xác định được Mã cơ sở y tế (CSYT) từ hồ sơ đăng nhập hoặc mapping.yaml. Hãy bấm 'Thử tải hồ sơ' trên thanh trên cùng hoặc mở file mapping để bổ sung healthfacilitiesId."
        }
        (Language::En, TextKey::InlineFacilityMissing) => {
            "Health Facility ID (CSYT) is missing from both your signed-in profile and mapping.yaml. Click 'Retry Profile' in the header or set healthfacilitiesId in mapping.yaml."
        }

        // Progress, counters, results table & filters
        (Language::Vi, TextKey::ColRow) => "Hàng",
        (Language::En, TextKey::ColRow) => "Row",

        (Language::Vi, TextKey::ColIdentifier) => "Mã định danh",
        (Language::En, TextKey::ColIdentifier) => "Identifier",

        (Language::Vi, TextKey::ColStatus) => "Trạng thái",
        (Language::En, TextKey::ColStatus) => "Status",

        (Language::Vi, TextKey::ColPatientId) => "Mã BN",
        (Language::En, TextKey::ColPatientId) => "PatientId",

        (Language::Vi, TextKey::ColRecordId) => "Mã hồ sơ",
        (Language::En, TextKey::ColRecordId) => "RecordId",

        (Language::Vi, TextKey::ColMessage) => "Ghi chú",
        (Language::En, TextKey::ColMessage) => "Message",

        (Language::Vi, TextKey::CounterOk) => "thành công",
        (Language::En, TextKey::CounterOk) => "ok",

        (Language::Vi, TextKey::CounterSkipped) => "bỏ qua",
        (Language::En, TextKey::CounterSkipped) => "skipped",

        (Language::Vi, TextKey::CounterFailed) => "lỗi",
        (Language::En, TextKey::CounterFailed) => "failed",

        (Language::Vi, TextKey::CounterAborted) => "dừng",
        (Language::En, TextKey::CounterAborted) => "aborted",

        (Language::Vi, TextKey::CounterValid) => "hợp lệ",
        (Language::En, TextKey::CounterValid) => "valid",

        (Language::Vi, TextKey::CounterWarns) => "cảnh báo",
        (Language::En, TextKey::CounterWarns) => "warnings",

        (Language::Vi, TextKey::CounterInvalid) => "không hợp lệ",
        (Language::En, TextKey::CounterInvalid) => "invalid",

        (Language::Vi, TextKey::PhFilter) => "Lọc dòng…",
        (Language::En, TextKey::PhFilter) => "Filter rows…",

        (Language::Vi, TextKey::ChkProblemsOnly) => "Chỉ dòng có vấn đề",
        (Language::En, TextKey::ChkProblemsOnly) => "Problems only",

        (Language::Vi, TextKey::FilterAllStatuses) => "Tất cả trạng thái",
        (Language::En, TextKey::FilterAllStatuses) => "All statuses",

        (Language::Vi, TextKey::TipStatusFilter) => "Chỉ hiện các dòng có trạng thái này.",
        (Language::En, TextKey::TipStatusFilter) => "Show only rows with this status.",

        (Language::Vi, TextKey::BtnClearLog) => "Xoá nhật ký",
        (Language::En, TextKey::BtnClearLog) => "Clear log",

        (Language::Vi, TextKey::LogPlaceholder) => "Nhật ký chạy…",
        (Language::En, TextKey::LogPlaceholder) => "Engine log…",

        (Language::Vi, TextKey::EmptyResults) => "Chọn file Excel rồi Kiểm tra, hoặc Chạy thử.",
        (Language::En, TextKey::EmptyResults) => {
            "Choose an Excel file and Validate, or Start a dry-run."
        }

        (Language::Vi, TextKey::BtnExportCsv) => "Xuất CSV…",
        (Language::En, TextKey::BtnExportCsv) => "Export CSV…",

        (Language::Vi, TextKey::BtnOpenResults) => "Mở bảng kết quả",
        (Language::En, TextKey::BtnOpenResults) => "Open results spreadsheet",

        (Language::Vi, TextKey::BtnOpenReport) => "Mở thư mục báo cáo",
        (Language::En, TextKey::BtnOpenReport) => "Open report folder",

        (Language::Vi, TextKey::CtxCopyCell) => "Sao chép ô",
        (Language::En, TextKey::CtxCopyCell) => "Copy cell",

        (Language::Vi, TextKey::CtxCopyRow) => "Sao chép dòng",
        (Language::En, TextKey::CtxCopyRow) => "Copy row",

        (Language::Vi, TextKey::CtxCopyAll) => "Sao chép tất cả đang hiện",
        (Language::En, TextKey::CtxCopyAll) => "Copy all visible",

        (Language::Vi, TextKey::ValStatusInvalid) => "Không hợp lệ",
        (Language::En, TextKey::ValStatusInvalid) => "INVALID",

        (Language::Vi, TextKey::ValStatusWarning) => "Cảnh báo",
        (Language::En, TextKey::ValStatusWarning) => "WARNING",

        (Language::Vi, TextKey::MsgNoIssues) => "Không có lỗi.",
        (Language::En, TextKey::MsgNoIssues) => "No issues found.",

        (Language::Vi, TextKey::LblAbortedToken) => "Đã dừng — token hết hạn.",
        (Language::En, TextKey::LblAbortedToken) => "Aborted — token expired.",

        (Language::Vi, TextKey::LblAbortedServer) => "Đã dừng — lỗi máy chủ.",
        (Language::En, TextKey::LblAbortedServer) => "Aborted — server error.",

        (Language::Vi, TextKey::LblCancelled) => "Đã hủy.",
        (Language::En, TextKey::LblCancelled) => "Cancelled.",

        (Language::Vi, TextKey::LblError) => "Lỗi.",
        (Language::En, TextKey::LblError) => "Error.",

        (Language::Vi, TextKey::MsgTokenExpiredAbort) => {
            "Token đăng nhập đã hết hạn. Hãy bấm 'Đăng nhập' / 'Đổi tài khoản', sau đó nhấn Bắt đầu lại — các hàng đã gửi sẽ được tự động bỏ qua."
        }
        (Language::En, TextKey::MsgTokenExpiredAbort) => {
            "Your login token expired. Sign in again, then press Start — already-sent rows will be skipped automatically."
        }

        (Language::Vi, TextKey::MsgRateLimitedAbort) => {
            "Máy chủ đang bận hoặc tạm thời không thể kết nối. Chờ vài phút và nhấn Bắt đầu lại — các hàng đã gửi sẽ được tự động bỏ qua."
        }
        (Language::En, TextKey::MsgRateLimitedAbort) => {
            "The server is busy or temporarily unreachable. Wait a few minutes and press Start again — already-sent rows will be skipped automatically."
        }

        (Language::Vi, TextKey::MsgRunCancelled) => "Đã hủy chạy.",
        (Language::En, TextKey::MsgRunCancelled) => "Run cancelled.",

        (Language::Vi, TextKey::LogTokenLow) => {
            "⚠ Token đăng nhập sắp hết hạn — đăng nhập lại nếu lô dữ liệu lớn."
        }
        (Language::En, TextKey::LogTokenLow) => {
            "⚠ Login token expires soon — sign in again if your batch is large."
        }

        (Language::Vi, TextKey::LogTokenExpired) => {
            "⛔ Token đăng nhập đã hết hạn — vui lòng đăng nhập lại."
        }
        (Language::En, TextKey::LogTokenExpired) => {
            "⛔ Login token expired — please sign in again."
        }

        // Maintenance, updates & close guard
        (Language::Vi, TextKey::DlgPurgeTitle) => "Xoá báo cáo cũ",
        (Language::En, TextKey::DlgPurgeTitle) => "Purge old reports",

        (Language::Vi, TextKey::MsgPurgeNone) => "Không có thư mục báo cáo nào cần xoá.",
        (Language::En, TextKey::MsgPurgeNone) => "No old report folders found to purge.",

        (Language::Vi, TextKey::MsgPurgeDone) => "Đã xoá thư mục báo cáo cũ.",
        (Language::En, TextKey::MsgPurgeDone) => "Deleted old report folder(s).",

        (Language::Vi, TextKey::MsgAutoPurgeDone) => "Đã xoá thư mục báo cáo cũ khi khởi động.",
        (Language::En, TextKey::MsgAutoPurgeDone) => "Removed old report folder(s) on launch.",

        (Language::Vi, TextKey::DlgStillStopping) => "Đang dừng thao tác",
        (Language::En, TextKey::DlgStillStopping) => "Operation still stopping",

        (Language::Vi, TextKey::MsgStillStopping) => "Thao tác đang dừng — vui lòng chờ một lát.",
        (Language::En, TextKey::MsgStillStopping) => {
            "An operation is still stopping — please wait a moment."
        }

        (Language::Vi, TextKey::DlgTemplateError) => "Lỗi tạo mẫu",
        (Language::En, TextKey::DlgTemplateError) => "Template error",

        (Language::Vi, TextKey::DlgTemplateCreated) => "Đã tạo mẫu Excel",
        (Language::En, TextKey::DlgTemplateCreated) => "Excel template created",

        (Language::Vi, TextKey::DlgValidation) => "Kiểm tra",
        (Language::En, TextKey::DlgValidation) => "Validation",

        (Language::Vi, TextKey::DlgMappingError) => "Lỗi mapping",
        (Language::En, TextKey::DlgMappingError) => "Mapping error",

        (Language::Vi, TextKey::DlgRunFailed) => "Chạy thất bại",
        (Language::En, TextKey::DlgRunFailed) => "Run failed",

        (Language::Vi, TextKey::MsgUpdateNeedsRecordId) => {
            "Chế độ cập nhật cần cột medicalRecordId (required: true) trong mapping.update.yaml."
        }
        (Language::En, TextKey::MsgUpdateNeedsRecordId) => {
            "Update mode requires a medicalRecordId column (required: true) in mapping.update.yaml."
        }

        (Language::Vi, TextKey::MsgDeleteNeedsRecordId) => {
            "Chế độ xoá cần cột medicalRecordId (required: true) trong mapping.update.yaml."
        }
        (Language::En, TextKey::MsgDeleteNeedsRecordId) => {
            "Delete mode requires a medicalRecordId column (required: true) in mapping.update.yaml."
        }

        (Language::Vi, TextKey::UpdateLink) => "Tải về",
        (Language::En, TextKey::UpdateLink) => "Download",

        (Language::Vi, TextKey::UpdateDownloadInstall) => "Tải về & Cài đặt",
        (Language::En, TextKey::UpdateDownloadInstall) => "Download & Install",

        (Language::Vi, TextKey::UpdateDownloaded) => "Đã tải và xác minh xong bản cập nhật.",
        (Language::En, TextKey::UpdateDownloaded) => "Update downloaded and verified.",

        (Language::Vi, TextKey::UpdateVerifyFailed) => {
            "Bản cập nhật tải về không xác minh được — hãy thử lại hoặc tải thủ công."
        }
        (Language::En, TextKey::UpdateVerifyFailed) => {
            "The downloaded update failed verification — try again, or download manually."
        }

        (Language::Vi, TextKey::UpdateDownloadFailed) => {
            "Không tải được bản cập nhật — hãy thử lại hoặc tải thủ công."
        }
        (Language::En, TextKey::UpdateDownloadFailed) => {
            "Couldn't download the update — try again, or download manually."
        }

        (Language::Vi, TextKey::UpdateOpenInBrowser) => "Mở trong trình duyệt",
        (Language::En, TextKey::UpdateOpenInBrowser) => "Open in browser",

        (Language::Vi, TextKey::UpdateCancel) => "Hủy tải",
        (Language::En, TextKey::UpdateCancel) => "Cancel download",

        (Language::Vi, TextKey::UpdateInstallWinTitle) => "Cài đặt bản cập nhật",
        (Language::En, TextKey::UpdateInstallWinTitle) => "Install update",

        (Language::Vi, TextKey::UpdateInstallWinConfirm) => {
            "Trình cài đặt sẽ mở và ứng dụng này sẽ đóng để hoàn tất cập nhật.\n\nTiếp tục?"
        }
        (Language::En, TextKey::UpdateInstallWinConfirm) => {
            "The installer will open and this app will close to finish updating.\n\nContinue?"
        }

        (Language::Vi, TextKey::UpdateInstallMacHint) => {
            "Kéo HSSK Tools vào thư mục Applications để thay bản cũ, rồi mở lại ứng dụng."
        }
        (Language::En, TextKey::UpdateInstallMacHint) => {
            "Drag HSSK Tools onto Applications to replace the old version, then reopen it."
        }

        // Dialogs
        (Language::Vi, TextKey::DlgConfirmPushTitle) => "Xác nhận đẩy dữ liệu THẬT",
        (Language::En, TextKey::DlgConfirmPushTitle) => "Confirm PRODUCTION push",

        (Language::Vi, TextKey::MsgConfirmPushCreate) => {
            "Thao tác này sẽ TẠO hồ sơ y tế THẬT trên hososuckhoe.com.vn.\n\nTiếp tục?"
        }
        (Language::En, TextKey::MsgConfirmPushCreate) => {
            "This will CREATE LIVE medical records on hososuckhoe.com.vn.\n\nProceed?"
        }

        (Language::Vi, TextKey::MsgConfirmPushUpdate) => {
            "Thao tác này sẽ CẬP NHẬT hồ sơ y tế THẬT trên hososuckhoe.com.vn.\n\nTiếp tục?"
        }
        (Language::En, TextKey::MsgConfirmPushUpdate) => {
            "This will UPDATE LIVE medical records on hososuckhoe.com.vn.\n\nProceed?"
        }

        (Language::Vi, TextKey::MsgConfirmPushDelete) => {
            "Thao tác này sẽ XOÁ VĨNH VIỄN hồ sơ y tế trên hososuckhoe.com.vn.\n\nTiếp tục?"
        }
        (Language::En, TextKey::MsgConfirmPushDelete) => {
            "This will PERMANENTLY DELETE medical records on hososuckhoe.com.vn.\n\nProceed?"
        }

        (Language::Vi, TextKey::MsgNotValidatedWarn) => "⚠ File này chưa được kiểm tra.\n\n",
        (Language::En, TextKey::MsgNotValidatedWarn) => {
            "⚠ This file has not been validated yet.\n\n"
        }

        (Language::Vi, TextKey::BtnConfirmPush) => "Xác nhận",
        (Language::En, TextKey::BtnConfirmPush) => "Confirm",

        (Language::Vi, TextKey::BtnCancel) => "Hủy",
        (Language::En, TextKey::BtnCancel) => "Cancel",

        (Language::Vi, TextKey::BtnOk) => "OK",
        (Language::En, TextKey::BtnOk) => "OK",

        (Language::Vi, TextKey::BtnApply) => "Áp dụng",
        (Language::En, TextKey::BtnApply) => "Apply",

        (Language::Vi, TextKey::BtnClose) => "Đóng",
        (Language::En, TextKey::BtnClose) => "Close",

        (Language::Vi, TextKey::BtnYes) => "Có",
        (Language::En, TextKey::BtnYes) => "Yes",

        (Language::Vi, TextKey::BtnNo) => "Không",
        (Language::En, TextKey::BtnNo) => "No",

        (Language::Vi, TextKey::DlgPrefsTitle) => "Cài đặt",
        (Language::En, TextKey::DlgPrefsTitle) => "Preferences",

        (Language::Vi, TextKey::TabGeneral) => "Chung",
        (Language::En, TextKey::TabGeneral) => "General",

        (Language::Vi, TextKey::TabRecordDefaults) => "Cài đặt hồ sơ",
        (Language::En, TextKey::TabRecordDefaults) => "Record defaults",

        (Language::Vi, TextKey::GrpRunDefaults) => "Cài đặt chạy mặc định (nạp khi khởi động)",
        (Language::En, TextKey::GrpRunDefaults) => "Default run settings (loaded at startup)",

        (Language::Vi, TextKey::GrpAppSettings) => "Ứng dụng",
        (Language::En, TextKey::GrpAppSettings) => "Application",

        (Language::Vi, TextKey::LblDelayRows) => "Độ trễ giữa các hàng (s):",
        (Language::En, TextKey::LblDelayRows) => "Delay between rows (s):",

        (Language::Vi, TextKey::LblRowLimit) => "Giới hạn hàng (0 = tất cả):",
        (Language::En, TextKey::LblRowLimit) => "Row limit (0 = all):",

        (Language::Vi, TextKey::ChkDryRunDefault) => "Chạy thử mặc định (không gửi)",
        (Language::En, TextKey::ChkDryRunDefault) => "Dry-run by default (don't send)",

        (Language::Vi, TextKey::ChkCheckUpdates) => "Kiểm tra phiên bản mới khi khởi động",
        (Language::En, TextKey::ChkCheckUpdates) => "Check for new versions at startup",

        (Language::Vi, TextKey::TipCheckUpdates) => {
            "Âm thầm hỏi GitHub về bản phát hành mới nhất mỗi lần mở. Tải về và cài đặt luôn cần bạn bấm để bắt đầu."
        }
        (Language::En, TextKey::TipCheckUpdates) => {
            "Quietly checks GitHub for the latest release once per launch. Downloading and installing always needs your click."
        }

        (Language::Vi, TextKey::ChkAutoPurge) => {
            "Xoá báo cáo cũ hơn thời hạn lưu trữ khi khởi động"
        }
        (Language::En, TextKey::ChkAutoPurge) => {
            "Delete reports older than the retention window on launch"
        }

        (Language::Vi, TextKey::TipAutoPurge) => {
            "Khi bật, mỗi lần khởi động sẽ xoá vĩnh viễn các thư mục báo cáo cũ hơn thời hạn lưu trữ (mặc định 90 ngày). Mặc định tắt."
        }
        (Language::En, TextKey::TipAutoPurge) => {
            "When on, each launch permanently deletes run-report folders older than the retention window (default 90 days). Off by default."
        }

        (Language::Vi, TextKey::DlgAutoPurgeEnableTitle) => "Bật tự động dọn dẹp?",
        (Language::En, TextKey::DlgAutoPurgeEnableTitle) => "Enable automatic cleanup?",

        (Language::Vi, TextKey::LblLanguage) => "Ngôn ngữ:",
        (Language::En, TextKey::LblLanguage) => "Language:",

        (Language::Vi, TextKey::TipLanguage) => {
            "Đổi ngôn ngữ giao diện ngay khi bấm Áp dụng hoặc OK."
        }
        (Language::En, TextKey::TipLanguage) => {
            "Changes the interface language immediately when you press Apply or OK."
        }

        (Language::Vi, TextKey::NoteRecordDefaults) => {
            "Các giá trị này được gán vào mỗi hồ sơ tải lên khi cột Excel tương ứng bị trống hoặc thiếu. Giá trị từng hàng trong Excel luôn được ưu tiên."
        }
        (Language::En, TextKey::NoteRecordDefaults) => {
            "These values are stamped on every uploaded record when the matching Excel column is blank or absent. Per-row Excel values always take precedence."
        }

        (Language::Vi, TextKey::GrpRecordDefaults) => "Giá trị mặc định của hồ sơ",
        (Language::En, TextKey::GrpRecordDefaults) => "medicalRecordInfo defaults",

        (Language::Vi, TextKey::TipFacilityLocked) => {
            "Gắn theo tài khoản đang đăng nhập — không thể sửa tại đây."
        }
        (Language::En, TextKey::TipFacilityLocked) => {
            "Locked to the logged-in account — it cannot be edited here."
        }

        (Language::Vi, TextKey::PhNotLoggedIn) => "(chưa đăng nhập)",
        (Language::En, TextKey::PhNotLoggedIn) => "(not logged in)",

        (Language::Vi, TextKey::BtnRestoreRunDefaults) => "Khôi phục cài đặt chạy",
        (Language::En, TextKey::BtnRestoreRunDefaults) => "Reset run settings",

        (Language::Vi, TextKey::BtnRestoreRecordDefaults) => "Khôi phục cài đặt hồ sơ",
        (Language::En, TextKey::BtnRestoreRecordDefaults) => "Reset record defaults",

        (Language::Vi, TextKey::MsgPrefsApplied) => "Đã lưu cài đặt.",
        (Language::En, TextKey::MsgPrefsApplied) => "Settings saved.",

        (Language::Vi, TextKey::DlgDiscardTitle) => "Thay đổi chưa lưu",
        (Language::En, TextKey::DlgDiscardTitle) => "Unsaved changes",

        (Language::Vi, TextKey::MsgDiscardChanges) => {
            "Bạn có thay đổi chưa lưu trong Cài đặt.\nBỏ các thay đổi này?"
        }
        (Language::En, TextKey::MsgDiscardChanges) => {
            "You have unsaved changes in Settings.\nDiscard them?"
        }

        (Language::Vi, TextKey::BtnDiscard) => "Bỏ thay đổi",
        (Language::En, TextKey::BtnDiscard) => "Discard changes",

        (Language::Vi, TextKey::BtnKeepEditing) => "Tiếp tục chỉnh sửa",
        (Language::En, TextKey::BtnKeepEditing) => "Keep editing",

        (Language::Vi, TextKey::GuideTitle) => "HSSK Tools — Hướng dẫn sử dụng",
        (Language::En, TextKey::GuideTitle) => "HSSK Tools — User Guide",

        (Language::Vi, TextKey::LegalInfoTitle) => "HSSK Tools — Pháp lý & Bảo mật",
        (Language::En, TextKey::LegalInfoTitle) => "HSSK Tools — Legal & Security",

        (Language::Vi, TextKey::TabTerms) => "Điều khoản sử dụng",
        (Language::En, TextKey::TabTerms) => "Terms of Use",

        (Language::Vi, TextKey::TabPrivacy) => "Chính sách bảo mật",
        (Language::En, TextKey::TabPrivacy) => "Privacy Policy",

        (Language::Vi, TextKey::TabSecurity) => "Bảo mật",
        (Language::En, TextKey::TabSecurity) => "Security",

        (Language::Vi, TextKey::SponsorTitle) => "Ủng hộ HSSK Tools",
        (Language::En, TextKey::SponsorTitle) => "Support HSSK Tools",

        (Language::Vi, TextKey::SponsorIntro) => {
            "Nếu HSSK Tools giúp ích cho bạn, một chút ủng hộ sẽ giúp duy trì và phát triển ứng dụng miễn phí."
        }
        (Language::En, TextKey::SponsorIntro) => {
            "If HSSK Tools saves you time, a small donation keeps it maintained and free."
        }

        (Language::Vi, TextKey::SponsorMomoCaption) => "Ví MoMo",
        (Language::En, TextKey::SponsorMomoCaption) => "MoMo wallet",

        (Language::Vi, TextKey::SponsorMomoDetails) => "(quét mã QR bằng ứng dụng MoMo)",
        (Language::En, TextKey::SponsorMomoDetails) => "(scan QR with the MoMo app)",

        (Language::Vi, TextKey::SponsorThanks) => "Cảm ơn bạn đã ủng hộ!",
        (Language::En, TextKey::SponsorThanks) => "Thank you for your support!",

        (Language::Vi, TextKey::DlgSupportTitle) => "Xuất gói hỗ trợ",
        (Language::En, TextKey::DlgSupportTitle) => "Export support bundle",

        (Language::Vi, TextKey::MsgSupportIntro) => {
            "Tạo tệp zip gồm nhật ký ứng dụng (đã che bí mật), cấu hình ánh xạ và thông tin phiên bản để gửi cho bộ phận hỗ trợ. Mã đăng nhập và hồ sơ đã lưu sẽ không bao giờ được đưa vào."
        }
        (Language::En, TextKey::MsgSupportIntro) => {
            "Creates a zip with redacted app logs, your mapping, and version info to send to support. Your saved login token and profile are never included."
        }

        (Language::Vi, TextKey::ChkSupportEvents) => {
            "Kèm nhật ký sự kiện của lần chạy gần nhất (có thể chứa mã bệnh nhân)"
        }
        (Language::En, TextKey::ChkSupportEvents) => {
            "Include latest run's event log (may contain patient identifiers)"
        }

        (Language::Vi, TextKey::BtnExportSupport) => "Lưu gói hỗ trợ…",
        (Language::En, TextKey::BtnExportSupport) => "Save Support Bundle…",

        (Language::Vi, TextKey::AboutTitle) => "Về HSSK Tools",
        (Language::En, TextKey::AboutTitle) => "About HSSK Tools",

        (Language::Vi, TextKey::AboutDescription) => {
            "Đẩy hàng loạt dữ liệu khám sức khoẻ từ Excel lên cổng Hồ sơ sức khoẻ quốc gia."
        }
        (Language::En, TextKey::AboutDescription) => {
            "Bulk-pushes health-checkup records from Excel into the national HSSK portal."
        }

        (Language::Vi, TextKey::AboutOpenPortal) => "Mở hososuckhoe.com.vn",
        (Language::En, TextKey::AboutOpenPortal) => "Open hososuckhoe.com.vn",

        (Language::Vi, TextKey::BtnReloadMapping) => "Tải lại mapping",
        (Language::En, TextKey::BtnReloadMapping) => "Reload mapping",

        (Language::Vi, TextKey::BtnCopy) => "Sao chép",
        (Language::En, TextKey::BtnCopy) => "Copy",
    }
}

/// Translated label for a `defaults.medicalRecordInfo` key (falling back to the raw key).
pub fn record_field_label(key: &str, lang: Language) -> String {
    let translated = match (lang, key) {
        (Language::Vi, "normal_desc_value") => Some("Mô tả bình thường"),
        (Language::En, "normal_desc_value") => Some("Normal description"),
        (Language::Vi, "doctorName") => Some("Bác sĩ (mặc định)"),
        (Language::En, "doctorName") => Some("Doctor (default)"),
        (Language::Vi, "healthfacilitiesId") => Some("Mã cơ sở y tế"),
        (Language::En, "healthfacilitiesId") => Some("Health facility ID"),
        (Language::Vi, "typeOfExamination") => Some("Mã hình thức khám"),
        (Language::En, "typeOfExamination") => Some("Examination type code"),
        (Language::Vi, "reasonCode") => Some("Mã đối tượng khám"),
        (Language::En, "reasonCode") => Some("Examinee category code"),
        (Language::Vi, "reasonsMedicalexamination") => Some("Lý do khám"),
        (Language::En, "reasonsMedicalexamination") => Some("Reason for examination"),
        (Language::Vi, "symptoms") => Some("Bệnh sử mặc định"),
        (Language::En, "symptoms") => Some("Default medical history"),
        (Language::Vi, "treatmentDayNumber") => Some("Số ngày điều trị"),
        (Language::En, "treatmentDayNumber") => Some("Treatment days"),
        (Language::Vi, "diagnosesDischarge") => Some("Kết luận mặc định"),
        (Language::En, "diagnosesDischarge") => Some("Default conclusion"),
        (Language::Vi, "diagnosesDischargeList") => {
            Some("Danh sách bệnh kèm (cách nhau bởi dấu phẩy)")
        }
        (Language::En, "diagnosesDischargeList") => Some("Comorbidities list (comma-separated)"),
        (Language::Vi, "noteDisease") => Some("Bệnh theo dõi mặc định"),
        (Language::En, "noteDisease") => Some("Default monitored condition"),
        (Language::Vi, "treatmentDirection") => Some("Tư vấn điều trị mặc định"),
        (Language::En, "treatmentDirection") => Some("Default treatment advice"),
        (Language::Vi, "treatmentResultId") => Some("Mã kết quả khám"),
        (Language::En, "treatmentResultId") => Some("Examination result code"),
        (Language::Vi, "dischargeStatusId") => Some("Mã tình trạng ra viện"),
        (Language::En, "dischargeStatusId") => Some("Discharge status code"),
        _ => None,
    };
    translated
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| key.to_string())
}

/// Format dynamic progress status line (`Starting…` / `Row X of Y  ~Xm Ys left` / `All X rows processed`).
pub fn format_progress_status(
    lang: Language,
    done: usize,
    total: usize,
    elapsed_secs: f64,
) -> String {
    if done == 0 {
        return match lang {
            Language::Vi => format!("Đang bắt đầu… ({total} hàng)"),
            Language::En => format!("Starting… ({total} rows)"),
        };
    }
    if done >= total {
        return match lang {
            Language::Vi => format!("Đã xử lý {total} hàng"),
            Language::En => format!("All {total} rows processed"),
        };
    }
    if elapsed_secs > 0.0 {
        let rem = ((elapsed_secs / done as f64) * (total - done) as f64).max(0.0) as u64;
        let eta = if rem >= 60 {
            let m = rem / 60;
            let s = rem % 60;
            match lang {
                Language::Vi => format!("còn ~{m}m {s}s"),
                Language::En => format!("~{m}m {s}s left"),
            }
        } else {
            match lang {
                Language::Vi => format!("còn ~{rem}s"),
                Language::En => format!("~{rem}s left"),
            }
        };
        match lang {
            Language::Vi => format!("Hàng {done}/{total}  {eta}"),
            Language::En => format!("Row {done} of {total}  {eta}"),
        }
    } else {
        match lang {
            Language::Vi => format!("Hàng {done}/{total}"),
            Language::En => format!("Row {done} of {total}"),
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
        for &key in ALL_TEXT_KEYS {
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
