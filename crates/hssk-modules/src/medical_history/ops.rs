//! [`BatchOperation`] implementations for `medical-history`: Create, Update, and Delete.

use serde_json::{Value, json};

use hssk_jobs::operation::{BatchMode, BatchOperation, CoercedRow, PreparedRow, SendOutcome};
use hssk_platform::api::adapters::DriftTracker;
use hssk_platform::api::transport::DynTransport;
use hssk_platform::auth::ProfileData;
use hssk_platform::errors::HsskError;
use hssk_platform::events::{LogEvent, MessageCode, Msg, RowStatus};
use hssk_schema::excel::coerce::check_row_facility_mismatch;
use hssk_schema::excel::reader::{RawRow, make_dedup_key};
use hssk_schema::mapping::MappingConfig;

use crate::medical_history::{api, builder, update_builder};

fn raw_cell_trimmed(row: &CoercedRow, col: &str) -> Option<String> {
    row.raw
        .get(col)
        .map(|c| c.to_raw_string().trim().to_string())
        .filter(|s| !s.is_empty())
}

fn dedup_key_from_coerced(mapping: &MappingConfig, row: &CoercedRow) -> String {
    let id = raw_cell_trimmed(row, &mapping.identifier.column).or_else(|| row.identifier());
    let date_col = mapping
        .columns
        .iter()
        .find_map(|(col, spec)| (spec.target == "examinationDate").then_some(col.as_str()));
    let dt = date_col
        .and_then(|c| raw_cell_trimmed(row, c))
        .or_else(|| row.exam_date());
    make_dedup_key(id.as_deref(), dt.as_deref())
}

fn extract_detail_meta(detail: &Value) -> (Option<Value>, String) {
    let container = detail
        .get("medicalRecordInfo")
        .and_then(Value::as_object)
        .or_else(|| detail.get("medicalRecords").and_then(Value::as_object))
        .or_else(|| detail.as_object());

    let Some(map) = container else {
        return (None, String::new());
    };

    let existing_facility_id = map
        .get("healthfacilitiesId")
        .filter(|v| !v.is_null())
        .cloned();
    let who = map
        .get("doctorName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    (existing_facility_id, who)
}

fn is_abort_error(err: &HsskError) -> bool {
    matches!(
        err,
        HsskError::BatchCancelled | HsskError::AuthExpired(_) | HsskError::RateLimited(_)
    )
}

/// [`BatchOperation`] for creating new health-examination records (`medical-history`).
pub struct MedicalHistoryCreateOp {
    mapping: MappingConfig,
    payload_base: Value,
    profile: Option<ProfileData>,
    drift_tracker: DriftTracker,
    logged_first_search: bool,
}

impl MedicalHistoryCreateOp {
    pub fn new(mapping: MappingConfig, profile: Option<ProfileData>) -> Self {
        let payload_base = builder::prepare_base(&mapping);
        Self {
            mapping,
            payload_base,
            profile,
            drift_tracker: DriftTracker::new(),
            logged_first_search: false,
        }
    }
}

#[async_trait::async_trait]
impl BatchOperation for MedicalHistoryCreateOp {
    fn module_id(&self) -> &'static str {
        "medical-history"
    }

    fn mode(&self) -> BatchMode {
        BatchMode::Create
    }

    fn uses_ledger(&self) -> bool {
        true
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        row.dedup_key(&self.mapping)
    }

    async fn prepare_row(
        &mut self,
        row: &CoercedRow,
        transport: DynTransport<'_>,
    ) -> Result<PreparedRow, HsskError> {
        let identifier = row.identifier();
        let dedup_key = dedup_key_from_coerced(&self.mapping, row);

        let Some(ident_str) = identifier.as_deref() else {
            return Ok(PreparedRow::early(
                row.row_index,
                None,
                dedup_key,
                RowStatus::Invalid,
                vec![Msg::new(MessageCode::RowIdBlank)],
            ));
        };

        if let Some(mismatch_msg) = check_row_facility_mismatch(
            row,
            self.profile
                .as_ref()
                .and_then(|p| p.healthfacilities_id.as_deref()),
        ) {
            return Ok(PreparedRow::early(
                row.row_index,
                identifier,
                dedup_key,
                RowStatus::Invalid,
                vec![mismatch_msg],
            ));
        }

        let mut logs: Vec<LogEvent> = Vec::new();
        let mut drift_logs: Vec<LogEvent> = Vec::new();
        let mut artifacts: Vec<(String, Value)> = Vec::new();
        let mut last_raw: Option<Value> = None;

        let resolved_res = {
            let mut raw_cb = |data: &Value| {
                last_raw = Some(data.clone());
                if !self.logged_first_search {
                    self.logged_first_search = true;
                    artifacts.push(("first_search_response.json".to_string(), data.clone()));
                    logs.push(LogEvent::new(Some(MessageCode::LogFirstSearchSaved)));
                }
            };
            let mut drift_cb = |detail: &str| {
                if let Some(ev) = self.drift_tracker.record_if_new(api::SEARCH_PATH, detail) {
                    drift_logs.push(ev);
                }
            };

            api::resolve_patient(
                transport,
                ident_str,
                &self.mapping.search,
                Some(&mut raw_cb),
                Some(&mut drift_cb),
            )
            .await
        };
        logs.extend(drift_logs);

        let resolved = match resolved_res {
            Ok(r) => r,
            Err(err) if is_abort_error(&err) => return Err(err),
            Err(HsskError::PatientNotFound { message, msg }) => {
                if let Some(raw_val) = last_raw {
                    let name = format!("search_response_row_{}.json", row.row_index);
                    artifacts.push((name.clone(), raw_val));
                    logs.push(
                        LogEvent::new(Some(MessageCode::LogSearchSavedRow))
                            .with("row", row.row_index as u64)
                            .with("filename", name),
                    );
                }
                let m =
                    msg.unwrap_or_else(|| Msg::new(MessageCode::Passthrough).with_detail(message));
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::NoPatient,
                    vec![m],
                )
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
            Err(HsskError::MultiMatch { message, msg, .. }) => {
                if let Some(raw_val) = last_raw {
                    let name = format!("search_response_row_{}.json", row.row_index);
                    artifacts.push((name.clone(), raw_val));
                    logs.push(
                        LogEvent::new(Some(MessageCode::LogSearchSavedRow))
                            .with("row", row.row_index as u64)
                            .with("filename", name),
                    );
                }
                let m =
                    msg.unwrap_or_else(|| Msg::new(MessageCode::Passthrough).with_detail(message));
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::MultiMatch,
                    vec![m],
                )
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
            Err(HsskError::ApiError { message, .. }) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Failed,
                    vec![Msg::new(MessageCode::RowSearchFailed).with_detail(message)],
                )
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
            Err(other) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Failed,
                    vec![Msg::new(MessageCode::RowSearchFailed).with_detail(other.to_string())],
                )
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
        };

        let pid = resolved.patient_id;
        let payload_res = builder::build(
            row,
            &self.payload_base,
            pid.clone(),
            resolved.medical_identifier_code.as_deref(),
            self.profile.as_ref(),
        )
        .and_then(|p| {
            builder::ensure_facility_resolved(&p)?;
            Ok(p)
        });

        let payload = match payload_res {
            Ok(p) => p,
            Err(HsskError::PayloadInvalid { msg, .. }) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Invalid,
                    vec![msg],
                )
                .with_patient_id(Some(pid))
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
            Err(other) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Invalid,
                    vec![Msg::new(MessageCode::Passthrough).with_detail(other.to_string())],
                )
                .with_patient_id(Some(pid))
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
        };

        Ok(
            PreparedRow::ready(row.row_index, identifier, dedup_key, payload)
                .with_patient_id(Some(pid))
                .with_who(resolved.fullname.unwrap_or_default())
                .with_logs(logs)
                .with_artifacts(artifacts),
        )
    }

    async fn execute_send(
        &mut self,
        prepared: &PreparedRow,
        transport: DynTransport<'_>,
    ) -> Result<SendOutcome, HsskError> {
        let (rid, resp) = api::create_exam(transport, &prepared.payload).await?;
        Ok(SendOutcome {
            record_id: rid,
            detail: Some(resp),
            ..Default::default()
        })
    }
}

/// [`BatchOperation`] for updating existing health-examination records (`medical-history`).
pub struct MedicalHistoryUpdateOp {
    mapping: MappingConfig,
    payload_base: Value,
    profile: Option<ProfileData>,
    drift_tracker: DriftTracker,
}

impl MedicalHistoryUpdateOp {
    pub fn new(mapping: MappingConfig, profile: Option<ProfileData>) -> Self {
        let payload_base = builder::prepare_base(&mapping);
        Self {
            mapping,
            payload_base,
            profile,
            drift_tracker: DriftTracker::new(),
        }
    }
}

#[async_trait::async_trait]
impl BatchOperation for MedicalHistoryUpdateOp {
    fn module_id(&self) -> &'static str {
        "medical-history"
    }

    fn mode(&self) -> BatchMode {
        BatchMode::Update
    }

    fn uses_ledger(&self) -> bool {
        false
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        row.dedup_key(&self.mapping)
    }

    async fn prepare_row(
        &mut self,
        row: &CoercedRow,
        transport: DynTransport<'_>,
    ) -> Result<PreparedRow, HsskError> {
        let identifier = row.identifier();
        let dedup_key = dedup_key_from_coerced(&self.mapping, row);

        let Some(medical_record_id) = row
            .values
            .get("medicalRecordId")
            .filter(|v| !v.is_null())
            .cloned()
        else {
            return Ok(PreparedRow::early(
                row.row_index,
                identifier,
                dedup_key,
                RowStatus::Invalid,
                vec![Msg::new(MessageCode::RowRecordIdBlank)],
            ));
        };

        let detail = match api::fetch_record_detail(transport, &medical_record_id).await {
            Ok(d) => d,
            Err(err) if is_abort_error(&err) => return Err(err),
            Err(err) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Failed,
                    vec![Msg::new(MessageCode::RowFetchDetailFailed).with_detail(err.to_string())],
                )
                .with_record_id(Some(medical_record_id)));
            }
        };

        let mut logs: Vec<LogEvent> = Vec::new();
        let (patient_id, mic) = {
            let mut drift_cb = |d: &str| {
                if let Some(ev) = self.drift_tracker.record_if_new(api::DETAIL_PATH, d) {
                    logs.push(ev);
                }
            };
            api::extract_patient_ref(&detail, Some(&mut drift_cb))
        };
        let (existing_facility_id, who) = extract_detail_meta(&detail);

        let payload_res = update_builder::build_update(
            row,
            &self.mapping,
            patient_id.clone().unwrap_or(Value::Null),
            medical_record_id.clone(),
            mic.as_deref(),
            self.profile.as_ref(),
            existing_facility_id.as_ref(),
            Some(&self.payload_base),
        )
        .and_then(|p| {
            builder::ensure_facility_resolved(&p)?;
            Ok(p)
        });

        let payload = match payload_res {
            Ok(p) => p,
            Err(HsskError::PayloadInvalid { msg, .. }) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Invalid,
                    vec![msg],
                )
                .with_patient_id(patient_id)
                .with_record_id(Some(medical_record_id))
                .with_logs(logs));
            }
            Err(other) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Invalid,
                    vec![Msg::new(MessageCode::Passthrough).with_detail(other.to_string())],
                )
                .with_patient_id(patient_id)
                .with_record_id(Some(medical_record_id))
                .with_logs(logs));
            }
        };

        Ok(
            PreparedRow::ready(row.row_index, identifier, dedup_key, payload)
                .with_patient_id(patient_id)
                .with_record_id(Some(medical_record_id))
                .with_who(who)
                .with_logs(logs),
        )
    }

    async fn execute_send(
        &mut self,
        prepared: &PreparedRow,
        transport: DynTransport<'_>,
    ) -> Result<SendOutcome, HsskError> {
        let (rid, resp) = api::update_record(transport, &prepared.payload).await?;
        Ok(SendOutcome {
            record_id: rid,
            detail: Some(resp),
            ..Default::default()
        })
    }
}

/// [`BatchOperation`] for deleting existing health-examination records (`medical-history`).
pub struct MedicalHistoryDeleteOp {
    mapping: MappingConfig,
    drift_tracker: DriftTracker,
}

impl MedicalHistoryDeleteOp {
    pub fn new(mapping: MappingConfig) -> Self {
        Self {
            mapping,
            drift_tracker: DriftTracker::new(),
        }
    }
}

#[async_trait::async_trait]
impl BatchOperation for MedicalHistoryDeleteOp {
    fn module_id(&self) -> &'static str {
        "medical-history"
    }

    fn mode(&self) -> BatchMode {
        BatchMode::Delete
    }

    fn uses_ledger(&self) -> bool {
        false
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        row.dedup_key(&self.mapping)
    }

    async fn prepare_row(
        &mut self,
        row: &CoercedRow,
        transport: DynTransport<'_>,
    ) -> Result<PreparedRow, HsskError> {
        let identifier = row.identifier();
        let dedup_key = dedup_key_from_coerced(&self.mapping, row);

        let Some(medical_record_id) = row
            .values
            .get("medicalRecordId")
            .filter(|v| !v.is_null())
            .cloned()
        else {
            return Ok(PreparedRow::early(
                row.row_index,
                identifier,
                dedup_key,
                RowStatus::Invalid,
                vec![Msg::new(MessageCode::RowRecordIdBlank)],
            ));
        };

        let detail = match api::fetch_record_detail(transport, &medical_record_id).await {
            Ok(d) => d,
            Err(err) if is_abort_error(&err) => return Err(err),
            Err(err) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Failed,
                    vec![Msg::new(MessageCode::RowFetchDetailFailed).with_detail(err.to_string())],
                )
                .with_record_id(Some(medical_record_id)));
            }
        };

        let mut logs: Vec<LogEvent> = Vec::new();
        let (patient_id, mic) = {
            let mut drift_cb = |d: &str| {
                if let Some(ev) = self.drift_tracker.record_if_new(api::DETAIL_PATH, d) {
                    logs.push(ev);
                }
            };
            api::extract_patient_ref(&detail, Some(&mut drift_cb))
        };
        let (_, who) = extract_detail_meta(&detail);

        // The live delete POST sends an empty body; this marker populates payloads/row_N.json in dry-run.
        let payload = json!({
            "action": "delete",
            "medicalRecordId": medical_record_id,
            "patientId": patient_id,
            "medicalIdentifierCode": mic,
        });

        Ok(
            PreparedRow::ready(row.row_index, identifier, dedup_key, payload)
                .with_patient_id(patient_id)
                .with_record_id(Some(medical_record_id))
                .with_who(who)
                .with_logs(logs),
        )
    }

    async fn execute_send(
        &mut self,
        prepared: &PreparedRow,
        transport: DynTransport<'_>,
    ) -> Result<SendOutcome, HsskError> {
        let medical_record_id = prepared
            .record_id
            .as_ref()
            .or_else(|| prepared.payload.get("medicalRecordId"))
            .ok_or_else(|| HsskError::Config("missing medicalRecordId for delete".to_string()))?;

        let (rid, resp) = api::delete_record(transport, medical_record_id).await?;
        Ok(SendOutcome {
            record_id: Some(rid),
            detail: Some(resp),
            ..Default::default()
        })
    }
}
