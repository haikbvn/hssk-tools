//! [`BatchOperation`] implementations for `health-checkup` (`Create` and record-only `Delete`).

use serde_json::{Value, json};

use nexa_batch::operation::{BatchMode, BatchOperation, CoercedRow, PreparedRow, SendOutcome};
use nexa_platform::api::adapters::DriftTracker;
use nexa_platform::api::transport::DynTransport;
use nexa_platform::errors::NexaError;
use nexa_platform::events::{LogEvent, MessageCode, Msg, RowStatus};
use nexa_tabular::excel::coerce::{check_row_facility_mismatch, extract_row_facility_code};
use nexa_tabular::excel::reader::{CellValue, RawRow, make_dedup_key};
use nexa_tabular::mapping::MappingConfig;

use crate::auth::ProfileData;
use crate::health_checkup::api::{self, CatalogCache};
use crate::health_checkup::builder;

fn examination_date_column(mapping: &MappingConfig) -> Option<&str> {
    mapping
        .columns
        .iter()
        .find_map(|(col, spec)| (spec.target == "examinationDate").then_some(col.as_str()))
}

pub(crate) fn normalize_exam_date_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((day, month, year)) = builder::parse_date_dmy(trimmed) {
        return Some(format!("{day:02}/{month:02}/{year:04}"));
    }
    Some(trimmed.to_string())
}

pub(crate) fn normalize_exam_date_cell(cell: &CellValue) -> Option<String> {
    match cell {
        CellValue::Empty => None,
        CellValue::DateTime(dt) => Some(dt.format("%d/%m/%Y").to_string()),
        other => normalize_exam_date_str(&other.to_raw_string()),
    }
}

fn raw_cell_trimmed(row: &CoercedRow, col: &str) -> Option<String> {
    row.raw
        .get(col)
        .map(|c| c.to_raw_string().trim().to_string())
        .filter(|s| !s.is_empty())
}

fn dedup_key_from_coerced(mapping: &MappingConfig, row: &CoercedRow) -> String {
    let id = raw_cell_trimmed(row, &mapping.identifier.column).or_else(|| row.identifier());
    let date_col = examination_date_column(mapping);
    let dt = date_col
        .and_then(|col| row.raw.get(col).and_then(normalize_exam_date_cell))
        .or_else(|| row.exam_date().as_deref().and_then(normalize_exam_date_str));
    make_dedup_key(id.as_deref(), dt.as_deref())
}

fn is_abort_error(err: &NexaError) -> bool {
    matches!(
        err,
        NexaError::BatchCancelled | NexaError::AuthExpired(_) | NexaError::RateLimited(_)
    )
}

fn save_row_search_artifact(
    row_index: usize,
    last_raw: Option<Value>,
    artifacts: &mut Vec<(String, Value)>,
    logs: &mut Vec<LogEvent>,
) {
    if let Some(raw_val) = last_raw {
        let name = format!("search_response_row_{row_index}.json");
        artifacts.push((name.clone(), raw_val));
        logs.push(
            LogEvent::new(Some(MessageCode::LogSearchSavedRow))
                .with("row", row_index as u64)
                .with("filename", name),
        );
    }
}

/// [`BatchOperation`] for creating periodic health-checkup records (`health-checkup`).
pub struct HealthCheckupCreateOp {
    mapping: MappingConfig,
    profile: Option<ProfileData>,
    dry_run: bool,
    catalogs: CatalogCache,
    drift_tracker: DriftTracker,
    logged_first_search: bool,
}

impl HealthCheckupCreateOp {
    pub fn new(mapping: MappingConfig, profile: Option<ProfileData>) -> Self {
        Self {
            mapping,
            profile,
            dry_run: false,
            catalogs: CatalogCache::new(),
            drift_tracker: DriftTracker::new(),
            logged_first_search: false,
        }
    }
}

#[async_trait::async_trait]
impl BatchOperation for HealthCheckupCreateOp {
    fn tool_id(&self) -> &'static str {
        "hssk"
    }

    fn workflow_id(&self) -> &'static str {
        "health-checkup"
    }

    fn mode(&self) -> BatchMode {
        BatchMode::Create
    }

    fn uses_ledger(&self) -> bool {
        true
    }

    fn set_execution_mode(&mut self, dry_run: bool) {
        self.dry_run = dry_run;
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        let id = row.cell_str(&self.mapping.identifier.column);
        let dt = examination_date_column(&self.mapping).and_then(|col| {
            row.raw
                .get(col)
                .and_then(normalize_exam_date_cell)
                .or_else(|| row.cell_str(col).and_then(normalize_exam_date_str))
        });
        make_dedup_key(id, dt.as_deref())
    }

    async fn prepare_row(
        &mut self,
        row: &CoercedRow,
        transport: DynTransport<'_>,
    ) -> Result<PreparedRow, NexaError> {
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

        let account_fid = self
            .profile
            .as_ref()
            .and_then(|p| p.healthfacilities_id.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if !self.dry_run
            && account_fid.is_none()
            && extract_row_facility_code(row, Some("healthfacilitiesId")).is_some()
        {
            return Ok(PreparedRow::early(
                row.row_index,
                identifier,
                dedup_key,
                RowStatus::Invalid,
                vec![Msg::new(MessageCode::Passthrough).with_detail(
                    "cannot verify Column DC without signed-in account facility profile",
                )],
            ));
        }

        if let Some(mismatch_msg) =
            check_row_facility_mismatch(row, account_fid, Some("healthfacilitiesId"))
        {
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

        let (resolved_opt, existing_patient, existing_insurances) = match resolved_res {
            Ok(resolved) => {
                let detail = match api::fetch_patient_detail(transport, &resolved.patient_id).await
                {
                    Ok(d) => d,
                    Err(err) if is_abort_error(&err) => return Err(err),
                    Err(err) => {
                        return Ok(PreparedRow::early(
                            row.row_index,
                            identifier,
                            dedup_key,
                            RowStatus::Failed,
                            vec![
                                Msg::new(MessageCode::RowFetchDetailFailed)
                                    .with_detail(err.to_string()),
                            ],
                        )
                        .with_patient_id(Some(resolved.patient_id))
                        .with_logs(logs)
                        .with_artifacts(artifacts));
                    }
                };
                let insurances =
                    match api::fetch_patient_insurance(transport, &resolved.patient_id).await {
                        Ok(list) => list,
                        Err(err) if is_abort_error(&err) => return Err(err),
                        Err(err) => {
                            return Ok(PreparedRow::early(
                                row.row_index,
                                identifier,
                                dedup_key,
                                RowStatus::Failed,
                                vec![
                                    Msg::new(MessageCode::RowFetchDetailFailed)
                                        .with_detail(err.to_string()),
                                ],
                            )
                            .with_patient_id(Some(resolved.patient_id))
                            .with_logs(logs)
                            .with_artifacts(artifacts));
                        }
                    };
                (Some(resolved), Some(detail), insurances)
            }
            Err(err) if is_abort_error(&err) => return Err(err),
            Err(NexaError::PatientNotFound { message, msg }) => {
                if self.mapping.search.allow_create_patient {
                    (None, None, Vec::new())
                } else {
                    save_row_search_artifact(row.row_index, last_raw, &mut artifacts, &mut logs);
                    let m = msg
                        .unwrap_or_else(|| Msg::new(MessageCode::Passthrough).with_detail(message));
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
            }
            Err(NexaError::UnverifiedPatientMatch { message, msg }) => {
                save_row_search_artifact(row.row_index, last_raw, &mut artifacts, &mut logs);
                let m =
                    msg.unwrap_or_else(|| Msg::new(MessageCode::Passthrough).with_detail(message));
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Failed,
                    vec![m],
                )
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
            Err(NexaError::MultiMatch { message, msg, .. }) => {
                save_row_search_artifact(row.row_index, last_raw, &mut artifacts, &mut logs);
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
            Err(NexaError::ApiError { message, .. }) => {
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

        let fallback_pid = resolved_opt.as_ref().map(|r| r.patient_id.clone());
        let built = match builder::build(
            row,
            &self.mapping,
            existing_patient.as_ref(),
            &existing_insurances,
            resolved_opt.as_ref(),
            self.profile.as_ref(),
            &mut self.catalogs,
            transport,
        )
        .await
        {
            Ok(b) => b,
            Err(err) if is_abort_error(&err) => return Err(err),
            Err(NexaError::PayloadInvalid { msg, .. }) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Invalid,
                    vec![msg],
                )
                .with_patient_id(fallback_pid)
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
            Err(NexaError::ApiError { message, .. }) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Failed,
                    vec![Msg::new(MessageCode::Passthrough).with_detail(message)],
                )
                .with_patient_id(fallback_pid)
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
            Err(other) => {
                return Ok(PreparedRow::early(
                    row.row_index,
                    identifier,
                    dedup_key,
                    RowStatus::Failed,
                    vec![Msg::new(MessageCode::Passthrough).with_detail(other.to_string())],
                )
                .with_patient_id(fallback_pid)
                .with_logs(logs)
                .with_artifacts(artifacts));
            }
        };

        Ok(
            PreparedRow::ready(row.row_index, identifier, dedup_key, built.payload)
                .with_patient_id(built.patient_id)
                .with_who(built.who)
                .with_logs(logs)
                .with_artifacts(artifacts),
        )
    }

    async fn execute_send(
        &mut self,
        prepared: &PreparedRow,
        transport: DynTransport<'_>,
    ) -> Result<SendOutcome, NexaError> {
        let (rid, resp) = api::sync_create_checkup(transport, &prepared.payload).await?;
        Ok(SendOutcome {
            record_id: rid,
            detail: Some(resp),
            ..Default::default()
        })
    }
}

fn non_blank_record_id(row: &CoercedRow) -> Option<Value> {
    let val = row.values.get("medicalRecordId")?;
    match val {
        Value::Null => None,
        Value::String(s) if s.trim().is_empty() => None,
        other => Some(other.clone()),
    }
}

/// [`BatchOperation`] for record-only deletion of periodic health-checkup records (`health-checkup`).
pub struct HealthCheckupDeleteOp {
    mapping: MappingConfig,
}

impl HealthCheckupDeleteOp {
    pub fn new(mapping: MappingConfig) -> Self {
        Self { mapping }
    }
}

#[async_trait::async_trait]
impl BatchOperation for HealthCheckupDeleteOp {
    fn tool_id(&self) -> &'static str {
        "hssk"
    }

    fn workflow_id(&self) -> &'static str {
        "health-checkup"
    }

    fn mode(&self) -> BatchMode {
        BatchMode::Delete
    }

    fn uses_ledger(&self) -> bool {
        false
    }

    fn dedup_key(&self, row: &RawRow) -> String {
        let id = row.cell_str(&self.mapping.identifier.column);
        let dt = examination_date_column(&self.mapping).and_then(|col| {
            row.raw
                .get(col)
                .and_then(normalize_exam_date_cell)
                .or_else(|| row.cell_str(col).and_then(normalize_exam_date_str))
        });
        make_dedup_key(id, dt.as_deref())
    }

    async fn prepare_row(
        &mut self,
        row: &CoercedRow,
        _transport: DynTransport<'_>,
    ) -> Result<PreparedRow, NexaError> {
        let identifier = row.identifier();
        let dedup_key = dedup_key_from_coerced(&self.mapping, row);

        let Some(medical_record_id) = non_blank_record_id(row) else {
            return Ok(PreparedRow::early(
                row.row_index,
                identifier,
                dedup_key,
                RowStatus::Invalid,
                vec![Msg::new(MessageCode::RowRecordIdBlank)],
            ));
        };

        let payload = json!({
            "action": "delete",
            "medicalRecordId": medical_record_id,
        });

        Ok(
            PreparedRow::ready(row.row_index, identifier, dedup_key, payload)
                .with_record_id(Some(medical_record_id)),
        )
    }

    async fn execute_send(
        &mut self,
        prepared: &PreparedRow,
        transport: DynTransport<'_>,
    ) -> Result<SendOutcome, NexaError> {
        let medical_record_id = prepared
            .record_id
            .as_ref()
            .or_else(|| prepared.payload.get("medicalRecordId"))
            .filter(|v| !v.is_null())
            .ok_or_else(|| NexaError::Config("missing medicalRecordId for delete".to_string()))?;

        let (rid, resp) = api::delete_checkup_record(transport, medical_record_id).await?;
        Ok(SendOutcome {
            record_id: Some(rid),
            detail: Some(resp),
            ..Default::default()
        })
    }
}
