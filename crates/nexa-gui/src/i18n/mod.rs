mod en;
mod keys;
mod vi;

use nexa_platform::errors::{AuthError, MappingResolveError};
use nexa_platform::events::{
    EventParams, Language, LogEvent, MessageCode, Msg, RowStatus, param_is_truthy,
    param_joined_repr, param_text, render_en_parts, render_status_en,
};

#[cfg(test)]
pub use keys::ALL_TEXT_KEYS;
pub use keys::TextKey;

/// Translate a [`TextKey`] into the requested [`Language`].
pub fn tr(lang: Language, key: TextKey) -> &'static str {
    match lang {
        Language::Vi => vi::tr_vi(key),
        Language::En => en::tr_en(key),
    }
}

/// Translated label for a `defaults.medicalRecordInfo` key (falling back to the raw key).
pub fn record_field_label(key: &str, lang: Language) -> String {
    let translated = match (lang, key) {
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
        (Language::Vi, "examinationHour") => Some("Giờ khám mặc định"),
        (Language::En, "examinationHour") => Some("Default examination time"),
        (Language::Vi, "healthType") => Some("Phân loại sức khoẻ mặc định"),
        (Language::En, "healthType") => Some("Default health classification"),
        (Language::Vi, "physicalType") => Some("Phân loại thể lực mặc định"),
        (Language::En, "physicalType") => Some("Default physical classification"),
        (Language::Vi, "preliminaryDiagnosis") => Some("Chẩn đoán sơ bộ mặc định"),
        (Language::En, "preliminaryDiagnosis") => Some("Default preliminary diagnosis"),
        (Language::Vi, "concludesDisease") => Some("Kết luận bệnh mặc định"),
        (Language::En, "concludesDisease") => Some("Default disease conclusion"),
        (Language::Vi, "conclusionDiseaseRisk") => Some("Kết luận nguy cơ mặc định"),
        (Language::En, "conclusionDiseaseRisk") => Some("Default disease risk conclusion"),
        (Language::Vi, "otherConclusionDesc") => Some("Kết luận khác mặc định"),
        (Language::En, "otherConclusionDesc") => Some("Default other conclusion"),
        (Language::Vi, "inspectionResults") => Some("Đề nghị / tái khám mặc định"),
        (Language::En, "inspectionResults") => Some("Default follow-up recommendation"),
        (Language::Vi, "diseases") => Some("Mã ICD-10 mặc định"),
        (Language::En, "diseases") => Some("Default ICD-10 codes"),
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

/// Format a [`MappingResolveError`] into a localized user-facing message.
pub fn format_mapping_error(lang: Language, err: &MappingResolveError) -> String {
    match (lang, err) {
        (Language::Vi, MappingResolveError::UnknownModule { module_id }) => {
            format!("Không tìm thấy phân hệ '{module_id}'.")
        }
        (Language::En, MappingResolveError::UnknownModule { module_id }) => {
            format!("Unknown module '{module_id}'.")
        }
        (Language::Vi, MappingResolveError::NotFound { path }) => {
            format!("Không tìm thấy file mapping tại: {path}")
        }
        (Language::En, MappingResolveError::NotFound { path }) => {
            format!("Mapping file not found at: {path}")
        }
        (Language::Vi, MappingResolveError::Invalid { module_id, detail }) => {
            format!("Cấu hình mapping của phân hệ '{module_id}' không hợp lệ: {detail}")
        }
        (Language::En, MappingResolveError::Invalid { module_id, detail }) => {
            format!("Invalid mapping for module '{module_id}': {detail}")
        }
        (Language::Vi, MappingResolveError::Io { module_id, detail }) => {
            format!("Không thể đọc/ghi file mapping cho phân hệ '{module_id}': {detail}")
        }
        (Language::En, MappingResolveError::Io { module_id, detail }) => {
            format!("Failed to read or write mapping for module '{module_id}': {detail}")
        }
    }
}

/// Format an [`AuthError`] concisely and actionably for the GUI alert banner.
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

/// Bilingual renderer for `nexa_platform::events::Msg`.
pub fn render_msg(msg: &Msg, lang: Language) -> String {
    render_parts(Some(msg.code), &msg.params, msg.detail.as_deref(), lang)
}

/// Bilingual renderer for `nexa_platform::events::LogEvent`.
pub fn render_log(ev: &LogEvent, lang: Language) -> String {
    render_parts(ev.code, &ev.params, ev.detail.as_deref(), lang)
}

/// Join multiple row outcome messages with `"; "`.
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
        MessageCode::RowFacilityMismatch => {
            let excel = param_text(params, "excel");
            let account = param_text(params, "account");
            match lang {
                Language::Vi => format!(
                    "Mã CSKCB trong Excel ('{excel}') không khớp với tài khoản đang đăng nhập ('{account}')"
                ),
                Language::En => format!(
                    "Facility code in Excel ('{excel}') does not match signed-in account ('{account}')"
                ),
            }
        }
        MessageCode::RowNoPatient => {
            let query = param_text(params, "query");
            match lang {
                Language::Vi => format!("không tìm thấy bệnh nhân với {query}"),
                Language::En => format!("no patient found for {query}"),
            }
        }
        MessageCode::RowUnverifiedPatient => {
            let query = param_text(params, "query");
            match lang {
                Language::Vi => format!(
                    "kết quả tìm kiếm cho {query} không khớp chính xác mã định danh trả về"
                ),
                Language::En => format!(
                    "search candidate(s) for {query} did not match echoed identifiers"
                ),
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
        MessageCode::RowUncertainOutcome => match lang {
            Language::Vi => {
                if d.is_empty() {
                    "Không xác định được kết quả gửi — hãy kiểm tra trên website xem hồ sơ đã tồn tại chưa trước khi gửi lại".to_string()
                } else {
                    format!(
                        "Không xác định được kết quả gửi ({d}) — hãy kiểm tra trên website xem hồ sơ đã tồn tại chưa trước khi gửi lại"
                    )
                }
            }
            Language::En => {
                if d.is_empty() {
                    "Send outcome uncertain — verify on the website whether the record exists before re-sending".to_string()
                } else {
                    format!(
                        "Send outcome uncertain ({d}) — verify on the website whether the record exists before re-sending"
                    )
                }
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
        MessageCode::RowSearchFailed | MessageCode::Passthrough => unreachable!(),
    }
}

/// Bilingual status label matching `tests/golden/vi_messages_golden.json`.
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
    use nexa_platform::events::render_en;
    use serde_json::{Value, json};
    use std::collections::HashSet;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn all_text_keys_non_empty_in_vi_and_en() {
        let mut seen = HashSet::new();
        for &key in ALL_TEXT_KEYS {
            assert!(
                seen.insert(key),
                "duplicate TextKey in ALL_TEXT_KEYS: {key:?}"
            );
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
    fn all_text_keys_have_typographic_ellipsis_and_no_stale_branding_or_ledger_ref() {
        for &key in ALL_TEXT_KEYS {
            for lang in [Language::Vi, Language::En] {
                let text = tr(lang, key);
                assert!(
                    !text.contains("..."),
                    "use single ellipsis '…' instead of '...' in {key:?} ({lang:?}): {text:?}"
                );
                assert!(
                    !text.contains("ledger.jsonl"),
                    "stale 'ledger.jsonl' reference in {key:?} ({lang:?}): {text:?}"
                );
                assert!(
                    !text.contains("HSSK Tools"),
                    "stale 'HSSK Tools' branding in {key:?} ({lang:?}): {text:?}"
                );
                assert!(
                    !text.contains("hssk.db"),
                    "stale 'hssk.db' reference in {key:?} ({lang:?}): {text:?}"
                );
            }
        }
    }

    #[test]
    fn live_start_button_labels_have_no_warning_glyph_or_all_caps() {
        for key in [
            TextKey::BtnStartCreateLive,
            TextKey::BtnStartUpdateLive,
            TextKey::BtnStartDeleteLive,
        ] {
            for lang in [Language::Vi, Language::En] {
                let text = tr(lang, key);
                assert!(
                    !text.contains('⚠'),
                    "{key:?} ({lang:?}) must not contain '⚠': {text:?}"
                );
                assert!(
                    text != text.to_uppercase() && text.chars().any(|c| c.is_lowercase()),
                    "{key:?} ({lang:?}) must not be ALL CAPS: {text:?}"
                );
            }
        }
    }

    #[test]
    fn mapping_resolve_error_translates_in_vi_and_en() {
        let errs = [
            MappingResolveError::UnknownModule {
                module_id: "unknown-mod".into(),
            },
            MappingResolveError::NotFound {
                path: "/tmp/missing.yaml".into(),
            },
            MappingResolveError::Invalid {
                module_id: "health-checkup".into(),
                detail: "bad yaml".into(),
            },
            MappingResolveError::Io {
                module_id: "health-checkup".into(),
                detail: "permission denied".into(),
            },
        ];
        for err in &errs {
            assert!(!format_mapping_error(Language::Vi, err).trim().is_empty());
            assert!(!format_mapping_error(Language::En, err).trim().is_empty());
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
        ];

        let messages = doc["messages"].as_object().expect("messages map");
        assert_eq!(messages.len(), 33);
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

        let facility_mismatch = Msg::new(MessageCode::RowFacilityMismatch)
            .with("excel", "99999")
            .with("account", "27084");
        assert_eq!(
            render_msg(&facility_mismatch, Language::Vi),
            "Mã CSKCB trong Excel ('99999') không khớp với tài khoản đang đăng nhập ('27084')"
        );
        assert_eq!(
            render_msg(&facility_mismatch, Language::En),
            "Facility code in Excel ('99999') does not match signed-in account ('27084')"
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

    #[test]
    fn record_field_label_translates_health_checkup_default_keys() {
        let keys = [
            "examinationHour",
            "healthType",
            "physicalType",
            "preliminaryDiagnosis",
            "concludesDisease",
            "conclusionDiseaseRisk",
            "otherConclusionDesc",
            "inspectionResults",
            "diseases",
        ];
        for key in keys {
            for lang in [Language::Vi, Language::En] {
                let label = record_field_label(key, lang);
                assert_ne!(label, key, "missing translation for {key} ({lang:?})");
                assert!(!label.trim().is_empty());
            }
        }
    }
}
