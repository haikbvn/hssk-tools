//! Read-only HSSK portal cross-checks before an operator resolves a pending create.

use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

use nexa_batch::RunLock;
use nexa_platform::api::transport::{ApiTransport, DynTransport};
use nexa_platform::errors::{NexaError, StorageError};
use nexa_platform::events::MessageCode;
use nexa_platform::storage::PendingLedgerEntry;
use nexa_tabular::excel::reader::parse_dedup_key;
use nexa_tabular::mapping::{MultiMatchPolicy, SearchSpec};

use super::autofill::{
    ONLINE_RECORDS_MAX_PAGES, ONLINE_RECORDS_PAGE_SIZE, RecordListPolicy, RecordsFetch,
    extract_non_null_record_id, fetch_all_patient_records, is_abort_error,
    is_complete_patient_search, normalize_exam_date_str, normalize_exam_date_value,
};
use super::{HsskBatchService, HsskSessionService};
use crate::api::HsskApiClient;
use crate::config::HSSK_PROVIDER_ID;
use crate::patient::resolve_patient;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalCheckStatus {
    Unchecked,
    FoundUnique {
        patient_id: String,
        record_id: Option<String>,
        exam_date_ymd: String,
    },
    NotFoundOnDate {
        patient_id: Option<String>,
        exam_date_ymd: Option<String>,
        total_records_checked: usize,
    },
    AmbiguousOrIncomplete {
        reason: &'static str,
    },
    Error {
        message: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingReviewItem {
    pub entry: PendingLedgerEntry,
    pub identifier: String,
    pub exam_date_raw: String,
    pub portal_status: PortalCheckStatus,
}

impl From<PendingLedgerEntry> for PendingReviewItem {
    fn from(entry: PendingLedgerEntry) -> Self {
        let (identifier, exam_date_raw) = parse_dedup_key(&entry.dedup_key).unwrap_or_default();
        Self {
            entry,
            identifier,
            exam_date_raw,
            portal_status: PortalCheckStatus::Unchecked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingCheckAbort {
    Cancelled,
    AuthExpired,
    RateLimited,
}

impl std::fmt::Display for PendingCheckAbort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "Portal check stopped.",
            Self::AuthExpired => {
                "Portal check stopped because your session expired. Sign in again."
            }
            Self::RateLimited => {
                "Portal check stopped because the portal is temporarily unavailable."
            }
        })
    }
}

#[derive(Debug, Clone)]
pub struct PendingCheckReport {
    pub items: Vec<PendingReviewItem>,
    pub aborted_reason: Option<PendingCheckAbort>,
}

#[derive(Debug, Clone)]
pub enum PendingResolution {
    MarkDone {
        entity_id: Option<String>,
        record_id: Option<String>,
    },
    AllowRetry,
}

#[derive(Debug, Default)]
pub struct PendingResolutionReport {
    pub applied: usize,
    pub stale: usize,
    pub failure: Option<StorageError>,
}

#[derive(Clone)]
pub struct HsskPendingReviewService {
    batch: HsskBatchService,
    session: HsskSessionService,
}

impl HsskPendingReviewService {
    pub fn new(batch: HsskBatchService, session: HsskSessionService) -> Self {
        Self { batch, session }
    }

    pub fn list_pending(&self, module_id: &str) -> Result<Vec<PendingReviewItem>, NexaError> {
        Ok(self
            .batch
            .list_pending_ledger(module_id)?
            .into_iter()
            .map(PendingReviewItem::from)
            .collect())
    }

    /// Verify a fresh pending snapshot under the normal per-tool lock without changing the ledger.
    pub async fn verify_pending_online(
        &self,
        module_id: &str,
        delay_override: Option<f64>,
        cancel: CancellationToken,
    ) -> Result<PendingCheckReport, NexaError> {
        let _lock = RunLock::acquire_for_tool(self.session.settings(), HSSK_PROVIDER_ID)?;
        let mut config = self.session.config().clone();
        if let Some(delay) = delay_override {
            if !delay.is_finite() || delay < 0.0 {
                return Err(NexaError::Config(
                    "--delay must be a non-negative finite number".into(),
                ));
            }
            config.http.request_delay = delay;
        }
        let mut report = PendingCheckReport {
            items: self.list_pending(module_id)?,
            aborted_reason: None,
        };
        if report.items.is_empty() {
            return Ok(report);
        }
        if cancel.is_cancelled() {
            report.aborted_reason = Some(PendingCheckAbort::Cancelled);
            return Ok(report);
        }
        let token = self.session.load_valid_token()?;
        let profile = self.session.load_cached_profile();
        let mut transport = HsskApiClient::new(token.as_str(), config, cancel, None)?
            .with_profile(profile.as_ref());
        let search_spec = SearchSpec {
            multi_match: MultiMatchPolicy::Error,
            ..SearchSpec::default()
        };

        for item in &mut report.items {
            if transport.is_cancelled() {
                report.aborted_reason = Some(PendingCheckAbort::Cancelled);
                break;
            }
            match check_item(&mut transport, item, &search_spec).await {
                Ok(status) => item.portal_status = status,
                Err(error) if is_abort_error(&error) => {
                    report.aborted_reason = Some(match error {
                        NexaError::BatchCancelled => PendingCheckAbort::Cancelled,
                        NexaError::AuthExpired(_) => PendingCheckAbort::AuthExpired,
                        _ => PendingCheckAbort::RateLimited,
                    });
                    break;
                }
                Err(_) => {
                    item.portal_status = PortalCheckStatus::Error {
                        message: "The portal check failed.",
                    };
                }
            }
        }
        Ok(report)
    }
}

fn ambiguous(reason: &'static str) -> PortalCheckStatus {
    PortalCheckStatus::AmbiguousOrIncomplete { reason }
}

async fn check_item(
    transport: DynTransport<'_>,
    item: &PendingReviewItem,
    search_spec: &SearchSpec,
) -> Result<PortalCheckStatus, NexaError> {
    if item.identifier.trim().is_empty() {
        return Ok(ambiguous("The ledger key has no valid identifier."));
    }
    let exam_date = normalize_exam_date_str(&item.exam_date_raw);
    if exam_date.is_none() && !item.exam_date_raw.trim().is_empty() {
        return Ok(ambiguous("The ledger exam date could not be read."));
    }

    let mut complete_search = false;
    let page_size = usize::try_from(search_spec.size).unwrap_or_default();
    let mut inspect = |response: &Value| {
        complete_search = is_complete_patient_search(response, page_size);
    };
    let resolved = resolve_patient(
        transport,
        &item.identifier,
        search_spec,
        Some(&mut inspect),
        None,
    )
    .await;
    let patient = match resolved {
        Ok(patient) if complete_search => patient,
        Err(NexaError::PatientNotFound { msg: Some(msg), .. })
            if complete_search && msg.code == MessageCode::RowNoPatient =>
        {
            return Ok(PortalCheckStatus::NotFoundOnDate {
                patient_id: None,
                exam_date_ymd: exam_date,
                total_records_checked: 0,
            });
        }
        Ok(_)
        | Err(NexaError::PatientNotFound { .. })
        | Err(NexaError::UnverifiedPatientMatch { .. })
        | Err(NexaError::MultiMatch { .. }) => {
            return Ok(ambiguous("The portal search did not identify one patient."));
        }
        Err(error) => return Err(error),
    };
    let patient_id = match &patient.patient_id {
        Value::Number(id) => id.to_string(),
        Value::String(id) if !id.trim().is_empty() => id.trim().to_owned(),
        _ => return Ok(ambiguous("The portal patient ID is missing or invalid.")),
    };

    match fetch_all_patient_records(
        transport,
        &patient.patient_id,
        ONLINE_RECORDS_PAGE_SIZE,
        ONLINE_RECORDS_MAX_PAGES,
        RecordListPolicy::PendingReview,
    )
    .await?
    {
        RecordsFetch::Incomplete => Ok(ambiguous("The portal record list is incomplete.")),
        RecordsFetch::Complete(records) => Ok(classify_records(&records, patient_id, exam_date)),
    }
}

fn classify_records(
    records: &[Map<String, Value>],
    patient_id: String,
    exam_date: Option<String>,
) -> PortalCheckStatus {
    let mut matched = None;
    for record in records {
        let Some(target) = exam_date.as_deref() else {
            return ambiguous("The ledger exam date is blank and the patient has portal records.");
        };
        let Some(date) = record
            .get("examinationDate")
            .and_then(normalize_exam_date_value)
        else {
            return ambiguous("A portal record has an unreadable exam date.");
        };
        if date == target && matched.replace(record).is_some() {
            return ambiguous("Multiple portal records share the exam date.");
        }
    }
    if let (Some(record), Some(exam_date_ymd)) = (matched, exam_date.as_ref()) {
        return PortalCheckStatus::FoundUnique {
            patient_id,
            record_id: extract_non_null_record_id(record),
            exam_date_ymd: exam_date_ymd.clone(),
        };
    }
    PortalCheckStatus::NotFoundOnDate {
        patient_id: Some(patient_id),
        exam_date_ymd: exam_date,
        total_records_checked: records.len(),
    }
}
