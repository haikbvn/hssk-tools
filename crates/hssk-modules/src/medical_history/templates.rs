//! Canonical health-examination create payload template and target sets.
//!
//! Preserves exact Vietnamese diacritics and wire structure from legacy `hssk-core`.

use serde_json::{Map, Value, json};

pub const NORMAL: &str = "Bình thường";

/// Organ/system description fields (20 fields) — all default to `normal` ("Bình thường").
pub const DESC_FIELDS: [&str; 20] = [
    "bodySkinDesc",
    "bodyOtherDesc",
    "heartDesc",
    "respiratoryDesc",
    "digestDesc",
    "urologyDesc",
    "nerveDesc",
    "osteoarthritisDesc",
    "endocrineDesc",
    "bloodDesc",
    "surgeryDesc",
    "maternityDesc",
    "earNoseThroatDesc",
    "toothDesc",
    "eyeDesc",
    "dermatologyDesc",
    "nutritionDesc",
    "motionDesc",
    "physicalDesc",
    "organsOtherDesc",
];

/// Cost fields (21 fields) — always null for a standard checkup.
pub const MONEY_FIELDS: [&str; 21] = [
    "testMoney",
    "radiologyMoney",
    "funcExplorationMoney",
    "drugMoney",
    "bloodMoney",
    "bloodProductMoney",
    "surgeryMoney",
    "tricksMoney",
    "materialMoney",
    "transferMoney",
    "examinalMoney",
    "bedOutMoney",
    "bedInMoney",
    "bedTemporaryMoney",
    "externalCapacityMoney",
    "otherSoucesMoney",
    "totalMoney",
    "totalMoneyInsurance",
    "insuranceMoney",
    "patientMoney",
    "patientPayTogetherMoney",
];

/// All 60 valid field names inside `medicalRecordInfo`.
pub const RECORD_INFO_TARGETS: [&str; 60] = [
    // identifiers / examination framing (11)
    "medicalRecordId",
    "patientId",
    "medicalIdentifierCode",
    "examinationDate",
    "finishExaminationDate",
    "treatmentDayNumber",
    "typeOfExamination",
    "reasonCode",
    "healthfacilitiesArriveId",
    "reasonsMedicalexamination",
    "symptoms",
    // organ/system descriptions (20)
    "bodySkinDesc",
    "bodyOtherDesc",
    "heartDesc",
    "respiratoryDesc",
    "digestDesc",
    "urologyDesc",
    "nerveDesc",
    "osteoarthritisDesc",
    "endocrineDesc",
    "bloodDesc",
    "surgeryDesc",
    "maternityDesc",
    "earNoseThroatDesc",
    "toothDesc",
    "eyeDesc",
    "dermatologyDesc",
    "nutritionDesc",
    "motionDesc",
    "physicalDesc",
    "organsOtherDesc",
    // diagnosis / treatment / facility (8)
    "diagnosesDischarge",
    "diagnosesDischargeList",
    "noteDisease",
    "treatmentDirection",
    "treatmentResultId",
    "dischargeStatusId",
    "healthfacilitiesId",
    "doctorName",
    // cost fields (21)
    "testMoney",
    "radiologyMoney",
    "funcExplorationMoney",
    "drugMoney",
    "bloodMoney",
    "bloodProductMoney",
    "surgeryMoney",
    "tricksMoney",
    "materialMoney",
    "transferMoney",
    "examinalMoney",
    "bedOutMoney",
    "bedInMoney",
    "bedTemporaryMoney",
    "externalCapacityMoney",
    "otherSoucesMoney",
    "totalMoney",
    "totalMoneyInsurance",
    "insuranceMoney",
    "patientMoney",
    "patientPayTogetherMoney",
];

/// All 15 valid field names inside `medicalPatientDetailInfo`.
pub const PATIENT_DETAIL_TARGETS: [&str; 15] = [
    "patientDetailId",
    "pulse",
    "temperature",
    "bloodPressureMax",
    "bloodPressureMin",
    "breath",
    "weight",
    "height",
    "bmi",
    "waistCircumference",
    "chestCircumference",
    "leftEyeGlasses",
    "leftEyeNoGlasses",
    "rightEyeGlasses",
    "rightEyeNoGlasses",
];

pub fn is_record_info_target(target: &str) -> bool {
    RECORD_INFO_TARGETS.contains(&target)
}

pub fn is_patient_detail_target(target: &str) -> bool {
    PATIENT_DETAIL_TARGETS.contains(&target)
}

pub fn is_valid_target(target: &str) -> bool {
    is_record_info_target(target) || is_patient_detail_target(target)
}

/// Build the canonical 60-field `medicalRecordInfo` template map.
pub fn record_info_template(normal: &str) -> Map<String, Value> {
    let mut info = Map::new();
    info.insert("medicalRecordId".into(), Value::Null);
    info.insert("patientId".into(), Value::Null);
    info.insert("medicalIdentifierCode".into(), Value::Null);
    info.insert("examinationDate".into(), Value::Null);
    info.insert("finishExaminationDate".into(), Value::Null);
    info.insert("treatmentDayNumber".into(), Value::String("1".into()));
    info.insert("typeOfExamination".into(), json!(100));
    info.insert("reasonCode".into(), json!(93));
    info.insert("healthfacilitiesArriveId".into(), Value::Null);
    info.insert(
        "reasonsMedicalexamination".into(),
        Value::String("Khám sức khoẻ".into()),
    );
    info.insert("symptoms".into(), Value::String("Không".into()));

    for f in DESC_FIELDS {
        info.insert(f.into(), Value::String(normal.to_string()));
    }

    info.insert(
        "diagnosesDischarge".into(),
        Value::String("0000 - Bình thường".into()),
    );
    info.insert(
        "diagnosesDischargeList".into(),
        json!(["0000 - Bình thường"]),
    );
    info.insert("noteDisease".into(), Value::String("Không".into()));
    info.insert(
        "treatmentDirection".into(),
        Value::String(normal.to_string()),
    );
    info.insert("treatmentResultId".into(), json!(3));
    info.insert("dischargeStatusId".into(), json!(1));
    info.insert("healthfacilitiesId".into(), Value::Null);
    info.insert("doctorName".into(), Value::Null);

    for f in MONEY_FIELDS {
        info.insert(f.into(), Value::Null);
    }

    info
}

/// Build the canonical 15-field `medicalPatientDetailInfo` template map.
pub fn patient_detail_template() -> Map<String, Value> {
    let mut detail = Map::new();
    for f in PATIENT_DETAIL_TARGETS {
        detail.insert(f.into(), Value::Null);
    }
    detail
}

/// Build the canonical full create payload with defaults.
pub fn default_payload(normal: &str) -> Value {
    let mut root = Map::new();
    root.insert(
        "medicalRecordInfo".into(),
        Value::Object(record_info_template(normal)),
    );
    root.insert(
        "medicalPatientDetailInfo".into(),
        Value::Object(patient_detail_template()),
    );
    root.insert("serviceList".into(), Value::Array(Vec::new()));
    root.insert("drugList".into(), Value::Array(Vec::new()));
    Value::Object(root)
}

/// Return a new map: `override_map` recursively merged onto a clone of `base`.
pub fn deep_merge(
    base: &Map<String, Value>,
    override_map: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = base.clone();
    for (key, val) in override_map {
        match (val, out.get(key)) {
            (Value::Object(ov_obj), Some(Value::Object(base_obj))) => {
                out.insert(key.clone(), Value::Object(deep_merge(base_obj, ov_obj)));
            }
            _ => {
                out.insert(key.clone(), val.clone());
            }
        }
    }
    out
}
