//! `RecordSchema` and zero-PII 9-key payload validation for `health-checkup`.

use std::collections::HashSet;

use serde_json::Value;

use hssk_platform::errors::HsskError;
use hssk_schema::schema::{
    ExampleVal, ExportSource, ExtraColumnKind, FieldDefault, FieldGroup, FieldKind, FieldMeta,
    FieldSection, RecordSchema, TemplateExtraColumn, TemplateSection, ValueShape,
    check_value_shape, field_by_api_path_from_fields, field_by_id_from_fields,
    format_validation_errors, patient_detail_targets_from_fields, payload_invalid_error,
    record_info_targets_from_fields, validate_object_fields,
};

#[allow(clippy::too_many_arguments)]
const fn str_field(
    id: &'static str,
    api_path: &'static str,
    section: FieldSection,
    group: FieldGroup,
    default_value: FieldDefault,
    label_vi: &'static str,
    label_en: &'static str,
    hint_vi: &'static str,
    examples: [ExampleVal; 2],
) -> FieldMeta {
    FieldMeta {
        id,
        api_path,
        section,
        group,
        kind: FieldKind::String,
        default_value,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi,
        label_en,
        hint_vi,
        range_label_vi: "",
        examples,
    }
}

const fn date_field(
    id: &'static str,
    api_path: &'static str,
    group: FieldGroup,
    label_vi: &'static str,
    label_en: &'static str,
    hint_vi: &'static str,
    examples: [ExampleVal; 2],
) -> FieldMeta {
    FieldMeta {
        id,
        api_path,
        section: FieldSection::RecordInfo,
        group,
        kind: FieldKind::Date,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi,
        label_en,
        hint_vi,
        range_label_vi: "",
        examples,
    }
}

const fn vital_int_field(
    api_path: &'static str,
    soft_range: Option<(f64, f64)>,
    label_vi: &'static str,
    label_en: &'static str,
    hint_vi: &'static str,
    range_label_vi: &'static str,
    examples: [ExampleVal; 2],
) -> FieldMeta {
    FieldMeta {
        id: api_path,
        api_path,
        section: FieldSection::PatientDetail,
        group: FieldGroup::Vitals,
        kind: FieldKind::Integer,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi,
        label_en,
        hint_vi,
        range_label_vi,
        examples,
    }
}

const fn vital_float_field(
    api_path: &'static str,
    soft_range: Option<(f64, f64)>,
    label_vi: &'static str,
    label_en: &'static str,
    hint_vi: &'static str,
    range_label_vi: &'static str,
    examples: [ExampleVal; 2],
) -> FieldMeta {
    FieldMeta {
        id: api_path,
        api_path,
        section: FieldSection::PatientDetail,
        group: FieldGroup::Vitals,
        kind: FieldKind::Float,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi,
        label_en,
        hint_vi,
        range_label_vi,
        examples,
    }
}

const fn organ_desc_field(
    api_path: &'static str,
    label_vi: &'static str,
    label_en: &'static str,
) -> FieldMeta {
    FieldMeta {
        id: api_path,
        api_path,
        section: FieldSection::RecordInfo,
        group: FieldGroup::OrganSystems,
        kind: FieldKind::String,
        default_value: FieldDefault::NormalText,
        is_desc: true,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi,
        label_en,
        hint_vi: "Để trống = 'Bình thường'.",
        range_label_vi: "",
        examples: [ExampleVal::NORMAL, ExampleVal::NORMAL],
    }
}

const fn organ_type_field(
    api_path: &'static str,
    label_vi: &'static str,
    label_en: &'static str,
) -> FieldMeta {
    FieldMeta {
        id: api_path,
        api_path,
        section: FieldSection::RecordInfo,
        group: FieldGroup::OrganSystems,
        kind: FieldKind::String,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi,
        label_en,
        hint_vi: "Phân loại 1–5 (hoặc I–V, Loại 1–5).",
        range_label_vi: "",
        examples: [ExampleVal::str("1"), ExampleVal::str("1")],
    }
}

const fn organ_doctor_field(
    api_path: &'static str,
    label_vi: &'static str,
    label_en: &'static str,
) -> FieldMeta {
    FieldMeta {
        id: api_path,
        api_path,
        section: FieldSection::RecordInfo,
        group: FieldGroup::OrganSystems,
        kind: FieldKind::String,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi,
        label_en,
        hint_vi: "Tên bác sĩ khám chuyên khoa (tuỳ chọn).",
        range_label_vi: "",
        examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
    }
}

const fn lab_field(
    api_path: &'static str,
    label_vi: &'static str,
    label_en: &'static str,
    examples: [ExampleVal; 2],
) -> FieldMeta {
    FieldMeta {
        id: api_path,
        api_path,
        section: FieldSection::RecordInfo,
        group: FieldGroup::LabAndImaging,
        kind: FieldKind::String,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi,
        label_en,
        hint_vi: "",
        range_label_vi: "",
        examples,
    }
}

/// Complete field schema metadata for `health-checkup` (including `medicalRecordId`, all 15
/// organ systems, all 15 per-specialty `*Doctor` fields, and all `labH01`..`labH39` targets).
pub static HEALTH_CHECKUP_FIELDS: [FieldMeta; 149] = [
    // ── AdminInfo (22) ───────────────────────────────────────────────────────
    FieldMeta {
        id: "medicalRecordId",
        api_path: "medicalRecordId",
        section: FieldSection::RecordInfo,
        group: FieldGroup::PatientId,
        kind: FieldKind::Integer,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::ListSummary,
        label_vi: "Mã hồ sơ",
        label_en: "Medical Record ID",
        hint_vi: "Mã hồ sơ khám sức khỏe trên hệ thống HSSK (hoặc dùng 'Tự điền Mã hồ sơ' từ hssk.db). Dùng cho chế độ Xoá.",
        range_label_vi: "",
        examples: [ExampleVal::int(388261169), ExampleVal::int(388261170)],
    },
    str_field(
        "identifier.citizenIdentification",
        "citizenIdentification",
        FieldSection::Identifier,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Số CCCD / Mã định danh",
        "Citizen ID",
        "Số CCCD 12 số hoặc mã định danh tra cứu bệnh nhân (bắt buộc).",
        [
            ExampleVal::str("001090012345"),
            ExampleVal::str("001188054321"),
        ],
    ),
    str_field(
        "patient.fullname",
        "fullname",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Họ và tên",
        "Full Name",
        "Họ tên đầy đủ có dấu (bắt buộc).",
        [
            ExampleVal::str("Nguyễn Văn An"),
            ExampleVal::str("Trần Thị Bình"),
        ],
    ),
    date_field(
        "patient.birthday",
        "birthday",
        FieldGroup::PatientId,
        "Ngày sinh",
        "Date of Birth",
        "Ngày sinh định dạng dd/mm/yyyy.",
        [
            ExampleVal::datetime(1990, 5, 15, 0, 0, 0),
            ExampleVal::datetime(1988, 10, 20, 0, 0, 0),
        ],
    ),
    str_field(
        "patient.genderId",
        "genderId",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Giới tính",
        "Gender",
        "1 / Nam / male hoặc 2 / Nữ / female.",
        [ExampleVal::str("Nam"), ExampleVal::str("Nữ")],
    ),
    str_field(
        "patient.personalPhoneNumber",
        "personalPhoneNumber",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Số điện thoại",
        "Phone Number",
        "Số điện thoại cá nhân.",
        [ExampleVal::str("0912345678"), ExampleVal::str("0987654321")],
    ),
    date_field(
        "patient.citizenIdentificationDate",
        "citizenIdentificationDate",
        FieldGroup::PatientId,
        "Ngày cấp CCCD",
        "ID Issue Date",
        "Ngày cấp CCCD định dạng dd/mm/yyyy.",
        [
            ExampleVal::datetime(2021, 4, 15, 0, 0, 0),
            ExampleVal::datetime(2022, 1, 10, 0, 0, 0),
        ],
    ),
    str_field(
        "patient.citizenIdentificationPlace",
        "citizenIdentificationPlace",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Nơi cấp CCCD",
        "ID Issue Place",
        "Cơ quan cấp CCCD.",
        [
            ExampleVal::str("Cục CSQLHC về TTXH"),
            ExampleVal::str("Cục CSQLHC về TTXH"),
        ],
    ),
    str_field(
        "patient.newCurrentProvinceId",
        "newCurrentProvinceId",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Tỉnh/TP hiện tại",
        "Current Province",
        "Tên hoặc mã Tỉnh/TP hiện tại (mô hình 2025).",
        [
            ExampleVal::str("Thành phố Hà Nội"),
            ExampleVal::str("Thành phố Hà Nội"),
        ],
    ),
    str_field(
        "patient.newCurrentWardId",
        "newCurrentWardId",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Phường/Xã hiện tại",
        "Current Ward",
        "Tên hoặc mã Phường/Xã hiện tại (mô hình 2025).",
        [
            ExampleVal::str("Phường Hoàn Kiếm"),
            ExampleVal::str("Phường Ba Đình"),
        ],
    ),
    str_field(
        "patient.currentAddress",
        "currentAddress",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Địa chỉ hiện tại",
        "Current Address",
        "Số nhà, đường, thôn/tổ dân phố hiện tại.",
        [
            ExampleVal::str("Số 10 Hàng Bài"),
            ExampleVal::str("Số 25 Đội Cấn"),
        ],
    ),
    str_field(
        "patient.newResidentProvinceId",
        "newResidentProvinceId",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Tỉnh/TP thường trú",
        "Resident Province",
        "Bỏ trống sẽ tự lấy theo Tỉnh/TP hiện tại khi tạo mới bệnh nhân.",
        [
            ExampleVal::str("Thành phố Hà Nội"),
            ExampleVal::str("Thành phố Hà Nội"),
        ],
    ),
    str_field(
        "patient.newResidentWardId",
        "newResidentWardId",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Phường/Xã thường trú",
        "Resident Ward",
        "Bỏ trống sẽ tự lấy theo Phường/Xã hiện tại khi tạo mới bệnh nhân.",
        [
            ExampleVal::str("Phường Hoàn Kiếm"),
            ExampleVal::str("Phường Ba Đình"),
        ],
    ),
    str_field(
        "patient.residentAddress",
        "residentAddress",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Địa chỉ thường trú",
        "Resident Address",
        "Bỏ trống sẽ tự lấy theo Địa chỉ hiện tại khi tạo mới bệnh nhân.",
        [
            ExampleVal::str("Số 10 Hàng Bài"),
            ExampleVal::str("Số 25 Đội Cấn"),
        ],
    ),
    str_field(
        "patient.jobId",
        "jobId",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Nghề nghiệp",
        "Occupation",
        "Tên hoặc mã nghề nghiệp theo danh mục HSSK.",
        [ExampleVal::str("Công chức"), ExampleVal::str("Kỹ sư")],
    ),
    str_field(
        "insurance.healthInsuranceNumber",
        "healthInsuranceNumber",
        FieldSection::RecordInfo,
        FieldGroup::PatientId,
        FieldDefault::None,
        "Số thẻ BHYT",
        "BHYT Number",
        "Số thẻ BHYT (tuỳ chọn).",
        [
            ExampleVal::str("DN4010123456789"),
            ExampleVal::str("DN4010987654321"),
        ],
    ),
    date_field(
        "recordInfo.examinationDate",
        "examinationDate",
        FieldGroup::VisitInfo,
        "Ngày khám",
        "Exam Date",
        "Ngày khám định dạng dd/mm/yyyy (bắt buộc).",
        [
            ExampleVal::datetime(2026, 6, 17, 0, 0, 0),
            ExampleVal::datetime(2026, 6, 17, 0, 0, 0),
        ],
    ),
    str_field(
        "recordInfo.examinationHour",
        "examinationHour",
        FieldSection::RecordInfo,
        FieldGroup::VisitInfo,
        FieldDefault::Fixed("08:00"),
        "Giờ khám",
        "Exam Hour",
        "Giờ khám (HH:mm). Mặc định: 08:00.",
        [ExampleVal::str("08:00"), ExampleVal::str("08:30")],
    ),
    str_field(
        "recordInfo.typeOfExamination",
        "typeOfExamination",
        FieldSection::RecordInfo,
        FieldGroup::VisitInfo,
        FieldDefault::Fixed("15"),
        "Hình thức khám",
        "Exam Type",
        "Mã hoặc tên hình thức khám. Mặc định: 15 (Khám sức khỏe định kỳ).",
        [ExampleVal::str("15"), ExampleVal::str("15")],
    ),
    str_field(
        "recordInfo.reasonCode",
        "reasonCode",
        FieldSection::RecordInfo,
        FieldGroup::VisitInfo,
        FieldDefault::None,
        "Đối tượng khám",
        "Exam Object",
        "Tên, mã hoặc ID đối tượng khám theo danh mục HSSK.",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    str_field(
        "recordInfo.reasonsMedicalexamination",
        "reasonsMedicalexamination",
        FieldSection::RecordInfo,
        FieldGroup::VisitInfo,
        FieldDefault::Fixed("Khám sức khỏe định kỳ"),
        "Lý do khám",
        "Exam Reason",
        "Mặc định: 'Khám sức khỏe định kỳ'.",
        [
            ExampleVal::str("Khám sức khỏe định kỳ"),
            ExampleVal::str("Khám sức khỏe định kỳ"),
        ],
    ),
    str_field(
        "recordInfo.healthfacilitiesId",
        "healthfacilitiesId",
        FieldSection::RecordInfo,
        FieldGroup::VisitInfo,
        FieldDefault::None,
        "Mã CSYT",
        "Facility ID",
        "Mã cơ sở y tế (tự động lấy theo tài khoản đăng nhập).",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    // ── PhysicalExam (21) ────────────────────────────────────────────────────
    vital_float_field(
        "height",
        Some((30.0, 250.0)),
        "Chiều cao",
        "Height",
        "Chiều cao (cm). Nhập 0 nếu không đo (sẽ gửi null).",
        "Chiều cao (cm)",
        [ExampleVal::float(170.0), ExampleVal::float(158.0)],
    ),
    vital_float_field(
        "weight",
        Some((1.0, 300.0)),
        "Cân nặng",
        "Weight",
        "Cân nặng (kg). Nhập 0 nếu không đo (sẽ gửi null).",
        "Cân nặng (kg)",
        [ExampleVal::float(65.0), ExampleVal::float(52.0)],
    ),
    vital_float_field(
        "bmi",
        None,
        "BMI",
        "BMI",
        "ĐỂ TRỐNG để tự tính từ cân nặng & chiều cao.",
        "",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    str_field(
        "patientDetail.physicalType",
        "physicalType",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Phân loại thể lực",
        "Physical Classification",
        "Phân loại 1–5 (hoặc I–V, Loại 1–5).",
        [ExampleVal::str("1"), ExampleVal::str("1")],
    ),
    vital_int_field(
        "pulse",
        Some((30.0, 220.0)),
        "Mạch",
        "Pulse",
        "Mạch (lần/phút).",
        "Mạch (lần/phút)",
        [ExampleVal::int(76), ExampleVal::int(72)],
    ),
    vital_float_field(
        "temperature",
        Some((34.0, 43.0)),
        "Nhiệt độ",
        "Temperature",
        "Nhiệt độ (°C).",
        "Nhiệt độ (°C)",
        [ExampleVal::float(36.6), ExampleVal::float(36.8)],
    ),
    vital_int_field(
        "bloodPressureMax",
        Some((60.0, 260.0)),
        "HA tối đa",
        "Systolic BP",
        "Huyết áp tâm thu (mmHg).",
        "HA tối đa (mmHg)",
        [ExampleVal::int(120), ExampleVal::int(110)],
    ),
    vital_int_field(
        "bloodPressureMin",
        Some((30.0, 160.0)),
        "HA tối thiểu",
        "Diastolic BP",
        "Huyết áp tâm trương (mmHg).",
        "HA tối thiểu (mmHg)",
        [ExampleVal::int(80), ExampleVal::int(70)],
    ),
    vital_int_field(
        "breath",
        Some((8.0, 60.0)),
        "Nhịp thở",
        "Respiratory Rate",
        "Nhịp thở (lần/phút).",
        "Nhịp thở (lần/phút)",
        [ExampleVal::int(18), ExampleVal::int(18)],
    ),
    vital_int_field(
        "heartBeat",
        Some((30.0, 220.0)),
        "Nhịp tim",
        "Heart Rate",
        "Nhịp tim (lần/phút).",
        "Nhịp tim (lần/phút)",
        [ExampleVal::int(76), ExampleVal::int(72)],
    ),
    vital_float_field(
        "spo2Score",
        Some((70.0, 100.0)),
        "SpO2",
        "SpO2",
        "Độ bão hoà oxy máu (%).",
        "SpO2 (%)",
        [ExampleVal::float(99.0), ExampleVal::float(98.0)],
    ),
    vital_float_field(
        "waistCircumference",
        None,
        "Vòng bụng",
        "Waist Circumference",
        "Vòng bụng (cm).",
        "",
        [ExampleVal::int(78), ExampleVal::int(68)],
    ),
    vital_float_field(
        "chestCircumference",
        None,
        "Vòng ngực",
        "Chest Circumference",
        "Vòng ngực (cm).",
        "",
        [ExampleVal::int(90), ExampleVal::int(82)],
    ),
    str_field(
        "patientDetail.rightEyeNoGlasses",
        "rightEyeNoGlasses",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Thị lực mắt phải (không kính)",
        "Right Eye (No Glasses)",
        "Thị lực mắt phải không kính (VD: 10/10).",
        [ExampleVal::str("10/10"), ExampleVal::str("10/10")],
    ),
    str_field(
        "patientDetail.leftEyeNoGlasses",
        "leftEyeNoGlasses",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Thị lực mắt trái (không kính)",
        "Left Eye (No Glasses)",
        "Thị lực mắt trái không kính (VD: 10/10).",
        [ExampleVal::str("10/10"), ExampleVal::str("10/10")],
    ),
    str_field(
        "patientDetail.rightEyeGlasses",
        "rightEyeGlasses",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Thị lực mắt phải (có kính)",
        "Right Eye (Glasses)",
        "Thị lực mắt phải có kính (VD: 10/10).",
        [ExampleVal::str("10/10"), ExampleVal::str("10/10")],
    ),
    str_field(
        "patientDetail.leftEyeGlasses",
        "leftEyeGlasses",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Thị lực mắt trái (có kính)",
        "Left Eye (Glasses)",
        "Thị lực mắt trái có kính (VD: 10/10).",
        [ExampleVal::str("10/10"), ExampleVal::str("10/10")],
    ),
    str_field(
        "patientDetail.leftEarSpeakDis",
        "leftEarSpeakDis",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Thính lực tai trái (nói thường)",
        "Left Ear (Normal Speech)",
        "Khoảng cách nghe nói thường tai trái (VD: 5m).",
        [ExampleVal::str("5m"), ExampleVal::str("5m")],
    ),
    str_field(
        "patientDetail.leftEarWhisperDis",
        "leftEarWhisperDis",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Thính lực tai trái (nói thầm)",
        "Left Ear (Whisper)",
        "Khoảng cách nghe nói thầm tai trái (VD: 5m).",
        [ExampleVal::str("5m"), ExampleVal::str("5m")],
    ),
    str_field(
        "patientDetail.rightEarSpeakDis",
        "rightEarSpeakDis",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Thính lực tai phải (nói thường)",
        "Right Ear (Normal Speech)",
        "Khoảng cách nghe nói thường tai phải (VD: 5m).",
        [ExampleVal::str("5m"), ExampleVal::str("5m")],
    ),
    str_field(
        "patientDetail.rightEarWhisperDis",
        "rightEarWhisperDis",
        FieldSection::PatientDetail,
        FieldGroup::Vitals,
        FieldDefault::None,
        "Thính lực tai phải (nói thầm)",
        "Right Ear (Whisper)",
        "Khoảng cách nghe nói thầm tai phải (VD: 5m).",
        [ExampleVal::str("5m"), ExampleVal::str("5m")],
    ),
    // ── ClinicalExam: History & 15 Organ Systems (50) ────────────────────────
    str_field(
        "recordInfo.personalHistory",
        "personalHistory",
        FieldSection::RecordInfo,
        FieldGroup::OrganSystems,
        FieldDefault::Fixed("Không"),
        "Tiền sử bản thân",
        "Personal History",
        "Tiền sử bệnh bản thân.",
        [ExampleVal::str("Không"), ExampleVal::str("Không")],
    ),
    str_field(
        "recordInfo.familyHistory",
        "familyHistory",
        FieldSection::RecordInfo,
        FieldGroup::OrganSystems,
        FieldDefault::Fixed("Không"),
        "Tiền sử gia đình",
        "Family History",
        "Tiền sử bệnh gia đình.",
        [ExampleVal::str("Không"), ExampleVal::str("Không")],
    ),
    organ_desc_field("heartDesc", "Tuần hoàn", "Cardiovascular"),
    organ_type_field("heartType", "Phân loại tuần hoàn", "Cardiovascular Grade"),
    organ_doctor_field("heartDoctor", "Bác sĩ tuần hoàn", "Cardiovascular Doctor"),
    organ_desc_field("respiratoryDesc", "Hô hấp", "Respiratory"),
    organ_type_field("respiratoryType", "Phân loại hô hấp", "Respiratory Grade"),
    organ_doctor_field("respiratoryDoctor", "Bác sĩ hô hấp", "Respiratory Doctor"),
    organ_desc_field("digestDesc", "Tiêu hóa", "Digestive"),
    organ_type_field("digestType", "Phân loại tiêu hóa", "Digestive Grade"),
    organ_doctor_field("digestDoctor", "Bác sĩ tiêu hóa", "Digestive Doctor"),
    organ_desc_field("urologyDesc", "Thận - Tiết niệu", "Urology"),
    organ_type_field("urologyType", "Phân loại thận - tiết niệu", "Urology Grade"),
    organ_doctor_field("urologyDoctor", "Bác sĩ thận - tiết niệu", "Urology Doctor"),
    organ_desc_field("osteoarthritisDesc", "Cơ xương khớp", "Musculoskeletal"),
    organ_type_field(
        "osteoarthritisType",
        "Phân loại cơ xương khớp",
        "Musculoskeletal Grade",
    ),
    str_field(
        "recordInfo.osteoarthritisResult",
        "osteoarthritisResult",
        FieldSection::RecordInfo,
        FieldGroup::OrganSystems,
        FieldDefault::None,
        "Kết quả cơ xương khớp",
        "Musculoskeletal Result",
        "Kết luận/ghi chú cơ xương khớp (tuỳ chọn).",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    organ_doctor_field(
        "osteoarthritisDoctor",
        "Bác sĩ cơ xương khớp",
        "Musculoskeletal Doctor",
    ),
    organ_desc_field("nerveDesc", "Thần kinh", "Neurology"),
    organ_type_field("nerveType", "Phân loại thần kinh", "Neurology Grade"),
    organ_doctor_field("nerveDoctor", "Bác sĩ thần kinh", "Neurology Doctor"),
    organ_desc_field("mentalDesc", "Tâm thần", "Psychiatry"),
    organ_type_field("mentalType", "Phân loại tâm thần", "Psychiatry Grade"),
    organ_doctor_field("mentalDoctor", "Bác sĩ tâm thần", "Psychiatry Doctor"),
    organ_desc_field("endocrineDesc", "Nội tiết", "Endocrine"),
    organ_type_field("endocrineType", "Phân loại nội tiết", "Endocrine Grade"),
    organ_doctor_field("endocrineDoctor", "Bác sĩ nội tiết", "Endocrine Doctor"),
    organ_desc_field("bloodDesc", "Máu (lâm sàng)", "Hematology"),
    organ_type_field("bloodType", "Phân loại máu", "Hematology Grade"),
    organ_doctor_field("bloodDoctor", "Bác sĩ huyết học", "Hematology Doctor"),
    organ_desc_field("surgeryDesc", "Ngoại khoa", "Surgery"),
    organ_type_field("surgeryType", "Phân loại ngoại khoa", "Surgery Grade"),
    organ_doctor_field("surgeryDoctor", "Bác sĩ ngoại khoa", "Surgery Doctor"),
    organ_desc_field("maternityDesc", "Sản phụ khoa", "Obstetrics & Gynecology"),
    organ_type_field(
        "maternityType",
        "Phân loại sản phụ khoa",
        "Obstetrics & Gynecology Grade",
    ),
    organ_doctor_field(
        "maternityDoctor",
        "Bác sĩ sản phụ khoa",
        "Obstetrics & Gynecology Doctor",
    ),
    organ_desc_field("eyeDesc", "Mắt", "Ophthalmology"),
    organ_type_field("eyeType", "Phân loại mắt", "Ophthalmology Grade"),
    organ_doctor_field("eyeDoctor", "Bác sĩ mắt", "Ophthalmology Doctor"),
    organ_desc_field("earNoseThroatDesc", "Tai mũi họng", "ENT"),
    organ_type_field("earNoseThroatType", "Phân loại tai mũi họng", "ENT Grade"),
    organ_doctor_field("earNoseThroatDoctor", "Bác sĩ tai mũi họng", "ENT Doctor"),
    organ_desc_field("toothDesc", "Răng hàm mặt", "Dental"),
    str_field(
        "recordInfo.upperJawDesc",
        "upperJawDesc",
        FieldSection::RecordInfo,
        FieldGroup::OrganSystems,
        FieldDefault::None,
        "Hàm trên",
        "Upper Jaw",
        "Mô tả khám hàm trên (bỏ trống nếu không tách riêng).",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    str_field(
        "recordInfo.lowerJawDesc",
        "lowerJawDesc",
        FieldSection::RecordInfo,
        FieldGroup::OrganSystems,
        FieldDefault::None,
        "Hàm dưới",
        "Lower Jaw",
        "Mô tả khám hàm dưới (bỏ trống nếu không tách riêng).",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    organ_type_field("toothType", "Phân loại răng hàm mặt", "Dental Grade"),
    organ_doctor_field("toothDoctor", "Bác sĩ răng hàm mặt", "Dental Doctor"),
    organ_desc_field("dermatologyDesc", "Da liễu", "Dermatology"),
    organ_type_field("dermatologyType", "Phân loại da liễu", "Dermatology Grade"),
    organ_doctor_field("dermatologyDoctor", "Bác sĩ da liễu", "Dermatology Doctor"),
    // ── ClinicalExam: Blood & Labs / Imaging (45) ────────────────────────────
    lab_field(
        "bloodAbo",
        "Nhóm máu ABO",
        "Blood Group ABO",
        [ExampleVal::str("O"), ExampleVal::str("A")],
    ),
    lab_field(
        "bloodRh",
        "Nhóm máu Rh",
        "Blood Group Rh",
        [ExampleVal::str("Rh+"), ExampleVal::str("Rh+")],
    ),
    lab_field(
        "labH01",
        "XN Hồng cầu (H01)",
        "RBC (H01)",
        [ExampleVal::str("4.8"), ExampleVal::str("4.3")],
    ),
    lab_field(
        "labH02",
        "XN Bạch cầu (H02)",
        "WBC (H02)",
        [ExampleVal::str("6.5"), ExampleVal::str("7.1")],
    ),
    lab_field(
        "labH03",
        "XN Tiểu cầu (H03)",
        "PLT (H03)",
        [ExampleVal::str("240"), ExampleVal::str("260")],
    ),
    lab_field(
        "labH04",
        "XN Huyết sắc tố (H04)",
        "Hemoglobin (H04)",
        [ExampleVal::str("145"), ExampleVal::str("128")],
    ),
    lab_field(
        "labH05",
        "XN Hematocrit (H05)",
        "Hematocrit (H05)",
        [ExampleVal::str("42"), ExampleVal::str("39")],
    ),
    lab_field(
        "labH06",
        "XN Đường máu Glucose (H06)",
        "Glucose (H06)",
        [ExampleVal::str("5.1"), ExampleVal::str("4.9")],
    ),
    lab_field(
        "labH07",
        "XN Ure (H07)",
        "Urea (H07)",
        [ExampleVal::str("4.5"), ExampleVal::str("4.2")],
    ),
    lab_field(
        "labH08",
        "XN Creatinin (H08)",
        "Creatinine (H08)",
        [ExampleVal::str("78"), ExampleVal::str("65")],
    ),
    lab_field(
        "labH09",
        "XN AST/GOT (H09)",
        "AST/GOT (H09)",
        [ExampleVal::str("24"), ExampleVal::str("20")],
    ),
    lab_field(
        "labH10",
        "XN ALT/GPT (H10)",
        "ALT/GPT (H10)",
        [ExampleVal::str("22"), ExampleVal::str("18")],
    ),
    lab_field(
        "labH11",
        "XN Acid Uric (H11)",
        "Uric Acid (H11)",
        [ExampleVal::str("320"), ExampleVal::str("260")],
    ),
    lab_field(
        "labH12",
        "XN Cholesterol TP (H12)",
        "Total Cholesterol (H12)",
        [ExampleVal::str("4.4"), ExampleVal::str("4.2")],
    ),
    lab_field(
        "labH13",
        "XN Triglycerid (H13)",
        "Triglyceride (H13)",
        [ExampleVal::str("1.3"), ExampleVal::str("1.1")],
    ),
    lab_field(
        "labH14",
        "XN HDL-C (H14)",
        "HDL-C (H14)",
        [ExampleVal::str("1.4"), ExampleVal::str("1.5")],
    ),
    lab_field(
        "labH15",
        "XN LDL-C (H15)",
        "LDL-C (H15)",
        [ExampleVal::str("2.4"), ExampleVal::str("2.2")],
    ),
    lab_field(
        "labH16",
        "XN GGT (H16)",
        "GGT (H16)",
        [ExampleVal::str("25"), ExampleVal::str("21")],
    ),
    lab_field(
        "labH17",
        "XN HbA1c (H17)",
        "HbA1c (H17)",
        [ExampleVal::str("5.4"), ExampleVal::str("5.2")],
    ),
    lab_field(
        "labH18",
        "XN HBsAg (H18)",
        "HBsAg (H18)",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH19",
        "XN Anti-HBs (H19)",
        "Anti-HBs (H19)",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH20",
        "XN Anti-HCV (H20)",
        "Anti-HCV (H20)",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH21",
        "XN HIV (H21)",
        "HIV (H21)",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH22",
        "XN RPR/Giang mai (H22)",
        "RPR (H22)",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH23",
        "NT Tỷ trọng (H23)",
        "Urine Specific Gravity (H23)",
        [ExampleVal::str("1.015"), ExampleVal::str("1.015")],
    ),
    lab_field(
        "labH24",
        "NT pH (H24)",
        "Urine pH (H24)",
        [ExampleVal::str("6.0"), ExampleVal::str("6.5")],
    ),
    lab_field(
        "labH25",
        "NT Bạch cầu (H25)",
        "Urine Leukocytes (H25)",
        [ExampleVal::str("Âm tính"), ExampleVal::str("Âm tính")],
    ),
    lab_field(
        "labH26",
        "NT Nitrit (H26)",
        "Urine Nitrite (H26)",
        [ExampleVal::str("Âm tính"), ExampleVal::str("Âm tính")],
    ),
    lab_field(
        "labH27",
        "NT Protein (H27)",
        "Urine Protein (H27)",
        [ExampleVal::str("Âm tính"), ExampleVal::str("Âm tính")],
    ),
    lab_field(
        "labH28",
        "NT Glucose (H28)",
        "Urine Glucose (H28)",
        [ExampleVal::str("Âm tính"), ExampleVal::str("Âm tính")],
    ),
    lab_field(
        "labH29",
        "NT Ketone (H29)",
        "Urine Ketones (H29)",
        [ExampleVal::str("Âm tính"), ExampleVal::str("Âm tính")],
    ),
    lab_field(
        "labH30",
        "NT Urobilinogen (H30)",
        "Urine Urobilinogen (H30)",
        [
            ExampleVal::str("Bình thường"),
            ExampleVal::str("Bình thường"),
        ],
    ),
    lab_field(
        "labH31",
        "NT Hồng cầu (H31)",
        "Urine Blood (H31)",
        [ExampleVal::str("Âm tính"), ExampleVal::str("Âm tính")],
    ),
    lab_field(
        "labH32",
        "XN khác (H32)",
        "Lab H32",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH33",
        "XN khác (H33)",
        "Lab H33",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH34",
        "XN khác (H34)",
        "Lab H34",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH35",
        "XN khác (H35)",
        "Lab H35",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH36",
        "XN khác (H36)",
        "Lab H36",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "labH37",
        "CĐHA X-quang tim phổi (H37)",
        "Chest X-Ray (H37)",
        [ExampleVal::NORMAL, ExampleVal::NORMAL],
    ),
    lab_field(
        "labH38",
        "CĐHA Siêu âm ổ bụng (H38)",
        "Abdominal Ultrasound (H38)",
        [ExampleVal::NORMAL, ExampleVal::NORMAL],
    ),
    lab_field(
        "labH39",
        "TDCN Điện tâm đồ (H39)",
        "ECG (H39)",
        [
            ExampleVal::str("Nhịp xoang đều"),
            ExampleVal::str("Nhịp xoang đều"),
        ],
    ),
    lab_field(
        "otherTestName",
        "XN khác - Tên",
        "Other Lab Name",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "otherTestValue",
        "XN khác - Kết quả",
        "Other Lab Result",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "otherImageName",
        "CĐHA khác - Tên",
        "Other Imaging Name",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    lab_field(
        "otherImageValue",
        "CĐHA khác - Kết quả",
        "Other Imaging Result",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    // ── Conclusion (11) ──────────────────────────────────────────────────────
    str_field(
        "recordInfo.diseases",
        "diseases",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Mã bệnh ICD-10",
        "ICD-10 Codes",
        "Mã ICD-10 (VD: Z00.0). Nhiều mã phân tách bằng ';' hoặc xuống dòng (bắt buộc).",
        [ExampleVal::str("Z00.0"), ExampleVal::str("Z00.0")],
    ),
    str_field(
        "recordInfo.healthType",
        "healthType",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Phân loại sức khỏe",
        "Health Classification",
        "Phân loại 1–5 (hoặc I–V, Loại 1–5) (bắt buộc).",
        [ExampleVal::str("1"), ExampleVal::str("1")],
    ),
    str_field(
        "recordInfo.reasonHealth",
        "reasonHealth",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Lý do phân loại sức khỏe",
        "Classification Reason",
        "Ghi chú lý do phân loại sức khoẻ.",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    str_field(
        "recordInfo.preliminaryDiagnosis",
        "preliminaryDiagnosis",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Chẩn đoán sơ bộ",
        "Preliminary Diagnosis",
        "Chẩn đoán sơ bộ.",
        [ExampleVal::NORMAL, ExampleVal::NORMAL],
    ),
    str_field(
        "recordInfo.concludesDisease",
        "concludesDisease",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Kết luận bệnh",
        "Disease Conclusion",
        "Kết luận bệnh lý.",
        [
            ExampleVal::str("Đủ sức khỏe làm việc"),
            ExampleVal::str("Đủ sức khỏe làm việc"),
        ],
    ),
    str_field(
        "recordInfo.conclusionDiseaseRisk",
        "conclusionDiseaseRisk",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Kết luận nguy cơ bệnh",
        "Disease Risk Conclusion",
        "Kết luận nguy cơ bệnh nghề nghiệp / mãn tính.",
        [ExampleVal::str("Không"), ExampleVal::str("Không")],
    ),
    str_field(
        "recordInfo.otherConclusionDesc",
        "otherConclusionDesc",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Kết luận khác",
        "Other Conclusion",
        "Ghi chú kết luận khác.",
        [ExampleVal::EMPTY, ExampleVal::EMPTY],
    ),
    str_field(
        "recordInfo.inspectionResults",
        "inspectionResults",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Đề nghị / Tái khám",
        "Recommendations / Follow-up",
        "Đề nghị hoặc hẹn tái khám.",
        [
            ExampleVal::str("Khám định kỳ hàng năm"),
            ExampleVal::str("Khám định kỳ hàng năm"),
        ],
    ),
    str_field(
        "recordInfo.treatmentDirection",
        "treatmentDirection",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Hướng xử trí / Điều trị",
        "Treatment Direction",
        "Hướng xử trí và điều trị.",
        [ExampleVal::NORMAL, ExampleVal::NORMAL],
    ),
    str_field(
        "recordInfo.doctorName",
        "doctorName",
        FieldSection::RecordInfo,
        FieldGroup::Diagnosis,
        FieldDefault::None,
        "Bác sĩ kết luận",
        "Concluding Doctor",
        "Tên bác sĩ kết luận hồ sơ (bắt buộc).",
        [
            ExampleVal::str("BS. Nguyễn Thị Hoa"),
            ExampleVal::str("BS. Nguyễn Thị Hoa"),
        ],
    ),
    date_field(
        "recordInfo.finishExaminationDate",
        "finishExaminationDate",
        FieldGroup::Diagnosis,
        "Ngày kết thúc khám",
        "Finish Date",
        "Ngày/giờ kết thúc khám (mặc định 17:00:00, phải >= Ngày khám).",
        [
            ExampleVal::datetime(2026, 6, 17, 17, 0, 0),
            ExampleVal::datetime(2026, 6, 17, 17, 0, 0),
        ],
    ),
];

const EXTRA_COLUMNS: [TemplateExtraColumn; 1] = [TemplateExtraColumn {
    header: "STT",
    section: TemplateSection::AdminInfo,
    kind: ExtraColumnKind::AutoSequence,
    width: 7.0,
    required: false,
}];

const TOP_LEVEL_KEYS: [&str; 9] = [
    "medicalRecordId",
    "medicalRecords",
    "diseases",
    "medicalRecordsBodyParts",
    "medicalPatientDetails",
    "formKhamCanLamSang",
    "formDonThuoc",
    "patientInfo",
    "patientInsuranceInfo",
];

const MEDICAL_RECORDS_WIRE_SHAPES: [(&str, ValueShape); 41] = [
    ("weight", ValueShape::Numeric),
    ("height", ValueShape::Numeric),
    ("physicalType", ValueShape::IdCode),
    ("healthfacilitiesId", ValueShape::IdCode),
    ("examinationDate", ValueShape::Text),
    ("examinationHour", ValueShape::Text),
    ("typeOfExamination", ValueShape::IdCode),
    ("reasonCode", ValueShape::IdCode),
    ("reasonsMedicalexamination", ValueShape::Text),
    ("personalHistory", ValueShape::Text),
    ("familyHistory", ValueShape::Text),
    ("heartType", ValueShape::IdCode),
    ("respiratoryType", ValueShape::IdCode),
    ("digestType", ValueShape::IdCode),
    ("urologyType", ValueShape::IdCode),
    ("osteoarthritisType", ValueShape::IdCode),
    ("osteoarthritisResult", ValueShape::Text),
    ("nerveType", ValueShape::IdCode),
    ("mentalType", ValueShape::IdCode),
    ("endocrineType", ValueShape::IdCode),
    ("bloodType", ValueShape::IdCode),
    ("surgeryType", ValueShape::IdCode),
    ("maternityType", ValueShape::IdCode),
    ("eyeType", ValueShape::IdCode),
    ("earNoseThroatType", ValueShape::IdCode),
    ("toothType", ValueShape::IdCode),
    ("dermatologyType", ValueShape::IdCode),
    ("bloodAbo", ValueShape::Text),
    ("bloodRh", ValueShape::IdCode),
    ("healthType", ValueShape::IdCode),
    ("reasonHealth", ValueShape::Text),
    ("isOccupationalDisease", ValueShape::Bool),
    ("preliminaryDiagnosis", ValueShape::Text),
    ("concludesDisease", ValueShape::Text),
    ("conclusionDiseaseRisk", ValueShape::Text),
    ("otherConclusionDesc", ValueShape::Text),
    ("occupationalRiskId", ValueShape::IdCode),
    ("inspectionResults", ValueShape::Text),
    ("treatmentDirection", ValueShape::Text),
    ("doctorName", ValueShape::Text),
    ("finishExaminationDate", ValueShape::Text),
];

const MEDICAL_PATIENT_DETAILS_WIRE_SHAPES: [(&str, ValueShape); 21] = [
    ("pulse", ValueShape::Numeric),
    ("temperature", ValueShape::Numeric),
    ("bloodPressureMax", ValueShape::Numeric),
    ("bloodPressureMin", ValueShape::Numeric),
    ("breath", ValueShape::Numeric),
    ("heartBeat", ValueShape::Numeric),
    ("spo2Score", ValueShape::Numeric),
    ("weight", ValueShape::Numeric),
    ("height", ValueShape::Numeric),
    ("bmi", ValueShape::Numeric),
    ("waistCircumference", ValueShape::Numeric),
    ("chestCircumference", ValueShape::Numeric),
    ("physicalType", ValueShape::IdCode),
    ("rightEyeNoGlasses", ValueShape::Text),
    ("leftEyeNoGlasses", ValueShape::Text),
    ("rightEyeGlasses", ValueShape::Text),
    ("leftEyeGlasses", ValueShape::Text),
    ("leftEarSpeakDis", ValueShape::Text),
    ("leftEarWhisperDis", ValueShape::Text),
    ("rightEarSpeakDis", ValueShape::Text),
    ("rightEarWhisperDis", ValueShape::Text),
];

/// [`RecordSchema`] implementation for the `health-checkup` module.
#[derive(Debug, Default, Clone, Copy)]
pub struct HealthCheckupSchema;

pub static HEALTH_CHECKUP_SCHEMA: HealthCheckupSchema = HealthCheckupSchema;

impl RecordSchema for HealthCheckupSchema {
    fn module_id(&self) -> &'static str {
        "health-checkup"
    }

    fn fields(&self) -> &'static [FieldMeta] {
        &HEALTH_CHECKUP_FIELDS
    }

    fn record_info_targets(&self) -> HashSet<&'static str> {
        let mut set = record_info_targets_from_fields(&HEALTH_CHECKUP_FIELDS);
        set.extend(["physicalType", "weight", "height"]);
        set
    }

    fn patient_detail_targets(&self) -> HashSet<&'static str> {
        patient_detail_targets_from_fields(&HEALTH_CHECKUP_FIELDS)
    }

    fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
        field_by_id_from_fields(&HEALTH_CHECKUP_FIELDS, id)
    }

    fn validate_payload(&self, payload: &Value) -> Result<(), HsskError> {
        validate_payload(payload)
    }

    fn template_extra_columns(&self, include_context: bool) -> &'static [TemplateExtraColumn] {
        if include_context { &EXTRA_COLUMNS } else { &[] }
    }

    fn template_section_for(&self, target: &str) -> TemplateSection {
        match target {
            "medicalRecordId"
            | "examinationDate"
            | "examinationHour"
            | "typeOfExamination"
            | "reasonCode"
            | "reasonsMedicalexamination"
            | "healthfacilitiesId" => TemplateSection::AdminInfo,
            "diseases"
            | "healthType"
            | "reasonHealth"
            | "preliminaryDiagnosis"
            | "concludesDisease"
            | "conclusionDiseaseRisk"
            | "otherConclusionDesc"
            | "inspectionResults"
            | "treatmentDirection"
            | "doctorName"
            | "finishExaminationDate" => TemplateSection::Conclusion,
            _ => {
                let field = field_by_api_path_from_fields(&HEALTH_CHECKUP_FIELDS, target)
                    .or_else(|| self.field_by_id(target));
                match field.map(|f| f.group) {
                    Some(FieldGroup::PatientId) => TemplateSection::AdminInfo,
                    Some(FieldGroup::Vitals) => TemplateSection::PhysicalExam,
                    Some(FieldGroup::Diagnosis | FieldGroup::Costs) => TemplateSection::Conclusion,
                    _ => TemplateSection::ClinicalExam,
                }
            }
        }
    }

    fn template_column_width(&self, target: &str) -> Option<f64> {
        match target {
            "medicalRecordId" => Some(18.0),
            "citizenIdentification" | "healthInsuranceNumber" => Some(21.0),
            "fullname" | "citizenIdentificationPlace" | "currentAddress" | "residentAddress" => {
                Some(24.0)
            }
            "birthday" | "citizenIdentificationDate" | "examinationDate" => Some(16.0),
            "finishExaminationDate" => Some(20.0),
            "diseases" => Some(18.0),
            _ => None,
        }
    }
}

/// Zero-PII payload validation gate for `health-checkup` 9-key create DTO payloads.
pub fn validate_payload(payload: &Value) -> Result<(), HsskError> {
    let Some(root) = payload.as_object() else {
        return Err(payload_invalid_error(
            "(root): Input should be a valid dictionary",
        ));
    };

    let mut errors: Vec<String> = Vec::new();

    for key in root.keys() {
        if !TOP_LEVEL_KEYS.contains(&key.as_str()) {
            errors.push(format!("{key}: Extra inputs are not permitted"));
        }
    }

    match root.get("medicalRecordId") {
        None => errors.push("medicalRecordId: Field required".to_string()),
        Some(val) => {
            if let Some(reason) = check_value_shape(ValueShape::IdCode, val) {
                errors.push(format!("medicalRecordId: {reason}"));
            }
        }
    }

    match root.get("medicalRecords") {
        None => errors.push("medicalRecords: Field required".to_string()),
        Some(Value::Object(rec)) => {
            validate_object_fields(
                "medicalRecords",
                rec,
                &MEDICAL_RECORDS_WIRE_SHAPES,
                &mut errors,
            );
        }
        Some(_) => errors.push("medicalRecords: Input should be a valid dictionary".to_string()),
    }

    match root.get("medicalPatientDetails") {
        None => errors.push("medicalPatientDetails: Field required".to_string()),
        Some(Value::Object(det)) => {
            validate_object_fields(
                "medicalPatientDetails",
                det,
                &MEDICAL_PATIENT_DETAILS_WIRE_SHAPES,
                &mut errors,
            );
        }
        Some(_) => {
            errors.push("medicalPatientDetails: Input should be a valid dictionary".to_string())
        }
    }

    match root.get("diseases") {
        None => errors.push("diseases: Field required".to_string()),
        Some(Value::Array(items)) => {
            for (idx, item) in items.iter().enumerate() {
                let Some(obj) = item.as_object() else {
                    errors.push(format!(
                        "diseases[{idx}]: Input should be a valid dictionary"
                    ));
                    continue;
                };
                for k in ["icd10Id", "codeVi", "nameVi"] {
                    if !obj.contains_key(k) {
                        errors.push(format!("diseases[{idx}].{k}: Field required"));
                    }
                }
            }
        }
        Some(_) => errors.push("diseases: Input should be a valid list".to_string()),
    }

    match root.get("medicalRecordsBodyParts") {
        None => errors.push("medicalRecordsBodyParts: Field required".to_string()),
        Some(Value::Array(items)) => {
            for (idx, item) in items.iter().enumerate() {
                let Some(obj) = item.as_object() else {
                    errors.push(format!(
                        "medicalRecordsBodyParts[{idx}]: Input should be a valid dictionary"
                    ));
                    continue;
                };
                for k in ["bodyPartName", "indexName"] {
                    if !obj.contains_key(k) {
                        errors.push(format!(
                            "medicalRecordsBodyParts[{idx}].{k}: Field required"
                        ));
                    }
                }
            }
        }
        Some(_) => errors.push("medicalRecordsBodyParts: Input should be a valid list".to_string()),
    }

    match root.get("formKhamCanLamSang") {
        None => errors.push("formKhamCanLamSang: Field required".to_string()),
        Some(Value::Object(cls)) => {
            for k in ["bloodAbo", "bloodRh"] {
                if !cls.contains_key(k) {
                    errors.push(format!("formKhamCanLamSang.{k}: Field required"));
                }
            }
            for k in [
                "CBCS",
                "bloodChemistrys",
                "immunitys",
                "urines",
                "otherTests",
                "serviceImages",
            ] {
                match cls.get(k) {
                    None => errors.push(format!("formKhamCanLamSang.{k}: Field required")),
                    Some(Value::Array(_)) => {}
                    Some(_) => errors.push(format!(
                        "formKhamCanLamSang.{k}: Input should be a valid list"
                    )),
                }
            }
        }
        Some(_) => {
            errors.push("formKhamCanLamSang: Input should be a valid dictionary".to_string())
        }
    }

    match root.get("formDonThuoc") {
        None => errors.push("formDonThuoc: Field required".to_string()),
        Some(Value::Array(_)) => {}
        Some(_) => errors.push("formDonThuoc: Input should be a valid list".to_string()),
    }

    for obj_key in ["patientInfo", "patientInsuranceInfo"] {
        match root.get(obj_key) {
            None => errors.push(format!("{obj_key}: Field required")),
            Some(Value::Object(_)) => {}
            Some(_) => errors.push(format!("{obj_key}: Input should be a valid dictionary")),
        }
    }

    if !errors.is_empty() {
        return Err(payload_invalid_error(format_validation_errors(&errors)));
    }

    Ok(())
}
