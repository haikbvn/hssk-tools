use crate::i18n::keys::TextKey;

pub fn tr_en(key: TextKey) -> &'static str {
    match key {
        TextKey::AppTitle => "Nexa",
        TextKey::AppSubtitle => "Modular Desktop Toolkit",
        TextKey::LangSwitchLabel => "VI",

        // Terms
        TextKey::TermsTitle => "Terms of Use & Operational Safety",
        TextKey::TermsSubtitle => {
            "Please review these safety and privacy terms before working with your data."
        }
        TextKey::TermsTabResponsibility => "Responsibility",
        TextKey::TermsTabPrivacy => "Privacy",
        TextKey::TermsTabSecurity => "Security",
        TextKey::TermsBodyResponsibility => {
            "1. Nexa is a modular desktop toolkit supporting both local offline utilities and batch portal integrations.\n\n\
             2. Portal batch tools default to DRY-RUN mode — no live remote mutations occur unless you explicitly switch off Dry-run and confirm.\n\n\
             3. Operators are solely responsible for verifying dry-run reports, identifiers, and active account scope before committing live changes."
        }
        TextKey::TermsBodyPrivacy => {
            "1. Offline utilities run completely locally; portal tools communicate directly over HTTPS with their declared endpoints.\n\n\
             2. Local spreadsheets, files, credentials, and tokens are never transmitted to any intermediary server or third-party telemetry.\n\n\
             3. Passwords and OTP codes are held only briefly in zeroized memory during sign-in and are never written to disk or logs."
        }
        TextKey::TermsBodySecurity => {
            "1. Per-provider session secrets are stored in Apple Keychain (macOS) or Windows Credential Manager (with owner-only 0600 file fallback).\n\n\
             2. Unexpected HTTP redirects during authentication are automatically rejected, and local log files redact all tokens, passwords, and OTPs.\n\n\
             3. The local state database (nexa.db) never stores passwords or tokens; you can switch accounts or sign out at any time."
        }
        TextKey::TermsAccept => "Accept & continue",
        TextKey::TermsDecline => "Decline & exit",

        // Login
        TextKey::LoginTitle => "Sign in to HSSK Portal",
        TextKey::LoginSubtitle => {
            "Direct two-step portal authentication via API and SMS verification."
        }
        TextKey::StepCredentials => "1. Credentials",
        TextKey::StepOtp => "2. Verification",
        TextKey::UsernameLabel => "Username",
        TextKey::UsernamePlaceholder => "e.g. admin_20045_hssk",
        TextKey::PasswordLabel => "Password",
        TextKey::PasswordPlaceholder => "Enter portal password",
        TextKey::SignInCta => "Continue & send OTP",
        TextKey::SigningInCta => "Verifying credentials…",
        TextKey::OtpTitle => "Enter verification code",
        TextKey::OtpSentHintPrefix => "Verification code sent to:",
        TextKey::OtpLabel => "OTP code (leading zeros preserved)",
        TextKey::OtpPlaceholder => "6-digit verification code",
        TextKey::OtpHint => "Press Enter to verify or Esc to go back.",
        TextKey::VerifyOtpCta => "Verify & sign in",
        TextKey::VerifyingOtpCta => "Verifying OTP…",
        TextKey::BackCta => "Back",
        TextKey::ResendOtpCta => "Resend OTP",
        TextKey::ContinueOfflineCta => "Continue offline (Validate / Template)",
        TextKey::CancelSwitchCta => "Cancel & return to session",
        TextKey::AuthErrTitle => "Sign-in did not complete",
        TextKey::HsskSignInCta => "Sign in to HSSK…",
        TextKey::HsskLoginDialogTitle => "Sign in to HSSK Portal",
        TextKey::HsskSwitchAccountDialogTitle => "Switch HSSK account",

        // Grouped Navigation Rail & Tool Categories
        TextKey::NavGroupClinical => "Clinical Workflows",
        TextKey::NavGroupTools => "Tools",
        TextKey::NavCategoryPortalIntegrations => "Portal Integrations",
        TextKey::NavCategoryLocalUtilities => "Local Utilities",
        TextKey::NavCategoryDataAndReports => "Data & Reports",
        TextKey::NavCategoryPinned => "Pinned",
        TextKey::NavToolManager => "Manage Tools",
        TextKey::NavHistory => "Run History",
        TextKey::NavSettings => "Settings",

        // Tool Manager placeholder
        TextKey::ToolManagerPlaceholderTitle => "Manage Tools",
        TextKey::ToolManagerPlaceholderDesc => {
            "Enabling, pinning, reordering, and resetting tools will be wired in the Tool Manager view."
        }

        // Workspace header & safety stepper
        TextKey::GuiAlreadyRunning => {
            "Nexa is already running. Please use the window that is already open."
        }
        TextKey::StepperLogin => "Login",
        TextKey::StepperFile => "File",
        TextKey::StepperValidated => "Validated",
        TextKey::StepperDryRun => "Dry-run",
        TextKey::StepperCommit => "Commit",
        TextKey::SessionOnline => "Authenticated",
        TextKey::SessionOffline => "Offline Mode",
        TextKey::SessionExpiring => "Expiring Soon",
        TextKey::SessionExpired => "Session Expired",
        TextKey::ProfileUnavailableBadge => "Facility profile unavailable",
        TextKey::RetryProfileCta => "Retry profile",
        TextKey::SwitchAccountCta => "Switch account…",
        TextKey::SignOutCta => "Sign out",
        TextKey::SignInHeaderCta => "Sign in",
        TextKey::DryRunSafetyPill => "Safe Dry-Run",
        TextKey::LiveModeSafetyPill => "Live mode",

        // Menus & toolbar
        TextKey::MenuFile => "File",
        TextKey::MenuOpenFile => "Open File…",
        TextKey::MenuOpenExcel => "Choose Excel…",
        TextKey::MenuOpenRecent => "Open recent",
        TextKey::MenuRecentEmpty => "(no recent files)",
        TextKey::MenuOpenReportsRoot => "Open reports folder (all runs)",
        TextKey::MenuPurgeReports => "Purge old reports…",
        TextKey::MenuSettings => "Settings",
        TextKey::MenuPreferences => "Preferences…",
        TextKey::MenuHelp => "Help",
        TextKey::MenuUserGuide => "User Guide",
        TextKey::MenuSupportBundle => "Export support bundle…",
        TextKey::MenuTerms => "Terms of Use",
        TextKey::MenuPrivacy => "Privacy Policy",
        TextKey::MenuSecurity => "Security",
        TextKey::MenuSponsor => "Support the Developer…",
        TextKey::MenuAbout => "About Nexa",
        TextKey::MenuCheckForUpdates => "Check for Updates…",
        TextKey::MenuQuit => "Quit Nexa",
        TextKey::FooterSponsor => "Support the developer…",

        // Data & Run control cards
        TextKey::GroupData => "1 · Excel Data",
        TextKey::GroupRun => "2 · Run Controls",
        TextKey::BtnChooseExcel => "Choose Excel…",
        TextKey::LblNoFile => "No file selected — drag & drop an .xlsx here",
        TextKey::DropZonePrompt => {
            "Drag & drop an Excel workbook (.xlsx / .xlsm) here or click Choose Excel"
        }
        TextKey::BtnRecentFiles => "Recent",
        TextKey::BtnTemplate => "Template…",
        TextKey::BtnOpenMapping => "Open mapping",
        TextKey::BtnValidate => "Validate",
        TextKey::BtnAutofillRecordId => "Autofill Record IDs",
        TextKey::TipAutofillRecordId => {
            "Offline-match against past Create runs to fill blank medicalRecordId cells into a new workbook copy."
        }
        TextKey::MsgAutofillSummary => "Offline Record ID autofill complete",
        TextKey::MsgAutofillOnlineSummary => "Record ID autofill complete (offline & online)",
        TextKey::LblAutofillMatched => "Matched",
        TextKey::LblAutofillOfflineTag => "offline",
        TextKey::LblAutofillOnlineTag => "online",
        TextKey::LblAutofillAlreadyFilled => "Already filled",
        TextKey::LblAutofillUnmatched => "Unmatched",
        TextKey::BtnAutofillOnline => "Look up online",
        TextKey::TipAutofillOnline => {
            "Look up record IDs on the HSSK portal for rows not matched locally."
        }
        TextKey::BtnOpenAutofilled => "Open autofilled file",
        TextKey::DropInvalidFile => "Only Excel workbooks (.xlsx or .xlsm) are supported.",
        TextKey::LblMode => "Mode:",
        TextKey::ModeCreate => "Create",
        TextKey::ModeUpdate => "Update",
        TextKey::ModeDelete => "Delete",
        TextKey::LblDelay => "Delay (s):",
        TextKey::LblLimit => "Limit (0 = all):",
        TextKey::ChkDryRun => "Dry-run (don't send)",
        TextKey::ChkRetryPending => "Retry pending verification",
        TextKey::TipRetryPending => {
            "Only enable after checking hososuckhoe.com.vn to confirm 'Needs verification' rows do not already exist — otherwise re-sending will create duplicates!"
        }
        TextKey::BtnStartDryRun => "Start dry-run",
        TextKey::BtnStartCreateLive => "Push live records",
        TextKey::BtnStartUpdateLive => "Update live records",
        TextKey::BtnStartDeleteLive => "Delete live records",
        TextKey::BtnStop => "Stop",
        TextKey::BtnReviewPending => "Review pending…",
        TextKey::PendingReviewButton => "Review pending ({count})…",
        TextKey::PendingReviewTitle => "Review pending creates",
        TextKey::PendingReviewSummary => "{count} pending · {module}",
        TextKey::PendingReviewBanner => {
            "{count} creates are pending verification. Review them before retrying."
        }
        TextKey::PendingReviewAdvisory => {
            "Checking the portal is read-only. Confirm a decision to update the local ledger."
        }
        TextKey::PendingReviewRetryCaution => {
            "Portal records may take time to appear. Verify the facility and the record before allowing a retry."
        }
        TextKey::BtnCheckPortalReadOnly => "Check portal (read-only)",
        TextKey::BtnApplyConfirmed => "Apply to portal-confirmed ({count})…",
        TextKey::PendingBtnMarkDone => "Mark done",
        TextKey::PendingBtnAllowRetry => "Allow retry",
        TextKey::PendingConfirmDoneTitle => "Mark this entry done?",
        TextKey::PendingConfirmClearTitle => "Allow this entry to be retried?",
        TextKey::PendingConfirmBulkTitle => "Apply portal-check results?",
        TextKey::PendingConfirmDoneBody => "Future runs will skip this entry.",
        TextKey::PendingConfirmClearBody => "A later live run can try this create again.",
        TextKey::PendingConfirmBulkBody => "{done} to mark done · {retry} to allow retry",
        TextKey::PendingApplyConfirm => "Apply decisions",
        TextKey::PendingRecordIdLabel => "Record ID (optional)",
        TextKey::PendingRecordIdOptionalNote => {
            "Leave this blank to look up the record ID later with online autofill."
        }
        TextKey::PendingStatusUnchecked => "Unchecked",
        TextKey::PendingStatusFound => "One match",
        TextKey::PendingStatusNotFound => "No match found",
        TextKey::PendingStatusPatientNotFound => "Patient not found",
        TextKey::PendingStatusAmbiguous => "Needs manual review",
        TextKey::PendingStatusError => "Check failed",
        TextKey::PendingEmpty => "No pending creates for this workflow.",
        TextKey::PendingLoading => "Reading pending entries…",
        TextKey::PendingLoadError => "Could not read pending entries. Try again.",
        TextKey::PendingReloadList => "Reload pending entries",
        TextKey::PendingPortalChecking => "Checking pending entries on the portal…",
        TextKey::PendingPortalStopped => "Portal check stopped. Completed results are shown below.",
        TextKey::PendingPortalAuthExpired => {
            "Your session expired. Sign in to check the portal again."
        }
        TextKey::PendingPortalRateLimited => {
            "The portal is temporarily unavailable. Try again later."
        }
        TextKey::PendingPortalError => "Could not check the portal. Try again.",
        TextKey::PendingPortalOffline => "Sign in to check the portal.",
        TextKey::PendingApplyBusy => "Updating the local ledger…",
        TextKey::PendingApplyReport => "{applied} updated · {stale} changed since review",
        TextKey::PendingApplyFailed => {
            "Some decisions could not be applied. Review the remaining entries."
        }
        TextKey::PendingLockBusy => {
            "Another HSSK operation is running. Try again when it finishes."
        }
        TextKey::PendingInvalidRecordId => "Record ID cannot contain control characters.",
        TextKey::ConfirmPendingRetryCount => {
            "Retry pending verification is enabled. This workflow has {count} pending entries. Use Review pending to verify them on the portal before retrying."
        }
        TextKey::BannerProductionCreate => {
            "Live mode — this will CREATE medical records on hososuckhoe.com.vn"
        }
        TextKey::BannerProductionUpdate => {
            "Live mode — this will UPDATE medical records on hososuckhoe.com.vn"
        }
        TextKey::BannerProductionDelete => {
            "Live mode — this will PERMANENTLY DELETE medical records on hososuckhoe.com.vn"
        }
        TextKey::TipMode => {
            "Create new records, Update existing ones, or Delete existing ones (Update/Delete need a Record ID column)."
        }
        TextKey::TipDelay => {
            "Seconds to wait between rows (0.2–10.0s). Increase if the server rate-limits you."
        }
        TextKey::TipLimit => {
            "Process at most this many rows (0 = all rows). Handy for a quick test run."
        }
        TextKey::TipDryRun => {
            "When ticked, nothing is sent — payloads are built and written for inspection only."
        }
        TextKey::TipChooseExcel => "Choose the Excel file to upload.",
        TextKey::TipValidate => "Check the file offline — no network calls.",
        TextKey::TipStop => "Stop after the row currently being processed.",
        TextKey::TipStartReady => "Start processing the selected file.",
        TextKey::TipStartBusy => "An operation is already running.",
        TextKey::TipStartNeedLogin => "Sign in first to enable Start.",
        TextKey::TipStartNeedFile => "Choose an Excel file to enable Start.",
        TextKey::TipStartNeedBoth => "Sign in and choose an Excel file to enable Start.",
        TextKey::TipStartNeedFacility => {
            "Missing Health Facility ID (CSYT). Click 'Retry profile' or set healthfacilitiesId in mapping.yaml."
        }
        TextKey::TipStartNeedAccountFacility => {
            "Signed-in account Health Facility ID (CSYT) is required before live submission to verify Column DC. Click 'Retry profile'."
        }
        TextKey::TipStartInvalidLimit => {
            "Invalid row limit (enter an integer from 0 to 1,000,000, 0 = all rows)."
        }
        TextKey::InlineFacilityMissing => {
            "Health Facility ID (CSYT) is missing from both your signed-in profile and mapping.yaml. Click 'Retry profile' in the account menu or set healthfacilitiesId in mapping.yaml."
        }
        TextKey::InlineAccountFacilityMissing => {
            "Signed-in account Health Facility ID (CSYT) is required before live submission to verify Column DC. Click 'Retry profile' in the account menu."
        }

        // Progress, counters, results table & filters
        TextKey::ColRow => "Row",
        TextKey::ColIdentifier => "Identifier",
        TextKey::ColStatus => "Status",
        TextKey::ColPatientId => "PatientId",
        TextKey::ColRecordId => "RecordId",
        TextKey::ColMessage => "Message",
        TextKey::CounterOk => "ok",
        TextKey::CounterSkipped => "skipped",
        TextKey::CounterFailed => "failed",
        TextKey::CounterAborted => "aborted",
        TextKey::CounterValid => "valid",
        TextKey::CounterWarns => "warnings",
        TextKey::CounterInvalid => "invalid",
        TextKey::PhFilter => "Filter rows…",
        TextKey::ChkProblemsOnly => "Problems only",
        TextKey::FilterAllStatuses => "All statuses",
        TextKey::TipStatusFilter => "Show only rows with this status.",
        TextKey::BtnClearLog => "Clear log",
        TextKey::LogPlaceholder => "Engine log…",
        TextKey::EmptyResults => "Choose an Excel file and Validate, or Start a dry-run.",
        TextKey::BtnExportCsv => "Export CSV…",
        TextKey::BtnOpenResults => "Open results spreadsheet",
        TextKey::BtnOpenFailedRows => "Open failed rows",
        TextKey::TipOpenFailedRows => {
            "Open failed_rows.xlsx containing only failed rows and diagnostic reasons."
        }
        TextKey::BtnOpenReport => "Open report folder",
        TextKey::CtxCopyCell => "Copy cell",
        TextKey::CtxCopyRow => "Copy row",
        TextKey::CtxCopyAll => "Copy all visible",
        TextKey::ValStatusInvalid => "Invalid",
        TextKey::ValStatusWarning => "Warning",
        TextKey::MsgNoIssues => "No issues found.",
        TextKey::LblAbortedToken => "Aborted — token expired.",
        TextKey::LblAbortedServer => "Aborted — server error.",
        TextKey::LblCancelled => "Cancelled.",
        TextKey::LblError => "Error.",
        TextKey::MsgTokenExpiredAbort => {
            "Your login token expired. Sign in again, then press Start — already-sent rows will be skipped automatically."
        }
        TextKey::MsgRateLimitedAbort => {
            "The server is busy or temporarily unreachable. Wait a few minutes and press Start again — already-sent rows will be skipped automatically."
        }
        TextKey::MsgRunCancelled => "Run cancelled.",
        TextKey::LogTokenLow => {
            "⚠ Login token expires soon — sign in again if your batch is large."
        }
        TextKey::LogTokenExpired => "⛔ Login token expired — please sign in again.",

        // Run History view
        TextKey::HistoryTitle => "Run History",
        TextKey::HistorySubtitle => {
            "Browse dry-run and live runs recorded in the local database (nexa.db)."
        }
        TextKey::HistoryRefresh => "Refresh",
        TextKey::HistoryFilterAll => "All",
        TextKey::HistoryFilterDryRun => "Dry-run",
        TextKey::HistoryFilterLive => "Live",
        TextKey::HistoryFilterCreate => "Create",
        TextKey::HistoryFilterUpdate => "Update",
        TextKey::HistoryFilterDelete => "Delete",
        TextKey::HistoryFilterToolAll => "Tool: All",
        TextKey::HistoryOpenResults => "Open results",
        TextKey::HistoryOpenFailedRows => "Open failed rows",
        TextKey::HistoryOpenFolder => "Open folder",
        TextKey::HistoryEmptyTitle => "No runs recorded yet",
        TextKey::HistoryEmptyDesc => "Run a dry-run or live job from any tool to see history here.",
        TextKey::HistoryColTime => "Started",
        TextKey::HistoryColTool => "Tool",
        TextKey::HistoryColModule => "Module",
        TextKey::HistoryColMode => "Mode",
        TextKey::HistoryColCounts => "Summary (OK / Failed / Skipped)",
        TextKey::HistoryColActions => "Artifacts",
        TextKey::HistoryBadgeAborted => "Aborted",

        // Maintenance, updates & close guard
        TextKey::DlgPurgeTitle => "Purge old reports",
        TextKey::DlgStillStopping => "Operation still stopping",
        TextKey::MsgStillStopping => "An operation is still stopping — please wait a moment.",
        TextKey::DlgTemplateError => "Template error",
        TextKey::DlgValidation => "Validation",
        TextKey::DlgMappingError => "Mapping error",
        TextKey::DlgRunFailed => "Run failed",
        TextKey::MsgUpdateNeedsRecordId => {
            "Update mode requires a Record ID column in mapping.update.yaml."
        }
        TextKey::MsgDeleteNeedsRecordId => {
            "Delete mode requires a Record ID column in mapping.update.yaml."
        }
        TextKey::UpdateLink => "Download",
        TextKey::UpdateDownloadInstall => "Download & install",
        TextKey::UpdateDownloaded => "Update downloaded and verified.",
        TextKey::UpdateVerifyFailed => {
            "The downloaded update failed verification — try again, or download manually."
        }
        TextKey::UpdateDownloadFailed => {
            "Couldn't download the update — try again, or download manually."
        }
        TextKey::UpdateOpenInBrowser => "Open in browser",
        TextKey::UpdateCancel => "Cancel download",
        TextKey::UpdateInstallWinTitle => "Install update",
        TextKey::UpdateInstallWinConfirm => {
            "The installer will open and this app will close to finish updating.\n\nContinue?"
        }
        TextKey::UpdateInstallMacHint => {
            "Drag Nexa onto Applications to replace the old version, then reopen it."
        }
        TextKey::UpdateChecking => "Checking for updates…",
        TextKey::UpdateUpToDate => "You're up to date",
        TextKey::UpdateCheckFailed => "Couldn't check for updates",
        TextKey::UpdateAvailableShort => "Update available",
        TextKey::UpdateDownloadingShort => "Downloading update…",
        TextKey::UpdateReadyShort => "Update ready",
        TextKey::UpdateRestartToUpdate => "Restart to update",
        TextKey::UpdateInstallMacAction => "Open installer…",
        TextKey::UpdateOpenAndQuitMac => "Open installer & quit Nexa",
        TextKey::UpdateOpenOnlyMac => "Open installer only",
        TextKey::UpdateReleaseNotesTitle => "What's new in this update",
        TextKey::UpdateVerifiedBadge => "SHA-256 verified",
        TextKey::UpdateBusyCannotRestart => {
            "Cannot install and restart while a job is running. Stop the active job first."
        }
        TextKey::UpdateCheckNow => "Check for updates",
        TextKey::UpdateRetry => "Retry",
        TextKey::UpdateDismiss => "Dismiss update notice",
        TextKey::UpdateDetailsBtn => "Release notes…",
        TextKey::UpdateDownloadFailedShort => "Download failed",

        // Dialogs
        TextKey::DlgConfirmPushTitle => "Confirm live submission",
        TextKey::MsgConfirmPushCreate => {
            "This will CREATE LIVE medical records on hososuckhoe.com.vn.\n\nProceed?"
        }
        TextKey::MsgConfirmPushUpdate => {
            "This will UPDATE LIVE medical records on hososuckhoe.com.vn.\n\nProceed?"
        }
        TextKey::MsgConfirmPushDelete => {
            "This will PERMANENTLY DELETE medical records on hososuckhoe.com.vn.\n\nProceed?"
        }
        TextKey::MsgNotValidatedWarn => "⚠ This file has not been validated yet.\n\n",
        TextKey::BtnConfirmPush => "Confirm",
        TextKey::BtnCancel => "Cancel",
        TextKey::BtnOk => "OK",
        TextKey::BtnApply => "Apply",
        TextKey::BtnClose => "Close",
        TextKey::BtnYes => "Yes",
        TextKey::BtnNo => "No",

        TextKey::DlgPrefsTitle => "Preferences",
        TextKey::TabGeneral => "General",
        TextKey::TabRecordDefaults => "Record defaults",
        TextKey::GrpRunDefaults => "Default run settings (loaded at startup)",
        TextKey::GrpAppSettings => "Application",
        TextKey::LblDelayRows => "Delay between rows (s):",
        TextKey::LblRowLimit => "Row limit (0 = all):",
        TextKey::ChkDryRunDefault => "Dry-run by default (don't send)",
        TextKey::ChkCheckUpdates => "Check for new versions at startup",
        TextKey::TipCheckUpdates => {
            "Quietly checks GitHub for the latest release once per launch. Downloading and installing always needs your click."
        }
        TextKey::ChkAutoPurge => "Delete reports older than the retention window on launch",
        TextKey::TipAutoPurge => {
            "When on, each launch permanently deletes run-report folders older than the retention window (default 90 days). Off by default."
        }
        TextKey::DlgAutoPurgeEnableTitle => "Enable automatic cleanup?",
        TextKey::LblLanguage => "Language:",
        TextKey::TipLanguage => "Changes the interface language immediately.",
        TextKey::NoteRecordDefaults => {
            "These values are stamped on every uploaded record when the matching Excel column is blank or absent. Per-row Excel values always take precedence."
        }
        TextKey::GrpRecordDefaults => "Default record values",
        TextKey::TipFacilityLocked => "Locked to the logged-in account — it cannot be edited here.",
        TextKey::PhNotLoggedIn => "(not logged in)",
        TextKey::BtnRestoreRunDefaults => "Reset run settings",
        TextKey::BtnRestoreRecordDefaults => "Reset record defaults",
        TextKey::MsgPrefsApplied => "Settings saved.",
        TextKey::DlgDiscardTitle => "Unsaved changes",
        TextKey::MsgDiscardChanges => "You have unsaved changes in Settings.\nDiscard them?",
        TextKey::BtnDiscard => "Discard changes",
        TextKey::BtnKeepEditing => "Keep editing",

        TextKey::GuideTitle => "Nexa — User Guide",
        TextKey::LegalInfoTitle => "Nexa — Legal & Security",
        TextKey::TabTerms => "Terms of Use",
        TextKey::TabPrivacy => "Privacy Policy",
        TextKey::TabSecurity => "Security",

        TextKey::SponsorTitle => "Support Nexa",
        TextKey::SponsorIntro => {
            "If Nexa saves you time, a small donation keeps it maintained and free."
        }
        TextKey::SponsorMomoCaption => "MoMo wallet",
        TextKey::SponsorMomoDetails => "(scan QR with the MoMo app)",
        TextKey::SponsorThanks => "Thank you for your support!",

        TextKey::DlgSupportTitle => "Export support bundle",
        TextKey::MsgSupportIntro => {
            "Creates a zip with redacted app logs, your mapping, and version info to send to support. Your saved login tokens, profiles, and local database (nexa.db) are never included."
        }
        TextKey::ChkSupportEvents => {
            "Include latest run's event log (may contain patient identifiers)"
        }
        TextKey::BtnExportSupport => "Save support bundle…",

        TextKey::AboutTitle => "About Nexa",
        TextKey::AboutDescription => {
            "Modular desktop toolkit for offline utilities and safe portal integrations."
        }
        TextKey::AboutOpenReleases => "Open GitHub Releases",
        TextKey::BtnReloadMapping => "Reload mapping",
        TextKey::BtnCopy => "Copy",

        // Theme & status bar
        TextKey::LblTheme => "Appearance",
        TextKey::ThemeSystem => "System",
        TextKey::ThemeLight => "Light",
        TextKey::ThemeDark => "Dark",
        TextKey::TooltipCollapseSidebar => "Collapse sidebar",
        TextKey::TooltipExpandSidebar => "Expand sidebar",
        TextKey::TooltipBack => "Back",
        TextKey::TooltipForward => "Forward",
        TextKey::TooltipNewTab => "Open tab",
        TextKey::NavGroupHelp => "Help & Legal",
        TextKey::LblValidatedBadge => "Validated",
        TextKey::BtnLoadAutofilled => "Use autofilled & validate",

        // Safety switch & results
        TextKey::SafetyModeDryRun => "Dry-run",
        TextKey::SafetyModeLive => "Live",
        TextKey::TabResultsTable => "Results table",
        TextKey::TabEngineLogs => "Engine logs",
        TextKey::TooltipSplitView => "Toggle split logs & table",
        TextKey::TooltipToggleInspector => "Toggle row inspector",
        TextKey::InspectorTitle => "Row details",
        TextKey::InspectorNoSelection => "Select a row in the table to inspect its full message.",
        TextKey::InspectorDetailHeading => "Full diagnostic message",
        TextKey::InspectorCopyMessage => "Copy message",
        TextKey::InspectorCopyRow => "Copy row",
        TextKey::BtnCopyLog => "Copy logs",

        // History search & filters
        TextKey::HistorySearchPlaceholder => "Search date, tool, run folder…",
        TextKey::HistoryFilterModeAll => "Mode: All",

        // Inline Settings
        TextKey::SettingsTitle => "Settings",
        TextKey::SettingsSubtitle => "Configure appearance, batch defaults, and legal & support.",
        TextKey::TabBatchDefaults => "Batch defaults",
        TextKey::TabLegalSupport => "Legal & Support",
        TextKey::GrpAppearance => "Appearance & Language",
        TextKey::GrpMaintenance => "Application & Maintenance",
        TextKey::BtnOpenReportsFolder => "Open reports folder",
        TextKey::BtnPurgeOldReports => "Purge old reports…",
        TextKey::UnsavedChangesBanner => "You have unsaved changes.",
        TextKey::BtnSaveChanges => "Save changes",
        TextKey::BtnDiscardChanges => "Discard changes",
        TextKey::BtnRestoreDefaults => "Restore defaults",

        // Onboarding trust panel
        TextKey::LoginTrustDirectHttps => "Direct HTTPS connection to api.hososuckhoe.com.vn",
        TextKey::LoginTrustKeychain => "Session token stored securely in OS Keychain",
        TextKey::LoginTrustDryRunDefault => "Always defaults to safe Dry-run mode",
        TextKey::LoginTrustFooter => "No intermediary server · No telemetry",

        // Module config, per-tool guide & unified Guide view
        TextKey::TabModuleConfig => "Config",
        TextKey::TooltipModuleGuide => "Guide for this tool",
        TextKey::NavGuide => "Guide",
        TextKey::GuideTabCore => "Overview & Safety",
        TextKey::GuideSubtitle => "Shared safety workflow and per-tool documentation",
        TextKey::GuideEmptyTool => "No tool-specific guide is available for this module yet.",
        TextKey::BtnOpenUpdateMapping => "Open update mapping",
        TextKey::GrpMappingFiles => "Column mapping files",
        TextKey::NoteMappingFiles => {
            "Open this tool's YAML mapping files to match your clinic's Excel columns, or reload after editing."
        }

        // Auth page refinements
        TextKey::LoginSwitchTitle => "Switch HSSK account",
        TextKey::LoginErrEmptyUsername => "Enter your username.",
        TextKey::LoginErrEmptyPassword => "Enter your password.",
        TextKey::LoginErrEmptyOtp => "Enter the OTP code from your SMS.",

        // Consequential action labels, View menu & interface scale
        TextKey::BtnConfirmPushCreate => "Create live records",
        TextKey::BtnConfirmPushUpdate => "Update live records",
        TextKey::BtnConfirmPushDelete => "Delete live records",
        TextKey::BtnPurgeConfirm => "Delete reports",
        TextKey::BtnEnableAutoPurge => "Enable auto-purge",
        TextKey::BtnInstallAndRestart => "Install & restart",
        TextKey::BtnLater => "Later",
        TextKey::MenuView => "View",
        TextKey::MenuZoomIn => "Zoom In",
        TextKey::MenuZoomOut => "Zoom Out",
        TextKey::MenuZoomReset => "Actual Size",
        TextKey::MenuToggleSidebar => "Toggle Sidebar",
        TextKey::LblUiZoom => "Interface scale",
        TextKey::TipUiZoom => "Scale typography, spacing, and controls together (85%–135%).",
        TextKey::BtnZoomReset => "Reset to 100%",

        // Plain-language overhaul & hero/confirm/guidance keys
        TextKey::HeroDropTitle => "Choose or drop an Excel file to get started",
        TextKey::HeroDropSubtitle => {
            "Supports .xlsx and .xlsm — validation and dry-run never send live data."
        }
        TextKey::HeroRecentHeading => "Recent files",
        TextKey::BtnDownloadTemplate => "Download template…",
        TextKey::BtnOpenExcelFile => "Open Excel file",
        TextKey::BtnRevalidate => "Re-validate",
        TextKey::BtnAdvancedOptions => "Advanced options",
        TextKey::LblCanaryPresets => "Row scope:",
        TextKey::PresetAllRows => "All rows",
        TextKey::PresetOneRow => "1 row",
        TextKey::PresetFiveRows => "5 rows",
        TextKey::BannerOfflineBlocker => {
            "You are in offline mode — sign in to send data to the portal."
        }
        TextKey::BtnSignInNow => "Sign in…",
        TextKey::BtnSwitchToLive => "Switch to Live mode…",
        TextKey::BtnLoadFailedRowsRetry => "Load failed rows to retry",
        TextKey::HistoryLoadFailedRows => "Load failed rows",
        TextKey::BtnOpenConfig => "Open config",
        TextKey::ReadyValidationTitle => "Validation passed — ready for dry-run",
        TextKey::ReadyValidationDesc => {
            "No format or column errors found. Run an offline dry-run before submitting live."
        }
        TextKey::ConfirmLblFile => "File",
        TextKey::ConfirmLblRows => "Rows to process",
        TextKey::ConfirmLblFacility => "Facility",
        TextKey::ConfirmLblCheck => "Check status",
        TextKey::ConfirmValDryRunPassed => "Dry-run passed",
        TextKey::ConfirmValValidatedOk => "Validated OK",
        TextKey::ConfirmValNotValidated => "Not validated",
        TextKey::InspectorGuidanceHeading => "What to do next",
        TextKey::GrpAdvancedYaml => "Advanced configuration (YAML)",
        TextKey::BtnShowAdvancedYaml => "Show YAML files",
        TextKey::BtnHideAdvancedYaml => "Hide YAML files",

        // Template generation & catalog sync feedback
        TextKey::MsgTemplateSavedPrefix => "Template saved to:",
        TextKey::CatalogStatusSyncedLive => "Catalogs synced live from HSSK",
        TextKey::CatalogStatusCachedFresh => "Using cached catalogs (< 24h)",
        TextKey::CatalogStatusOfflineSeed => "Using built-in 2025 seed catalogs",

        // Manage Tools view & disabled-tool History notice
        TextKey::ToolMgrSearchPlaceholder => "Search tools, CLI commands, workflows…",
        TextKey::ToolMgrTabAll => "All",
        TextKey::ToolMgrTabEnabled => "Enabled",
        TextKey::ToolMgrTabDisabled => "Disabled",
        TextKey::ToolMgrTabPinned => "Pinned",
        TextKey::ToolMgrCatAll => "Category: All",
        TextKey::ToolMgrBadgeEnabled => "Enabled",
        TextKey::ToolMgrBadgeDisabled => "Disabled",
        TextKey::ToolMgrBadgePinned => "Pinned",
        TextKey::ToolMgrTipBusyToggle => "Cannot disable while a job is running in this tool.",
        TextKey::ToolMgrEmptyListTitle => "No matching tools",
        TextKey::ToolMgrEmptyListDesc => {
            "Try clearing your search query or changing the active filters."
        }
        TextKey::ToolMgrEmptyInspectorTitle => "Select a tool",
        TextKey::ToolMgrEmptyInspectorDesc => {
            "Select a tool from the list to inspect capabilities, authentication, and maintenance."
        }
        TextKey::ToolMgrClearFilters => "Clear filters",
        TextKey::ToolMgrBtnOpen => "Open",
        TextKey::ToolMgrBtnPin => "Pin",
        TextKey::ToolMgrBtnUnpin => "Unpin",
        TextKey::ToolMgrBtnMoveUp => "Move up in sidebar",
        TextKey::ToolMgrBtnMoveDown => "Move down in sidebar",
        TextKey::ToolMgrBtnOpenGuide => "Open user guide",
        TextKey::ToolMgrOverflowTip => "More actions",
        TextKey::ToolMgrSecCapabilities => "Capabilities & Workflows",
        TextKey::ToolMgrLblCategory => "Category",
        TextKey::ToolMgrLblConnectivity => "Connectivity",
        TextKey::ToolMgrValOffline => "Offline",
        TextKey::ToolMgrValNetwork => "Network (HTTPS)",
        TextKey::ToolMgrValOfflineAndNetwork => "Offline & Network",
        TextKey::ToolMgrLblCli => "CLI command",
        TextKey::ToolMgrTipCopyCli => "Copy CLI command",
        TextKey::ToolMgrCopiedCli => "CLI command copied.",
        TextKey::ToolMgrLblWorkflows => "Workflows",
        TextKey::ToolMgrNoWorkflows => "Single-workflow tool",
        TextKey::ToolMgrSecAuth => "Authentication",
        TextKey::ToolMgrLblProvider => "Provider",
        TextKey::ToolMgrLblAuthStatus => "Status",
        TextKey::ToolMgrLblAccount => "Account / Org",
        TextKey::ToolMgrBtnSignIn => "Sign in…",
        TextKey::ToolMgrBtnSwitchAccount => "Switch account…",
        TextKey::ToolMgrBtnSignOut => "Sign out",
        TextKey::ToolMgrSecMaintenance => "Maintenance & Reset",
        TextKey::ToolMgrLblCachedCatalogs => "Cached catalogs",
        TextKey::ToolMgrLblKvEntries => "Local KV entries",
        TextKey::ToolMgrLblConfigDir => "Config directory",
        TextKey::ToolMgrLblOutputDir => "Output directory",
        TextKey::ToolMgrTipCopyPath => "Copy path",
        TextKey::ToolMgrTipOpenFolder => "Open folder",
        TextKey::ToolMgrBtnClearCache => "Clear cache",
        TextKey::ToolMgrBtnResetPrefs => "Reset preferences…",
        TextKey::ToolMgrResetDlgBody => {
            "This clears cached catalogs, tool-specific preferences, and restores default sidebar pinning and ordering."
        }
        TextKey::ToolMgrResetDlgPreservedNote => {
            "Your deduplication ledger, run history, and mapping*.yaml files are always preserved."
        }
        TextKey::ToolMgrResetChkSession => "Also sign out saved account",
        TextKey::ToolMgrResetBtnConfirm => "Reset preferences",
        TextKey::HistNoticeToolDisabled => {
            "The tool that owns this run is currently disabled. Enable it to load failed rows."
        }
        TextKey::HistBtnEnableAndLoad => "Enable & load",
        TextKey::HistoryNoMatchTitle => "No matching runs",
        TextKey::HistoryNoMatchDesc => {
            "Try clearing your search query or changing the active filters."
        }
        TextKey::HistoryBtnClearSearch => "Clear search",
        TextKey::HistorySuffixFailed => "failed",
        TextKey::HistorySuffixSkipped => "skipped",
        TextKey::HistoryMoreActionsTip => "More actions",
        TextKey::SettingsThemeDesc => "Follow OS appearance or lock to Light / Dark.",
        TextKey::SettingsReportsTitle => "Local reports folder",
        TextKey::SettingsReportsDesc => {
            "Manage saved results.xlsx and failed_rows.xlsx run reports."
        }
        TextKey::SettingsGuideDesc => {
            "Step-by-step Nexa workflow, dry-run safety, offline validation, and per-tool guides."
        }
        TextKey::SettingsBtnOpenGuide => "Open guide",
        TextKey::SettingsSupportDesc => {
            "Bundle redacted logs (never tokens or database) and YAML configs for diagnostics."
        }
        TextKey::SettingsLegalDesc => {
            "Terms of Use, Privacy Policy, and OS Keychain credential handling."
        }
        TextKey::SettingsBtnViewDocuments => "View documents…",
        TextKey::SettingsBtnVersionInfo => "Version info…",
        TextKey::SettingsDefaultsRestored => "Restored default general settings.",
        TextKey::HsskOpenPortal => "Open hososuckhoe.com.vn",
        TextKey::CfgMappingReloaded => "Reloaded mapping configuration from disk.",
        TextKey::ResultsExportCsvTitle => "Export results to CSV",
        TextKey::ResultsEmptyFilteredTitle => "No matching rows",
        TextKey::ResultsEmptyFilteredDesc => {
            "Try clearing the filter text or changing the status filter."
        }
        TextKey::TipDropZoneSwitch => "Click or drop an Excel file to switch workbook",
    }
}
