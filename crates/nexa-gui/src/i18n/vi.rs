use crate::i18n::keys::TextKey;

pub fn tr_vi(key: TextKey) -> &'static str {
    match key {
        TextKey::AppTitle => "Nexa",
        TextKey::AppSubtitle => "Bộ công cụ máy tính để bàn dạng mô-đun",
        TextKey::LangSwitchLabel => "EN",

        // Terms
        TextKey::TermsTitle => "Điều khoản sử dụng & Cam kết an toàn",
        TextKey::TermsSubtitle => "Vui lòng đọc kỹ trước khi sử dụng Nexa với dữ liệu công việc.",
        TextKey::TermsTabResponsibility => "Trách nhiệm",
        TextKey::TermsTabPrivacy => "Quyền riêng tư",
        TextKey::TermsTabSecurity => "Bảo mật",
        TextKey::TermsBodyResponsibility => {
            "1. Nexa là bộ công cụ máy tính để bàn dạng mô-đun hỗ trợ cả tiện ích ngoại tuyến lẫn tích hợp cổng dịch vụ theo lô.\n\n\
             2. Mặc định mọi công cụ ghi dữ liệu lên cổng ngoài đều chạy ở chế độ CHẠY THỬ (Dry-run) — không gửi dữ liệu thật cho tới khi bạn chủ động tắt Chạy thử và xác nhận.\n\n\
             3. Người vận hành chịu trách nhiệm kiểm tra kết quả sau chạy thử, đảm bảo đúng mã định danh, đúng tài khoản và đúng phạm vi dữ liệu trước khi ghi thật."
        }
        TextKey::TermsBodyPrivacy => {
            "1. Các tiện ích ngoại tuyến xử lý hoàn toàn trên máy của bạn; các công cụ tích hợp cổng chỉ giao tiếp trực tiếp qua HTTPS tới địa chỉ dịch vụ tương ứng.\n\n\
             2. Không gửi dữ liệu hồ sơ hay thông tin đăng nhập tới bất kỳ máy chủ trung gian hoặc dịch vụ telemetry bên thứ ba nào.\n\n\
             3. Mật khẩu và mã OTP chỉ tồn tại tạm thời trong bộ nhớ được xoá sạch sau khi đăng nhập và không bao giờ được lưu xuống đĩa hay tệp nhật ký."
        }
        TextKey::TermsBodySecurity => {
            "1. Bí mật phiên làm việc theo từng nhà cung cấp được lưu an toàn trong Apple Keychain (macOS) hoặc Windows Credential Manager (hoặc tệp dự phòng quyền chủ sở hữu 0600).\n\n\
             2. Chuyển hướng HTTP bất ngờ trong quá trình xác thực bị từ chối tự động; tệp nhật ký cục bộ tự động che toàn bộ token, mật khẩu và OTP.\n\n\
             3. Cơ sở dữ liệu trạng thái cục bộ (nexa.db) không bao giờ lưu mật khẩu hay token; bạn có thể đổi tài khoản hoặc đăng xuất bất kỳ lúc nào."
        }
        TextKey::TermsAccept => "Tôi đồng ý & Tiếp tục",
        TextKey::TermsDecline => "Không đồng ý (Thoát)",

        // Login
        TextKey::LoginTitle => "Đăng nhập cổng HSSK",
        TextKey::LoginSubtitle => "Xác thực trực tiếp hai bước với hệ thống Hồ sơ sức khỏe.",
        TextKey::StepCredentials => "1. Tài khoản",
        TextKey::StepOtp => "2. Mã OTP",
        TextKey::UsernameLabel => "Tên đăng nhập",
        TextKey::UsernamePlaceholder => "Ví dụ: admin_20045_hssk",
        TextKey::PasswordLabel => "Mật khẩu",
        TextKey::PasswordPlaceholder => "Nhập mật khẩu cổng HSSK",
        TextKey::SignInCta => "Tiếp tục nhận mã OTP",
        TextKey::SigningInCta => "Đang xác thực tài khoản…",
        TextKey::OtpTitle => "Nhập mã xác thực OTP",
        TextKey::OtpSentHintPrefix => "Mã OTP đã được gửi tới số:",
        TextKey::OtpLabel => "Mã OTP (giữ nguyên số 0 ở đầu nếu có)",
        TextKey::OtpPlaceholder => "Nhập mã 6 chữ số",
        TextKey::OtpHint => "Nhấn Enter để xác nhận hoặc Esc để quay lại.",
        TextKey::VerifyOtpCta => "Xác nhận & Đăng nhập",
        TextKey::VerifyingOtpCta => "Đang kiểm tra OTP…",
        TextKey::BackCta => "Quay lại",
        TextKey::ResendOtpCta => "Gửi lại OTP",
        TextKey::ContinueOfflineCta => "Tiếp tục ngoại tuyến (Kiểm tra / Tạo file mẫu)",
        TextKey::CancelSwitchCta => "Hủy, quay lại phiên hiện tại",
        TextKey::AuthErrTitle => "Không thể hoàn tất đăng nhập",
        TextKey::HsskSignInCta => "Đăng nhập HSSK…",
        TextKey::HsskLoginDialogTitle => "Đăng nhập cổng HSSK",
        TextKey::HsskSwitchAccountDialogTitle => "Đổi tài khoản HSSK",

        // Grouped Navigation Rail & Tool Categories
        TextKey::NavGroupClinical => "Hồ sơ lâm sàng",
        TextKey::NavGroupTools => "Công cụ",
        TextKey::NavCategoryPortalIntegrations => "Cổng tích hợp",
        TextKey::NavCategoryLocalUtilities => "Tiện ích ngoại tuyến",
        TextKey::NavCategoryDataAndReports => "Dữ liệu & Báo cáo",
        TextKey::NavCategoryPinned => "Đã ghim",
        TextKey::NavToolManager => "Quản lý công cụ",
        TextKey::NavHistory => "Lịch sử chạy",
        TextKey::NavSettings => "Cài đặt",

        // Tool Manager placeholder
        TextKey::ToolManagerPlaceholderTitle => "Quản lý công cụ",
        TextKey::ToolManagerPlaceholderDesc => {
            "Trình quản lý bật/tắt, ghim và sắp xếp công cụ sẽ có sẵn trong bước hoàn thiện Quản lý công cụ."
        }

        // Workspace header & safety stepper
        TextKey::GuiAlreadyRunning => "Nexa đang chạy. Vui lòng dùng cửa sổ đang mở.",
        TextKey::StepperLogin => "Đăng nhập",
        TextKey::StepperFile => "File",
        TextKey::StepperValidated => "Đã kiểm tra",
        TextKey::StepperDryRun => "Chạy thử",
        TextKey::StepperCommit => "Gửi thật",
        TextKey::SessionOnline => "Phiên đang hoạt động",
        TextKey::SessionOffline => "Chế độ ngoại tuyến",
        TextKey::SessionExpiring => "Sắp hết hạn",
        TextKey::SessionExpired => "Phiên đã hết hạn",
        TextKey::ProfileUnavailableBadge => "Chưa tải được hồ sơ CSYT",
        TextKey::RetryProfileCta => "Thử tải hồ sơ",
        TextKey::SwitchAccountCta => "Đổi tài khoản…",
        TextKey::SignOutCta => "Đăng xuất",
        TextKey::SignInHeaderCta => "Đăng nhập",
        TextKey::DryRunSafetyPill => "Chạy thử an toàn",
        TextKey::LiveModeSafetyPill => "Chế độ gửi thật",

        // Menus & toolbar
        TextKey::MenuFile => "Tệp",
        TextKey::MenuOpenFile => "Mở tệp…",
        TextKey::MenuOpenExcel => "Chọn file Excel…",
        TextKey::MenuOpenRecent => "Mở gần đây",
        TextKey::MenuRecentEmpty => "(chưa có file nào)",
        TextKey::MenuOpenReportsRoot => "Mở thư mục báo cáo (tất cả các lần chạy)",
        TextKey::MenuPurgeReports => "Xoá báo cáo cũ…",
        TextKey::MenuSettings => "Cài đặt",
        TextKey::MenuPreferences => "Cài đặt…",
        TextKey::MenuHelp => "Trợ giúp",
        TextKey::MenuUserGuide => "Hướng dẫn sử dụng",
        TextKey::MenuSupportBundle => "Xuất gói hỗ trợ…",
        TextKey::MenuTerms => "Điều khoản sử dụng",
        TextKey::MenuPrivacy => "Chính sách bảo mật",
        TextKey::MenuSecurity => "Bảo mật",
        TextKey::MenuSponsor => "Ủng hộ nhà phát triển…",
        TextKey::MenuAbout => "Về Nexa",
        TextKey::MenuCheckForUpdates => "Kiểm tra cập nhật…",
        TextKey::MenuQuit => "Thoát Nexa",
        TextKey::FooterSponsor => "Ủng hộ nhà phát triển…",

        // Data & Run control cards
        TextKey::GroupData => "1 · Dữ liệu Excel",
        TextKey::GroupRun => "2 · Thiết lập & Chạy",
        TextKey::BtnChooseExcel => "Chọn file Excel…",
        TextKey::LblNoFile => "Chưa chọn file — kéo thả file .xlsx vào đây",
        TextKey::DropZonePrompt => "Kéo thả file Excel (.xlsx / .xlsm) vào đây hoặc bấm Chọn file",
        TextKey::BtnRecentFiles => "Gần đây",
        TextKey::BtnTemplate => "Mẫu Excel…",
        TextKey::BtnOpenMapping => "Mở file mapping",
        TextKey::BtnValidate => "Kiểm tra",
        TextKey::BtnAutofillRecordId => "Tự điền Mã hồ sơ",
        TextKey::TipAutofillRecordId => {
            "Đối chiếu ngoại tuyến với lịch sử các lần tạo hồ sơ trước đây để điền sẵn cột Mã hồ sơ vào bản sao mới."
        }
        TextKey::MsgAutofillSummary => "Đã đối chiếu Mã hồ sơ ngoại tuyến",
        TextKey::MsgAutofillOnlineSummary => "Đã đối chiếu Mã hồ sơ (ngoại tuyến & HSSK)",
        TextKey::LblAutofillMatched => "Đã điền",
        TextKey::LblAutofillOfflineTag => "ngoại tuyến",
        TextKey::LblAutofillOnlineTag => "trực tuyến",
        TextKey::LblAutofillAlreadyFilled => "Đã có sẵn",
        TextKey::LblAutofillUnmatched => "Chưa khớp",
        TextKey::BtnAutofillOnline => "Tra cứu trên HSSK",
        TextKey::TipAutofillOnline => {
            "Tra cứu Mã hồ sơ trực tuyến trên cổng HSSK cho các dòng chưa khớp cục bộ."
        }
        TextKey::BtnOpenAutofilled => "Mở file đã điền",
        TextKey::DropInvalidFile => "Chỉ hỗ trợ file bảng tính Excel (.xlsx hoặc .xlsm).",
        TextKey::LblMode => "Chế độ:",
        TextKey::ModeCreate => "Tạo mới",
        TextKey::ModeUpdate => "Cập nhật",
        TextKey::ModeDelete => "Xoá",
        TextKey::LblDelay => "Độ trễ (s):",
        TextKey::LblLimit => "Giới hạn (0 = tất cả):",
        TextKey::ChkDryRun => "Chạy thử (không gửi)",
        TextKey::ChkRetryPending => "Gửi lại dòng chờ xác minh",
        TextKey::TipRetryPending => {
            "Chỉ bật sau khi bạn đã kiểm tra trên website hososuckhoe.com.vn và chắc chắn các hồ sơ ở trạng thái 'Cần kiểm tra lại' chưa tồn tại — nếu đã tồn tại, gửi lại sẽ tạo trùng!"
        }
        TextKey::BtnStartDryRun => "Bắt đầu chạy thử",
        TextKey::BtnStartCreateLive => "Đẩy dữ liệu thật",
        TextKey::BtnStartUpdateLive => "Cập nhật dữ liệu thật",
        TextKey::BtnStartDeleteLive => "Xoá hồ sơ thật",
        TextKey::BtnStop => "Dừng",
        TextKey::BtnReviewPending => "Xem xét dòng chờ…",
        TextKey::PendingReviewButton => "Xem xét ({count})…",
        TextKey::PendingReviewTitle => "Xem xét dòng chờ xác minh",
        TextKey::PendingReviewSummary => "{count} dòng chờ · {module}",
        TextKey::PendingReviewBanner => {
            "Có {count} dòng chờ xác minh. Hãy xem xét trước khi gửi lại."
        }
        TextKey::PendingReviewAdvisory => {
            "Việc kiểm tra cổng chỉ đọc dữ liệu. Hãy xác nhận quyết định để cập nhật sổ theo dõi trên máy."
        }
        TextKey::PendingReviewRetryCaution => {
            "Hồ sơ có thể chưa hiển thị ngay trên cổng. Hãy xác minh cơ sở và hồ sơ trước khi cho phép gửi lại."
        }
        TextKey::BtnCheckPortalReadOnly => "Kiểm tra trên cổng (chỉ đọc)",
        TextKey::BtnApplyConfirmed => "Áp dụng theo kết quả trên cổng ({count})…",
        TextKey::PendingBtnMarkDone => "Đánh dấu đã gửi",
        TextKey::PendingBtnAllowRetry => "Cho phép gửi lại",
        TextKey::PendingConfirmDoneTitle => "Đánh dấu dòng này đã gửi?",
        TextKey::PendingConfirmClearTitle => "Cho phép gửi lại dòng này?",
        TextKey::PendingConfirmBulkTitle => "Áp dụng kết quả kiểm tra trên cổng?",
        TextKey::PendingConfirmDoneBody => "Các lượt chạy sau sẽ bỏ qua dòng này.",
        TextKey::PendingConfirmClearBody => "Một lượt gửi thật sau đó có thể tạo lại hồ sơ này.",
        TextKey::PendingConfirmBulkBody => {
            "{done} dòng được đánh dấu đã gửi · {retry} dòng được phép gửi lại"
        }
        TextKey::PendingApplyConfirm => "Áp dụng quyết định",
        TextKey::PendingRecordIdLabel => "Mã hồ sơ (không bắt buộc)",
        TextKey::PendingRecordIdOptionalNote => {
            "Nếu để trống, có thể tra mã hồ sơ sau bằng tự điền trực tuyến."
        }
        TextKey::PendingStatusUnchecked => "Chưa kiểm tra",
        TextKey::PendingStatusFound => "Khớp một hồ sơ",
        TextKey::PendingStatusNotFound => "Chưa tìm thấy hồ sơ",
        TextKey::PendingStatusPatientNotFound => "Chưa tìm thấy bệnh nhân",
        TextKey::PendingStatusAmbiguous => "Cần xác minh thủ công",
        TextKey::PendingStatusError => "Kiểm tra thất bại",
        TextKey::PendingEmpty => "Quy trình này không có dòng chờ xác minh.",
        TextKey::PendingLoading => "Đang đọc các dòng chờ…",
        TextKey::PendingLoadError => "Không thể đọc các dòng chờ. Hãy thử lại.",
        TextKey::PendingReloadList => "Tải lại các dòng chờ",
        TextKey::PendingPortalChecking => "Đang kiểm tra các dòng chờ trên cổng…",
        TextKey::PendingPortalStopped => {
            "Đã dừng kiểm tra trên cổng. Kết quả đã kiểm tra hiển thị bên dưới."
        }
        TextKey::PendingPortalAuthExpired => {
            "Phiên đăng nhập đã hết hạn. Hãy đăng nhập để kiểm tra lại trên cổng."
        }
        TextKey::PendingPortalRateLimited => "Cổng tạm thời không phản hồi. Hãy thử lại sau.",
        TextKey::PendingPortalError => "Không thể kiểm tra trên cổng. Hãy thử lại.",
        TextKey::PendingPortalOffline => "Đăng nhập để kiểm tra trên cổng.",
        TextKey::PendingApplyBusy => "Đang cập nhật sổ theo dõi trên máy…",
        TextKey::PendingApplyReport => {
            "{applied} dòng đã cập nhật · {stale} dòng thay đổi sau khi xem xét"
        }
        TextKey::PendingApplyFailed => {
            "Không thể áp dụng một số quyết định. Hãy xem xét các dòng còn lại."
        }
        TextKey::PendingLockBusy => {
            "Đang có thao tác HSSK khác. Hãy thử lại khi thao tác đó hoàn tất."
        }
        TextKey::PendingInvalidRecordId => "Mã hồ sơ không được chứa ký tự điều khiển.",
        TextKey::ConfirmPendingRetryCount => {
            "Đang bật gửi lại dòng chờ xác minh. Quy trình có {count} dòng chờ. Hãy mở Xem xét dòng chờ để xác minh trên cổng trước khi gửi lại."
        }
        TextKey::BannerProductionCreate => {
            "Đang ở chế độ GỬI THẬT — sẽ TẠO hồ sơ y tế trên hososuckhoe.com.vn"
        }
        TextKey::BannerProductionUpdate => {
            "Đang ở chế độ GỬI THẬT — sẽ CẬP NHẬT hồ sơ y tế trên hososuckhoe.com.vn"
        }
        TextKey::BannerProductionDelete => {
            "Đang ở chế độ GỬI THẬT — sẽ XOÁ VĨNH VIỄN hồ sơ y tế trên hososuckhoe.com.vn"
        }
        TextKey::TipMode => {
            "Tạo hồ sơ mới, Cập nhật hoặc Xoá hồ sơ có sẵn (Cập nhật/Xoá cần cột Mã hồ sơ)."
        }
        TextKey::TipDelay => {
            "Số giây chờ giữa các dòng (0.2–10.0s). Tăng lên nếu máy chủ giới hạn tốc độ."
        }
        TextKey::TipLimit => {
            "Chỉ xử lý tối đa số dòng này (0 = tất cả). Tiện cho lần chạy thử nhanh."
        }
        TextKey::TipDryRun => "Khi bật, không gửi gì cả — chỉ dựng và ghi dữ liệu để kiểm tra.",
        TextKey::TipChooseExcel => "Chọn file Excel cần tải lên.",
        TextKey::TipValidate => "Kiểm tra file ngoại tuyến — không gọi mạng.",
        TextKey::TipStop => "Dừng sau dòng đang xử lý.",
        TextKey::TipStartReady => "Bắt đầu xử lý file đã chọn.",
        TextKey::TipStartBusy => "Đang có một thao tác chạy.",
        TextKey::TipStartNeedLogin => "Đăng nhập trước để bật nút Bắt đầu.",
        TextKey::TipStartNeedFile => "Chọn file Excel để bật nút Bắt đầu.",
        TextKey::TipStartNeedBoth => "Đăng nhập và chọn file Excel để bật nút Bắt đầu.",
        TextKey::TipStartNeedFacility => {
            "Chưa có Mã cơ sở y tế (CSYT). Hãy bấm 'Thử tải hồ sơ' hoặc đặt healthfacilitiesId trong mapping.yaml."
        }
        TextKey::TipStartNeedAccountFacility => {
            "Chưa có Mã cơ sở y tế (CSYT) từ tài khoản đăng nhập để đối chiếu Cột DC khi gửi thật. Hãy bấm 'Thử tải hồ sơ'."
        }
        TextKey::TipStartInvalidLimit => {
            "Giới hạn dòng không hợp lệ (nhập số nguyên từ 0 đến 1.000.000, 0 = tất cả)."
        }
        TextKey::InlineFacilityMissing => {
            "Chưa xác định được Mã cơ sở y tế (CSYT) từ hồ sơ đăng nhập hoặc mapping.yaml. Hãy bấm 'Thử tải hồ sơ' trong trình đơn tài khoản hoặc mở file mapping để bổ sung healthfacilitiesId."
        }
        TextKey::InlineAccountFacilityMissing => {
            "Cần Mã cơ sở y tế (CSYT) của tài khoản đang đăng nhập trước khi gửi thật để đối chiếu Cột DC. Hãy bấm 'Thử tải hồ sơ' trong trình đơn tài khoản."
        }

        // Progress, counters, results table & filters
        TextKey::ColRow => "Hàng",
        TextKey::ColIdentifier => "Mã định danh",
        TextKey::ColStatus => "Trạng thái",
        TextKey::ColPatientId => "Mã BN",
        TextKey::ColRecordId => "Mã hồ sơ",
        TextKey::ColMessage => "Ghi chú",
        TextKey::CounterOk => "thành công",
        TextKey::CounterSkipped => "bỏ qua",
        TextKey::CounterFailed => "lỗi",
        TextKey::CounterAborted => "dừng",
        TextKey::CounterValid => "hợp lệ",
        TextKey::CounterWarns => "cảnh báo",
        TextKey::CounterInvalid => "không hợp lệ",
        TextKey::PhFilter => "Lọc dòng…",
        TextKey::ChkProblemsOnly => "Chỉ dòng có vấn đề",
        TextKey::FilterAllStatuses => "Tất cả trạng thái",
        TextKey::TipStatusFilter => "Chỉ hiện các dòng có trạng thái này.",
        TextKey::BtnClearLog => "Xoá nhật ký",
        TextKey::LogPlaceholder => "Nhật ký chạy…",
        TextKey::EmptyResults => "Chọn file Excel rồi Kiểm tra, hoặc Chạy thử.",
        TextKey::BtnExportCsv => "Xuất CSV…",
        TextKey::BtnOpenResults => "Mở bảng kết quả",
        TextKey::BtnOpenFailedRows => "Mở file dòng lỗi",
        TextKey::TipOpenFailedRows => {
            "Mở bảng tính failed_rows.xlsx chỉ gồm các dòng gặp lỗi kèm cột lý do."
        }
        TextKey::BtnOpenReport => "Mở thư mục báo cáo",
        TextKey::CtxCopyCell => "Sao chép ô",
        TextKey::CtxCopyRow => "Sao chép dòng",
        TextKey::CtxCopyAll => "Sao chép tất cả đang hiện",
        TextKey::ValStatusInvalid => "Không hợp lệ",
        TextKey::ValStatusWarning => "Cảnh báo",
        TextKey::MsgNoIssues => "Không có lỗi.",
        TextKey::LblAbortedToken => "Đã dừng — token hết hạn.",
        TextKey::LblAbortedServer => "Đã dừng — lỗi máy chủ.",
        TextKey::LblCancelled => "Đã hủy.",
        TextKey::LblError => "Lỗi.",
        TextKey::MsgTokenExpiredAbort => {
            "Token đăng nhập đã hết hạn. Hãy bấm 'Đăng nhập' / 'Đổi tài khoản', sau đó nhấn Bắt đầu lại — các hàng đã gửi sẽ được tự động bỏ qua."
        }
        TextKey::MsgRateLimitedAbort => {
            "Máy chủ đang bận hoặc tạm thời không thể kết nối. Chờ vài phút và nhấn Bắt đầu lại — các hàng đã gửi sẽ được tự động bỏ qua."
        }
        TextKey::MsgRunCancelled => "Đã hủy chạy.",
        TextKey::LogTokenLow => "⚠ Token đăng nhập sắp hết hạn — đăng nhập lại nếu lô dữ liệu lớn.",
        TextKey::LogTokenExpired => "⛔ Token đăng nhập đã hết hạn — vui lòng đăng nhập lại.",

        // Run History view
        TextKey::HistoryTitle => "Lịch sử chạy",
        TextKey::HistorySubtitle => {
            "Tra cứu các lần chạy thử và thực thi đã lưu trong cơ sở dữ liệu cục bộ (nexa.db)."
        }
        TextKey::HistoryRefresh => "Làm mới",
        TextKey::HistoryFilterAll => "Tất cả",
        TextKey::HistoryFilterDryRun => "Chạy thử",
        TextKey::HistoryFilterLive => "Gửi thật",
        TextKey::HistoryFilterCreate => "Tạo mới",
        TextKey::HistoryFilterUpdate => "Cập nhật",
        TextKey::HistoryFilterDelete => "Xoá",
        TextKey::HistoryFilterToolAll => "Công cụ: Tất cả",
        TextKey::HistoryOpenResults => "Mở kết quả",
        TextKey::HistoryOpenFailedRows => "Mở file dòng lỗi",
        TextKey::HistoryOpenFolder => "Mở thư mục",
        TextKey::HistoryEmptyTitle => "Chưa có lịch sử chạy",
        TextKey::HistoryEmptyDesc => "Chạy thử hoặc thực thi một công cụ để lưu lịch sử tại đây.",
        TextKey::HistoryColTime => "Thời gian",
        TextKey::HistoryColTool => "Công cụ",
        TextKey::HistoryColModule => "Phân hệ",
        TextKey::HistoryColMode => "Chế độ",
        TextKey::HistoryColCounts => "Kết quả (OK / Lỗi / Bỏ qua)",
        TextKey::HistoryColActions => "Tệp kết quả",
        TextKey::HistoryBadgeAborted => "Đã dừng giữa chừng",

        // Maintenance, updates & close guard
        TextKey::DlgPurgeTitle => "Xoá báo cáo cũ",
        TextKey::DlgStillStopping => "Đang dừng thao tác",
        TextKey::MsgStillStopping => "Thao tác đang dừng — vui lòng chờ một lát.",
        TextKey::DlgTemplateError => "Lỗi tạo mẫu",
        TextKey::DlgValidation => "Kiểm tra",
        TextKey::DlgMappingError => "Lỗi mapping",
        TextKey::DlgRunFailed => "Chạy thất bại",
        TextKey::MsgUpdateNeedsRecordId => {
            "Chế độ cập nhật cần cột Mã hồ sơ trong cấu hình cập nhật (mapping.update.yaml)."
        }
        TextKey::MsgDeleteNeedsRecordId => {
            "Chế độ xoá cần cột Mã hồ sơ trong cấu hình cập nhật (mapping.update.yaml)."
        }
        TextKey::UpdateLink => "Tải về",
        TextKey::UpdateDownloadInstall => "Tải về & Cài đặt",
        TextKey::UpdateDownloaded => "Đã tải và xác minh xong bản cập nhật.",
        TextKey::UpdateVerifyFailed => {
            "Bản cập nhật tải về không xác minh được — hãy thử lại hoặc tải thủ công."
        }
        TextKey::UpdateDownloadFailed => {
            "Không tải được bản cập nhật — hãy thử lại hoặc tải thủ công."
        }
        TextKey::UpdateOpenInBrowser => "Mở trong trình duyệt",
        TextKey::UpdateCancel => "Hủy tải",
        TextKey::UpdateInstallWinTitle => "Cài đặt bản cập nhật",
        TextKey::UpdateInstallWinConfirm => {
            "Trình cài đặt sẽ mở và ứng dụng này sẽ đóng để hoàn tất cập nhật.\n\nTiếp tục?"
        }
        TextKey::UpdateInstallMacHint => {
            "Kéo Nexa vào thư mục Applications để thay bản cũ, rồi mở lại ứng dụng."
        }
        TextKey::UpdateChecking => "Đang kiểm tra cập nhật…",
        TextKey::UpdateUpToDate => "Bạn đang dùng phiên bản mới nhất",
        TextKey::UpdateCheckFailed => "Không kiểm tra được cập nhật",
        TextKey::UpdateAvailableShort => "Đã có bản cập nhật",
        TextKey::UpdateDownloadingShort => "Đang tải bản cập nhật…",
        TextKey::UpdateReadyShort => "Sẵn sàng cập nhật",
        TextKey::UpdateRestartToUpdate => "Khởi động lại để cập nhật",
        TextKey::UpdateInstallMacAction => "Mở bộ cài đặt…",
        TextKey::UpdateOpenAndQuitMac => "Mở bộ cài đặt & thoát Nexa",
        TextKey::UpdateOpenOnlyMac => "Chỉ mở bộ cài đặt",
        TextKey::UpdateReleaseNotesTitle => "Có gì mới trong phiên bản này",
        TextKey::UpdateVerifiedBadge => "Đã xác minh SHA-256",
        TextKey::UpdateBusyCannotRestart => {
            "Không thể cài đặt và khởi động lại khi đang có tác vụ chạy. Hãy dừng tác vụ trước."
        }
        TextKey::UpdateCheckNow => "Kiểm tra cập nhật",
        TextKey::UpdateRetry => "Thử lại",
        TextKey::UpdateDismiss => "Ẩn thông báo cập nhật",
        TextKey::UpdateDetailsBtn => "Xem chi tiết…",
        TextKey::UpdateDownloadFailedShort => "Tải cập nhật thất bại",

        // Dialogs
        TextKey::DlgConfirmPushTitle => "Xác nhận gửi dữ liệu thật",
        TextKey::MsgConfirmPushCreate => {
            "Thao tác này sẽ TẠO hồ sơ y tế THẬT trên hososuckhoe.com.vn.\n\nTiếp tục?"
        }
        TextKey::MsgConfirmPushUpdate => {
            "Thao tác này sẽ CẬP NHẬT hồ sơ y tế THẬT trên hososuckhoe.com.vn.\n\nTiếp tục?"
        }
        TextKey::MsgConfirmPushDelete => {
            "Thao tác này sẽ XOÁ VĨNH VIỄN hồ sơ y tế trên hososuckhoe.com.vn.\n\nTiếp tục?"
        }
        TextKey::MsgNotValidatedWarn => "⚠ File này chưa được kiểm tra.\n\n",
        TextKey::BtnConfirmPush => "Xác nhận",
        TextKey::BtnCancel => "Hủy",
        TextKey::BtnOk => "OK",
        TextKey::BtnApply => "Áp dụng",
        TextKey::BtnClose => "Đóng",
        TextKey::BtnYes => "Có",
        TextKey::BtnNo => "Không",

        TextKey::DlgPrefsTitle => "Cài đặt",
        TextKey::TabGeneral => "Chung",
        TextKey::TabRecordDefaults => "Cài đặt hồ sơ",
        TextKey::GrpRunDefaults => "Cài đặt chạy mặc định (nạp khi khởi động)",
        TextKey::GrpAppSettings => "Ứng dụng",
        TextKey::LblDelayRows => "Độ trễ giữa các hàng (s):",
        TextKey::LblRowLimit => "Giới hạn hàng (0 = tất cả):",
        TextKey::ChkDryRunDefault => "Chạy thử mặc định (không gửi)",
        TextKey::ChkCheckUpdates => "Kiểm tra phiên bản mới khi khởi động",
        TextKey::TipCheckUpdates => {
            "Âm thầm hỏi GitHub về bản phát hành mới nhất mỗi lần mở. Tải về và cài đặt luôn cần bạn bấm để bắt đầu."
        }
        TextKey::ChkAutoPurge => "Xoá báo cáo cũ hơn thời hạn lưu trữ khi khởi động",
        TextKey::TipAutoPurge => {
            "Khi bật, mỗi lần khởi động sẽ xoá vĩnh viễn các thư mục báo cáo cũ hơn thời hạn lưu trữ (mặc định 90 ngày). Mặc định tắt."
        }
        TextKey::DlgAutoPurgeEnableTitle => "Bật tự động dọn dẹp?",
        TextKey::LblLanguage => "Ngôn ngữ:",
        TextKey::TipLanguage => "Đổi ngôn ngữ giao diện ngay lập tức.",
        TextKey::NoteRecordDefaults => {
            "Các giá trị này được gán vào mỗi hồ sơ tải lên khi cột Excel tương ứng bị trống hoặc thiếu. Giá trị từng hàng trong Excel luôn được ưu tiên."
        }
        TextKey::GrpRecordDefaults => "Giá trị mặc định của hồ sơ",
        TextKey::TipFacilityLocked => "Gắn theo tài khoản đang đăng nhập — không thể sửa tại đây.",
        TextKey::PhNotLoggedIn => "(chưa đăng nhập)",
        TextKey::BtnRestoreRunDefaults => "Khôi phục cài đặt chạy",
        TextKey::BtnRestoreRecordDefaults => "Khôi phục cài đặt hồ sơ",
        TextKey::MsgPrefsApplied => "Đã lưu cài đặt.",
        TextKey::DlgDiscardTitle => "Thay đổi chưa lưu",
        TextKey::MsgDiscardChanges => {
            "Bạn có thay đổi chưa lưu trong Cài đặt.\nBỏ các thay đổi này?"
        }
        TextKey::BtnDiscard => "Bỏ thay đổi",
        TextKey::BtnKeepEditing => "Tiếp tục chỉnh sửa",

        TextKey::GuideTitle => "Nexa — Hướng dẫn sử dụng",
        TextKey::LegalInfoTitle => "Nexa — Pháp lý & Bảo mật",
        TextKey::TabTerms => "Điều khoản sử dụng",
        TextKey::TabPrivacy => "Chính sách bảo mật",
        TextKey::TabSecurity => "Bảo mật",

        TextKey::SponsorTitle => "Ủng hộ Nexa",
        TextKey::SponsorIntro => {
            "Nếu Nexa giúp ích cho bạn, một chút ủng hộ sẽ giúp duy trì và phát triển ứng dụng miễn phí."
        }
        TextKey::SponsorMomoCaption => "Ví MoMo",
        TextKey::SponsorMomoDetails => "(quét mã QR bằng ứng dụng MoMo)",
        TextKey::SponsorThanks => "Cảm ơn bạn đã ủng hộ!",

        TextKey::DlgSupportTitle => "Xuất gói hỗ trợ",
        TextKey::MsgSupportIntro => {
            "Tạo tệp zip gồm nhật ký ứng dụng (đã che bí mật), cấu hình ánh xạ và thông tin phiên bản để gửi cho bộ phận hỗ trợ. Mã đăng nhập, hồ sơ đã lưu và cơ sở dữ liệu cục bộ (nexa.db) sẽ không bao giờ được đưa vào."
        }
        TextKey::ChkSupportEvents => {
            "Kèm nhật ký sự kiện của lần chạy gần nhất (có thể chứa mã bệnh nhân)"
        }
        TextKey::BtnExportSupport => "Lưu gói hỗ trợ…",

        TextKey::AboutTitle => "Về Nexa",
        TextKey::AboutDescription => {
            "Bộ công cụ máy tính để bàn dạng mô-đun cho tác vụ ngoại tuyến và tích hợp cổng dịch vụ an toàn."
        }
        TextKey::AboutOpenReleases => "Mở trang phát hành GitHub",
        TextKey::BtnReloadMapping => "Tải lại mapping",
        TextKey::BtnCopy => "Sao chép",

        // Theme & status bar
        TextKey::LblTheme => "Chế độ hiển thị",
        TextKey::ThemeSystem => "Hệ thống",
        TextKey::ThemeLight => "Sáng",
        TextKey::ThemeDark => "Tối",
        TextKey::TooltipCollapseSidebar => "Thu gọn thanh bên",
        TextKey::TooltipExpandSidebar => "Mở rộng thanh bên",
        TextKey::TooltipBack => "Quay lại",
        TextKey::TooltipForward => "Đi tới",
        TextKey::TooltipNewTab => "Mở thẻ",
        TextKey::NavGroupHelp => "Hỗ trợ & Pháp lý",
        TextKey::LblValidatedBadge => "Đã kiểm tra",
        TextKey::BtnLoadAutofilled => "Dùng file đã điền & Kiểm tra",

        // Safety switch & results
        TextKey::SafetyModeDryRun => "Chạy thử",
        TextKey::SafetyModeLive => "Gửi thật",
        TextKey::TabResultsTable => "Bảng kết quả",
        TextKey::TabEngineLogs => "Nhật ký",
        TextKey::TooltipSplitView => "Chế độ chia đôi Nhật ký / Bảng",
        TextKey::TooltipToggleInspector => "Ẩn/hiện chi tiết dòng",
        TextKey::InspectorTitle => "Chi tiết hàng",
        TextKey::InspectorNoSelection => "Chọn một hàng trong bảng để xem thông báo đầy đủ.",
        TextKey::InspectorDetailHeading => "Thông báo chi tiết",
        TextKey::InspectorCopyMessage => "Sao chép ghi chú",
        TextKey::InspectorCopyRow => "Sao chép dòng",
        TextKey::BtnCopyLog => "Sao chép nhật ký",

        // History search & filters
        TextKey::HistorySearchPlaceholder => "Tìm ngày, công cụ, thư mục chạy…",
        TextKey::HistoryFilterModeAll => "Chế độ: Tất cả",

        // Inline Settings
        TextKey::SettingsTitle => "Cài đặt",
        TextKey::SettingsSubtitle => "Tuỳ chỉnh giao diện, mặc định chạy lô và thông tin pháp lý.",
        TextKey::TabBatchDefaults => "Mặc định chạy lô",
        TextKey::TabLegalSupport => "Pháp lý & Hỗ trợ",
        TextKey::GrpAppearance => "Giao diện & Ngôn ngữ",
        TextKey::GrpMaintenance => "Ứng dụng & Bảo trì",
        TextKey::BtnOpenReportsFolder => "Mở thư mục báo cáo",
        TextKey::BtnPurgeOldReports => "Xoá báo cáo cũ…",
        TextKey::UnsavedChangesBanner => "Bạn có thay đổi chưa lưu.",
        TextKey::BtnSaveChanges => "Lưu thay đổi",
        TextKey::BtnDiscardChanges => "Bỏ thay đổi",
        TextKey::BtnRestoreDefaults => "Khôi phục mặc định",

        // Onboarding trust panel
        TextKey::LoginTrustDirectHttps => "Kết nối HTTPS trực tiếp tới api.hososuckhoe.com.vn",
        TextKey::LoginTrustKeychain => "Token phiên lưu an toàn trong Keychain hệ thống",
        TextKey::LoginTrustDryRunDefault => "Luôn mặc định Chạy thử an toàn",
        TextKey::LoginTrustFooter => "Không máy chủ trung gian · Không telemetry",

        // Module config, per-tool guide & unified Guide view
        TextKey::TabModuleConfig => "Cấu hình",
        TextKey::TooltipModuleGuide => "Hướng dẫn công cụ này",
        TextKey::NavGuide => "Hướng dẫn",
        TextKey::GuideTabCore => "Tổng quan & An toàn",
        TextKey::GuideSubtitle => "Tài liệu sử dụng chung và hướng dẫn chi tiết cho từng công cụ",
        TextKey::GuideEmptyTool => "Công cụ này chưa có hướng dẫn riêng.",
        TextKey::BtnOpenUpdateMapping => "Mở mapping cập nhật",
        TextKey::GrpMappingFiles => "Tệp cấu hình ánh xạ cột",
        TextKey::NoteMappingFiles => {
            "Mở trực tiếp file YAML của công cụ này để chỉnh tên cột Excel, hoặc tải lại sau khi sửa."
        }

        // Auth page refinements
        TextKey::LoginSwitchTitle => "Đổi tài khoản HSSK",
        TextKey::LoginErrEmptyUsername => "Nhập tên đăng nhập.",
        TextKey::LoginErrEmptyPassword => "Nhập mật khẩu.",
        TextKey::LoginErrEmptyOtp => "Nhập mã OTP từ tin nhắn SMS.",

        // Consequential action labels, View menu & interface scale
        TextKey::BtnConfirmPushCreate => "Tạo hồ sơ thật",
        TextKey::BtnConfirmPushUpdate => "Cập nhật hồ sơ thật",
        TextKey::BtnConfirmPushDelete => "Xoá hồ sơ thật",
        TextKey::BtnPurgeConfirm => "Xoá báo cáo",
        TextKey::BtnEnableAutoPurge => "Bật tự động xoá",
        TextKey::BtnInstallAndRestart => "Cài đặt & khởi động lại",
        TextKey::BtnLater => "Để sau",
        TextKey::MenuView => "Hiển thị",
        TextKey::MenuZoomIn => "Phóng to",
        TextKey::MenuZoomOut => "Thu nhỏ",
        TextKey::MenuZoomReset => "Kích thước thực",
        TextKey::MenuToggleSidebar => "Ẩn/hiện thanh bên",
        TextKey::LblUiZoom => "Tỷ lệ giao diện",
        TextKey::TipUiZoom => "Phóng to hoặc thu nhỏ toàn bộ giao diện (85%–135%).",
        TextKey::BtnZoomReset => "Đặt lại 100%",

        // Plain-language overhaul & hero/confirm/guidance keys
        TextKey::HeroDropTitle => "Chọn hoặc kéo thả file Excel để bắt đầu",
        TextKey::HeroDropSubtitle => {
            "Hỗ trợ .xlsx và .xlsm — bước kiểm tra và chạy thử luôn chạy ngoại tuyến an toàn."
        }
        TextKey::HeroRecentHeading => "File mở gần đây",
        TextKey::BtnDownloadTemplate => "Tải file mẫu…",
        TextKey::BtnOpenExcelFile => "Mở file Excel",
        TextKey::BtnRevalidate => "Kiểm tra lại",
        TextKey::BtnAdvancedOptions => "Tuỳ chọn nâng cao",
        TextKey::LblCanaryPresets => "Số dòng chạy nhanh:",
        TextKey::PresetAllRows => "Tất cả",
        TextKey::PresetOneRow => "1 dòng",
        TextKey::PresetFiveRows => "5 dòng",
        TextKey::BannerOfflineBlocker => {
            "Bạn đang ở chế độ ngoại tuyến — đăng nhập để gửi dữ liệu lên hệ thống."
        }
        TextKey::BtnSignInNow => "Đăng nhập…",
        TextKey::BtnSwitchToLive => "Chuyển sang Gửi thật…",
        TextKey::BtnLoadFailedRowsRetry => "Nạp file dòng lỗi để chạy lại",
        TextKey::HistoryLoadFailedRows => "Nạp dòng lỗi",
        TextKey::BtnOpenConfig => "Mở cấu hình",
        TextKey::ReadyValidationTitle => "Kiểm tra hợp lệ — sẵn sàng chạy thử",
        TextKey::ReadyValidationDesc => {
            "Không phát hiện lỗi định dạng. Hãy chạy thử ngoại tuyến trước khi gửi thật."
        }
        TextKey::ConfirmLblFile => "Tệp dữ liệu",
        TextKey::ConfirmLblRows => "Số dòng xử lý",
        TextKey::ConfirmLblFacility => "Cơ sở y tế",
        TextKey::ConfirmLblCheck => "Trạng thái kiểm tra",
        TextKey::ConfirmValDryRunPassed => "Đã chạy thử đạt",
        TextKey::ConfirmValValidatedOk => "Đã kiểm tra hợp lệ",
        TextKey::ConfirmValNotValidated => "Chưa kiểm tra",
        TextKey::InspectorGuidanceHeading => "Hướng dẫn xử lý",
        TextKey::GrpAdvancedYaml => "Cấu hình nâng cao (YAML)",
        TextKey::BtnShowAdvancedYaml => "Hiện tệp YAML",
        TextKey::BtnHideAdvancedYaml => "Ẩn tệp YAML",

        // Template generation & catalog sync feedback
        TextKey::MsgTemplateSavedPrefix => "Đã tạo mẫu Excel:",
        TextKey::CatalogStatusSyncedLive => "Đã đồng bộ danh mục mới nhất từ HSSK",
        TextKey::CatalogStatusCachedFresh => "Dùng danh mục đệm (< 24h)",
        TextKey::CatalogStatusOfflineSeed => "Dùng danh mục chuẩn tích hợp 2025",

        // Manage Tools view & disabled-tool History notice
        TextKey::ToolMgrSearchPlaceholder => "Tìm công cụ, lệnh CLI, quy trình…",
        TextKey::ToolMgrTabAll => "Tất cả",
        TextKey::ToolMgrTabEnabled => "Đang bật",
        TextKey::ToolMgrTabDisabled => "Đang tắt",
        TextKey::ToolMgrTabPinned => "Đã ghim",
        TextKey::ToolMgrCatAll => "Danh mục: Tất cả",
        TextKey::ToolMgrBadgeEnabled => "Đang bật",
        TextKey::ToolMgrBadgeDisabled => "Đã tắt",
        TextKey::ToolMgrBadgePinned => "Đã ghim",
        TextKey::ToolMgrTipBusyToggle => "Không thể tắt khi công cụ này đang chạy tác vụ.",
        TextKey::ToolMgrEmptyListTitle => "Không có công cụ phù hợp",
        TextKey::ToolMgrEmptyListDesc => "Thử xoá từ khoá tìm kiếm hoặc đổi bộ lọc danh mục.",
        TextKey::ToolMgrEmptyInspectorTitle => "Chọn một công cụ",
        TextKey::ToolMgrEmptyInspectorDesc => {
            "Chọn một công cụ ở danh sách bên trái để xem thông tin, xác thực và bảo trì."
        }
        TextKey::ToolMgrClearFilters => "Xoá bộ lọc",
        TextKey::ToolMgrBtnOpen => "Mở",
        TextKey::ToolMgrBtnPin => "Ghim",
        TextKey::ToolMgrBtnUnpin => "Bỏ ghim",
        TextKey::ToolMgrBtnMoveUp => "Di chuyển lên trong thanh bên",
        TextKey::ToolMgrBtnMoveDown => "Di chuyển xuống trong thanh bên",
        TextKey::ToolMgrBtnOpenGuide => "Mở hướng dẫn sử dụng",
        TextKey::ToolMgrOverflowTip => "Thêm tuỳ chọn",
        TextKey::ToolMgrSecCapabilities => "Khả năng & Quy trình",
        TextKey::ToolMgrLblCategory => "Danh mục",
        TextKey::ToolMgrLblConnectivity => "Kết nối",
        TextKey::ToolMgrValOffline => "Ngoại tuyến",
        TextKey::ToolMgrValNetwork => "Trực tuyến (HTTPS)",
        TextKey::ToolMgrValOfflineAndNetwork => "Ngoại tuyến & Trực tuyến",
        TextKey::ToolMgrLblCli => "Lệnh CLI",
        TextKey::ToolMgrTipCopyCli => "Sao chép lệnh CLI",
        TextKey::ToolMgrCopiedCli => "Đã sao chép lệnh CLI.",
        TextKey::ToolMgrLblWorkflows => "Quy trình",
        TextKey::ToolMgrNoWorkflows => "Công cụ đơn quy trình",
        TextKey::ToolMgrSecAuth => "Xác thực",
        TextKey::ToolMgrLblProvider => "Nhà cung cấp",
        TextKey::ToolMgrLblAuthStatus => "Trạng thái",
        TextKey::ToolMgrLblAccount => "Tài khoản / Cơ sở",
        TextKey::ToolMgrBtnSignIn => "Đăng nhập…",
        TextKey::ToolMgrBtnSwitchAccount => "Đổi tài khoản…",
        TextKey::ToolMgrBtnSignOut => "Đăng xuất",
        TextKey::ToolMgrSecMaintenance => "Bảo trì & Đặt lại",
        TextKey::ToolMgrLblCachedCatalogs => "Danh mục đệm",
        TextKey::ToolMgrLblKvEntries => "Mục cấu hình cục bộ",
        TextKey::ToolMgrLblConfigDir => "Thư mục cấu hình",
        TextKey::ToolMgrLblOutputDir => "Thư mục báo cáo",
        TextKey::ToolMgrTipCopyPath => "Sao chép đường dẫn",
        TextKey::ToolMgrTipOpenFolder => "Mở thư mục",
        TextKey::ToolMgrBtnClearCache => "Xoá bộ nhớ đệm",
        TextKey::ToolMgrBtnResetPrefs => "Đặt lại tuỳ chọn…",
        TextKey::ToolMgrResetDlgBody => {
            "Thao tác này sẽ xoá bộ nhớ đệm danh mục, tuỳ chọn riêng của công cụ và đặt lại trạng thái ghim/thứ tự thanh bên."
        }
        TextKey::ToolMgrResetDlgPreservedNote => {
            "Sổ cái chống trùng, lịch sử chạy và các tệp mapping*.yaml luôn được giữ nguyên."
        }
        TextKey::ToolMgrResetChkSession => "Đăng xuất luôn tài khoản đã lưu",
        TextKey::ToolMgrResetBtnConfirm => "Đặt lại tuỳ chọn",
        TextKey::HistNoticeToolDisabled => {
            "Công cụ sở hữu lượt chạy này đang bị tắt. Hãy bật lại để nạp tệp dòng lỗi."
        }
        TextKey::HistBtnEnableAndLoad => "Bật & Nạp",
        TextKey::HistoryNoMatchTitle => "Không có lượt chạy phù hợp",
        TextKey::HistoryNoMatchDesc => "Thử xoá từ khoá tìm kiếm hoặc đổi bộ lọc chế độ.",
        TextKey::HistoryBtnClearSearch => "Xoá tìm kiếm",
        TextKey::HistorySuffixFailed => "lỗi",
        TextKey::HistorySuffixSkipped => "bỏ qua",
        TextKey::HistoryMoreActionsTip => "Thao tác khác",
        TextKey::SettingsThemeDesc => "Theo hệ thống hoặc cố định giao diện Sáng / Tối.",
        TextKey::SettingsReportsTitle => "Thư mục báo cáo cục bộ",
        TextKey::SettingsReportsDesc => {
            "Quản lý các tệp results.xlsx và failed_rows.xlsx đã lưu trên máy."
        }
        TextKey::SettingsGuideDesc => {
            "Quy trình sử dụng Nexa, chế độ chạy thử, kiểm tra ngoại tuyến và tài liệu từng công cụ."
        }
        TextKey::SettingsBtnOpenGuide => "Mở hướng dẫn",
        TextKey::SettingsSupportDesc => {
            "Đóng gói nhật ký đã che toàn bộ token/mật khẩu cùng cấu hình YAML để gửi hỗ trợ."
        }
        TextKey::SettingsLegalDesc => {
            "Điều khoản sử dụng, Chính sách bảo mật và lưu trữ Keychain hệ thống."
        }
        TextKey::SettingsBtnViewDocuments => "Xem tài liệu…",
        TextKey::SettingsBtnVersionInfo => "Thông tin phiên bản…",
        TextKey::SettingsDefaultsRestored => "Đã khôi phục cài đặt chung mặc định.",
        TextKey::HsskOpenPortal => "Mở hososuckhoe.com.vn",
        TextKey::CfgMappingReloaded => "Đã tải lại cấu hình ánh xạ từ đĩa.",
        TextKey::ResultsExportCsvTitle => "Xuất kết quả ra CSV",
        TextKey::ResultsEmptyFilteredTitle => "Không có dòng phù hợp",
        TextKey::ResultsEmptyFilteredDesc => "Thử xoá từ khoá lọc hoặc đổi bộ lọc trạng thái.",
        TextKey::TipDropZoneSwitch => "Nhấp hoặc kéo thả file Excel để đổi tệp",
    }
}
