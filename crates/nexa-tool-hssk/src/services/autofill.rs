//! `Mã hồ sơ` (`medicalRecordId`) autofill for Update/Delete Excel workbooks.
//!
//! Offline mode matches workbook rows against
//! `StateStore::lookup_record_id(&ledger_namespace("hssk", module.id()), dedup_key)` without
//! making any network requests. Online mode (`autofill_workbook_online` /
//! `autofill_with_mapping_online`) runs the exact same local SQLite pass first and only queries
//! the HSSK portal for rows that remain unmatched, filling ONLY blank `Mã hồ sơ` cells and
//! writing a separate `<stem>_autofilled.xlsx` without ever mutating the input workbook in place.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use calamine::{Data, Range, Reader, Sheets, open_workbook_auto};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveTime, Timelike};
use indexmap::IndexMap;
use rust_xlsxwriter::{ExcelDateTime, Format, FormatAlign, Workbook, Worksheet};
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use nexa_batch::RunLock;
use nexa_batch::operation::BatchMode;
use nexa_platform::api::transport::DynTransport;
use nexa_platform::errors::NexaError;
use nexa_platform::secrets::{OsKeyringStore, SecretStore};
use nexa_platform::storage::{StateStore, ledger_namespace};
use nexa_tabular::excel::coerce::coerce_row;
use nexa_tabular::excel::reader::{
    self, RawRow, is_template_hint_row, make_dedup_key, normalize_header_key, resolve_header_row,
};
use nexa_tabular::excel::style;
use nexa_tabular::mapping::{ColumnSpec, MappingConfig, filter_update_mapping};
use nexa_tabular::schema::TemplateSection;

use crate::api::{HsskApiClient, find_patient_list};
use crate::auth::ProfileData;
use crate::config::{HSSK_PROVIDER_ID, HsskConfig};
use crate::health_checkup::ops;
use crate::patient::resolve_patient;
use crate::services::mapping::HsskMappingService;
use crate::services::session::HsskSessionService;
use crate::traits::ClinicalModule;

/// Portal endpoint queried during online `Mã hồ sơ` autofill to list a patient's records.
pub const MEDICAL_RECORDS_GET_ALL_PATH: &str = "/api/v1/medical-record/medical-record/get-all";

pub(crate) const ONLINE_RECORDS_PAGE_SIZE: usize = 50;
pub(crate) const ONLINE_RECORDS_MAX_PAGES: usize = 20;

/// Summary returned by [`HsskAutofillService`] offline and online autofill operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutofillSummary {
    pub total_rows: usize,
    pub matched: usize,
    pub matched_offline: usize,
    pub matched_online: usize,
    pub already_filled: usize,
    pub unmatched: usize,
    pub output_path: PathBuf,
}

/// Derive the default `<stem>_autofilled.xlsx` path next to `input_path`.
pub fn default_autofilled_output_path(input_path: &Path) -> PathBuf {
    let parent = input_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("workbook");
    parent.join(format!("{stem}_autofilled.xlsx"))
}

struct OfflinePassState {
    in_wb: Sheets<BufReader<fs::File>>,
    target_range: Range<Data>,
    resolved_out: PathBuf,
    target_sheet: String,
    header_info: SheetHeaderInfo,
    slim_mapping: MappingConfig,
    raw_rows: Vec<RawRow>,
    matched_offline: usize,
    already_filled: usize,
    fills_by_row: HashMap<usize, String>,
    unmatched_rows: HashSet<usize>,
}

/// Offline & optional online `Mã hồ sơ` autofill service backed by [`StateStore`].
#[derive(Clone)]
pub struct HsskAutofillService {
    store: Arc<dyn StateStore>,
    mapping_service: HsskMappingService,
    config: HsskConfig,
    secrets: Arc<dyn SecretStore>,
}

impl HsskAutofillService {
    pub fn new(
        store: Arc<dyn StateStore>,
        mapping_service: HsskMappingService,
        config: HsskConfig,
    ) -> Self {
        Self::with_secret_store(store, mapping_service, config, Arc::new(OsKeyringStore))
    }

    pub fn with_secret_store(
        store: Arc<dyn StateStore>,
        mapping_service: HsskMappingService,
        config: HsskConfig,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            store,
            mapping_service,
            config,
            secrets,
        }
    }

    pub fn store(&self) -> &Arc<dyn StateStore> {
        &self.store
    }

    pub fn config(&self) -> &HsskConfig {
        &self.config
    }

    pub fn mapping_service(&self) -> &HsskMappingService {
        &self.mapping_service
    }

    /// Resolve `module`'s Update mapping (base + overlay) and enrich `input_path` offline.
    pub fn autofill_workbook(
        &self,
        module: &dyn ClinicalModule,
        input_path: &Path,
        output_path: Option<&Path>,
        explicit_mapping: Option<&Path>,
    ) -> Result<AutofillSummary, NexaError> {
        let mapping =
            self.mapping_service
                .load_for_mode(module, BatchMode::Update, explicit_mapping)?;
        self.autofill_with_mapping(module, input_path, output_path, &mapping)
    }

    /// Enrich `input_path` offline using an explicit [`MappingConfig`] (must define
    /// `medicalRecordId`), writing the result to `output_path` or `<stem>_autofilled.xlsx`.
    pub fn autofill_with_mapping(
        &self,
        module: &dyn ClinicalModule,
        input_path: &Path,
        output_path: Option<&Path>,
        mapping: &MappingConfig,
    ) -> Result<AutofillSummary, NexaError> {
        let mut state = self.run_offline_pass(module, input_path, output_path, mapping)?;

        write_enriched_copy(
            &mut state.in_wb,
            &state.target_range,
            &state.resolved_out,
            &state.target_sheet,
            &state.header_info,
            &state.fills_by_row,
            &state.unmatched_rows,
        )?;

        Ok(AutofillSummary {
            total_rows: state.raw_rows.len(),
            matched: state.matched_offline,
            matched_offline: state.matched_offline,
            matched_online: 0,
            already_filled: state.already_filled,
            unmatched: state.unmatched_rows.len(),
            output_path: state.resolved_out,
        })
    }

    /// Resolve `module`'s Update mapping (base + overlay), run the offline `nexa.db` pass first,
    /// and query the HSSK portal via a throttled [`HsskApiClient`] for remaining unmatched rows.
    #[allow(clippy::too_many_arguments)]
    pub async fn autofill_workbook_online(
        &self,
        module: &dyn ClinicalModule,
        input_path: &Path,
        output_path: Option<&Path>,
        explicit_mapping: Option<&Path>,
        token: Option<&str>,
        profile: Option<&ProfileData>,
        delay_override: Option<f64>,
        cancel: CancellationToken,
    ) -> Result<AutofillSummary, NexaError> {
        let _lock = RunLock::acquire_for_tool(self.mapping_service.settings(), HSSK_PROVIDER_ID)?;
        let mut run_config = self.config.clone();
        if let Some(delay) = delay_override {
            if !delay.is_finite() || delay < 0.0 {
                return Err(NexaError::Config(
                    "--delay must be a non-negative finite number".to_string(),
                ));
            }
            run_config.http.request_delay = delay;
        }

        let mapping =
            self.mapping_service
                .load_for_mode(module, BatchMode::Update, explicit_mapping)?;

        let session_svc = HsskSessionService::with_secret_store(
            self.mapping_service.settings().clone(),
            run_config.clone(),
            self.secrets.clone(),
        );
        let resolved_token = match token {
            Some(t) => Zeroizing::new(t.to_string()),
            None => session_svc.load_valid_token()?,
        };
        let loaded_profile;
        let resolved_profile = match profile {
            Some(p) => Some(p),
            None => {
                loaded_profile = session_svc.load_cached_profile();
                loaded_profile.as_ref()
            }
        };

        let mut client = HsskApiClient::new(resolved_token.as_str(), run_config, cancel, None)?
            .with_profile(resolved_profile);

        self.autofill_with_mapping_online(module, input_path, output_path, &mapping, &mut client)
            .await
    }

    /// Run the offline `nexa.db` pass first and then query `transport` for remaining unmatched
    /// rows using exact patient + `examinationDate` (or single-record) matching.
    pub async fn autofill_with_mapping_online(
        &self,
        module: &dyn ClinicalModule,
        input_path: &Path,
        output_path: Option<&Path>,
        mapping: &MappingConfig,
        transport: DynTransport<'_>,
    ) -> Result<AutofillSummary, NexaError> {
        let mut state = self.run_offline_pass(module, input_path, output_path, mapping)?;
        let mut matched_online = 0usize;

        let date_col = state
            .slim_mapping
            .columns
            .iter()
            .find_map(|(col, spec)| (spec.target == "examinationDate").then(|| col.clone()));

        for row in &state.raw_rows {
            if !state.unmatched_rows.contains(&row.row_index) {
                continue;
            }
            if transport.is_cancelled() {
                return Err(NexaError::BatchCancelled);
            }

            let coerced = coerce_row(row, &state.slim_mapping, module.schema());
            let ident = coerced.identifier().or_else(|| {
                row.cell_str(&state.slim_mapping.identifier.column)
                    .map(str::to_string)
            });
            let Some(ident_str) = ident.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };

            let has_non_blank_date = date_col
                .as_deref()
                .is_some_and(|col| row.cell_str(col).is_some());
            let row_exam_date = if has_non_blank_date {
                let Some(norm) = coerced
                    .values
                    .get("examinationDate")
                    .and_then(normalize_exam_date_value)
                else {
                    continue;
                };
                Some(norm)
            } else {
                None
            };

            let resolved =
                match resolve_patient(transport, ident_str, &mapping.search, None, None).await {
                    Ok(r) => r,
                    Err(err) if is_abort_error(&err) => return Err(err),
                    Err(_) => continue,
                };

            let records_fetch = match fetch_all_patient_records(
                transport,
                &resolved.patient_id,
                ONLINE_RECORDS_PAGE_SIZE,
                ONLINE_RECORDS_MAX_PAGES,
                RecordListPolicy::Autofill,
            )
            .await
            {
                Ok(fetch) => fetch,
                Err(err) if is_abort_error(&err) => return Err(err),
                Err(_) => continue,
            };

            let RecordsFetch::Complete(records) = records_fetch else {
                continue;
            };
            if let Some(record_id) = match_online_record_id(&records, row_exam_date.as_deref()) {
                matched_online += 1;
                state.unmatched_rows.remove(&row.row_index);
                state.fills_by_row.insert(row.row_index, record_id);
            }
        }

        write_enriched_copy(
            &mut state.in_wb,
            &state.target_range,
            &state.resolved_out,
            &state.target_sheet,
            &state.header_info,
            &state.fills_by_row,
            &state.unmatched_rows,
        )?;

        Ok(AutofillSummary {
            total_rows: state.raw_rows.len(),
            matched: state.matched_offline + matched_online,
            matched_offline: state.matched_offline,
            matched_online,
            already_filled: state.already_filled,
            unmatched: state.unmatched_rows.len(),
            output_path: state.resolved_out,
        })
    }

    fn run_offline_pass(
        &self,
        module: &dyn ClinicalModule,
        input_path: &Path,
        output_path: Option<&Path>,
        mapping: &MappingConfig,
    ) -> Result<OfflinePassState, NexaError> {
        if !input_path.exists() {
            return Err(NexaError::Config(format!(
                "Excel file not found: {}",
                input_path.display()
            )));
        }

        let validated_mapping = filter_update_mapping(mapping)?;
        let record_id_col = validated_mapping
            .columns
            .iter()
            .find_map(|(col, spec)| (spec.target == "medicalRecordId").then(|| col.clone()))
            .ok_or_else(|| {
                NexaError::Config(
                    "Mapping must define a column with target 'medicalRecordId'".to_string(),
                )
            })?;

        let resolved_out = output_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_autofilled_output_path(input_path));
        ensure_distinct_output_path(input_path, &resolved_out)?;

        let mut wb = open_workbook_auto(input_path).map_err(|err| {
            NexaError::Config(format!(
                "Failed to open Excel file {}: {err}",
                input_path.display()
            ))
        })?;
        let sheet_names = wb.sheet_names().to_vec();
        let target_sheet = match &validated_mapping.sheet {
            Some(req) => {
                if !sheet_names.iter().any(|s| s == req) {
                    return Err(NexaError::Config(format!(
                        "Sheet '{req}' not found. Available: {sheet_names:?}"
                    )));
                }
                req.clone()
            }
            None => sheet_names.first().cloned().ok_or_else(|| {
                NexaError::Config(format!("Workbook has no sheets: {}", input_path.display()))
            })?,
        };
        let target_range = wb.worksheet_range(&target_sheet).map_err(|err| {
            NexaError::Config(format!(
                "Failed to read sheet '{target_sheet}' in {}: {err}",
                input_path.display()
            ))
        })?;

        let header_info = inspect_target_sheet(
            input_path,
            &target_range,
            &validated_mapping,
            &record_id_col,
        )?;

        let slim_mapping = build_autofill_read_mapping(
            &validated_mapping,
            &record_id_col,
            &header_info.raw_headers,
            header_info.effective_header_row,
        );
        // The output writer uses target_range. Lookup rows only need the slim mapping
        // and every spelling of the facility column, even if it is not mapped.
        let facility_header = normalize_header_key(reader::OFFICIAL_FACILITY_COLUMN_HEADER);
        let mut raw_rows = reader::read_lookup_rows_from_range(
            input_path,
            &target_range,
            &slim_mapping,
            |header| normalize_header_key(header) == facility_header,
        )?;
        if header_info.has_hint_row {
            let hint_row_1based = header_info.effective_header_row + 1;
            raw_rows.retain(|row| row.row_index != hint_row_1based);
        }

        let date_col = slim_mapping
            .columns
            .iter()
            .find_map(|(col, spec)| (spec.target == "examinationDate").then(|| col.clone()));

        let ns = ledger_namespace(HSSK_PROVIDER_ID, module.id());
        let mut matched_offline = 0usize;
        let mut already_filled = 0usize;
        let mut fills_by_row: HashMap<usize, String> = HashMap::new();
        let mut unmatched_rows: HashSet<usize> = HashSet::new();

        for row in &raw_rows {
            if is_record_id_filled(row, &record_id_col) {
                already_filled += 1;
                continue;
            }

            let raw_key = row.dedup_key(&slim_mapping);
            let mut found = self.store.lookup_record_id(&ns, &raw_key)?;

            let mut coerced_opt = None;
            let mut coerced_key_opt = None;
            if found.is_none() {
                let coerced = coerce_row(row, &slim_mapping, module.schema());
                let coerced_key = coerced.dedup_key();
                if coerced_key != raw_key {
                    found = self.store.lookup_record_id(&ns, &coerced_key)?;
                    coerced_key_opt = Some(coerced_key);
                }
                coerced_opt = Some(coerced);
            }

            if found.is_none()
                && let Some(dcol) = date_col.as_deref()
            {
                let dmy_date = row
                    .raw
                    .get(dcol)
                    .and_then(ops::normalize_exam_date_cell)
                    .or_else(|| row.cell_str(dcol).and_then(ops::normalize_exam_date_str))
                    .or_else(|| {
                        coerced_opt
                            .as_ref()
                            .and_then(|c| c.exam_date())
                            .as_deref()
                            .and_then(ops::normalize_exam_date_str)
                    });
                if let Some(dmy) = dmy_date {
                    let id_raw = row.cell_str(&slim_mapping.identifier.column);
                    let id_coerced = coerced_opt.as_ref().and_then(|c| c.identifier());
                    let mut candidate_keys = Vec::with_capacity(2);
                    if let Some(ident) = id_raw {
                        candidate_keys.push(make_dedup_key(Some(ident), Some(&dmy)));
                    }
                    if let Some(ident_c) = id_coerced.as_deref()
                        && Some(ident_c) != id_raw
                    {
                        candidate_keys.push(make_dedup_key(Some(ident_c), Some(&dmy)));
                    }
                    for dmy_key in candidate_keys {
                        if dmy_key != raw_key
                            && coerced_key_opt.as_deref() != Some(dmy_key.as_str())
                        {
                            found = self.store.lookup_record_id(&ns, &dmy_key)?;
                            if found.is_some() {
                                break;
                            }
                        }
                    }
                }
            }

            let has_non_blank_date = date_col
                .as_deref()
                .is_some_and(|col| row.cell_str(col).is_some());
            if found.is_none()
                && !has_non_blank_date
                && row.cell_str(&slim_mapping.identifier.column).is_some()
            {
                found = self
                    .store
                    .lookup_unique_record_id_by_prefix(&ns, &raw_key)?;
                if found.is_none()
                    && let Some(ref coerced_key) = coerced_key_opt
                {
                    found = self
                        .store
                        .lookup_unique_record_id_by_prefix(&ns, coerced_key)?;
                }
            }

            if let Some(record_id) = found {
                matched_offline += 1;
                fills_by_row.insert(row.row_index, record_id);
            } else {
                unmatched_rows.insert(row.row_index);
            }
        }

        Ok(OfflinePassState {
            in_wb: wb,
            target_range,
            resolved_out,
            target_sheet,
            header_info,
            slim_mapping,
            raw_rows,
            matched_offline,
            already_filled,
            fills_by_row,
            unmatched_rows,
        })
    }
}

pub(crate) fn is_abort_error(err: &NexaError) -> bool {
    matches!(
        err,
        NexaError::BatchCancelled | NexaError::AuthExpired(_) | NexaError::RateLimited(_)
    )
}

pub(crate) enum RecordsFetch {
    Complete(Vec<Map<String, Value>>),
    Incomplete,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordListPolicy {
    Autofill,
    PendingReview,
}

/// Require a single recognizable list of objects before using a response to authorize
/// a pending-ledger suggestion. The tolerant read adapter also accepts shapes that
/// cannot serve as evidence of an empty list.
pub(crate) fn recognized_portal_list_len(data: &Value) -> Option<usize> {
    if let Some(array) = data.as_array() {
        return array.iter().all(Value::is_object).then_some(array.len());
    }
    let object = data.as_object()?;
    if object.get("success").and_then(Value::as_bool) == Some(false)
        || object.get("error").and_then(Value::as_bool) == Some(true)
        || json_usize(object.get("code")) == Some(10000)
    {
        return None;
    }
    let candidates = [
        "items", "content", "records", "rows", "list", "data", "result", "response", "body",
    ]
    .into_iter()
    .filter_map(|key| object.get(key).filter(|value| value.is_array()));
    let envelopes = ["data", "result", "response", "body"]
        .into_iter()
        .filter_map(|key| object.get(key).filter(|value| value.is_object()));
    let mut lists = candidates.chain(envelopes);
    let list = lists.next()?;
    if lists.next().is_some() {
        return None;
    }
    recognized_portal_list_len(list)
}

pub(crate) fn is_complete_patient_search(data: &Value, page_size: usize) -> bool {
    let Some(length) = recognized_portal_list_len(data) else {
        return false;
    };
    let meta = extract_pagination_meta(data);
    meta.total_elements.is_none_or(|total| total == length)
        && meta.total_pages.is_none_or(|pages| pages <= 1)
        && meta.last != Some(false)
        && (length < page_size
            || meta.total_elements.is_some()
            || meta.total_pages.is_some()
            || meta.last == Some(true))
}

#[derive(Default, Debug, Clone, Copy)]
struct PaginationMeta {
    total_elements: Option<usize>,
    total_pages: Option<usize>,
    last: Option<bool>,
}

fn json_usize(val: Option<&Value>) -> Option<usize> {
    match val {
        Some(Value::Number(n)) => n.as_u64().and_then(|u| usize::try_from(u).ok()),
        Some(Value::String(s)) => s.trim().parse::<usize>().ok(),
        _ => None,
    }
}

fn extract_pagination_meta(data: &Value) -> PaginationMeta {
    const ENVELOPE_KEYS: &[&str] = &["data", "result", "response", "body", "page"];
    let Some(map) = data.as_object() else {
        return PaginationMeta::default();
    };
    let meta = PaginationMeta {
        total_elements: json_usize(map.get("totalElements")),
        total_pages: json_usize(map.get("totalPages")),
        last: map.get("last").and_then(Value::as_bool),
    };
    if meta.total_elements.is_some() || meta.total_pages.is_some() || meta.last.is_some() {
        return meta;
    }
    for &key in ENVELOPE_KEYS {
        if let Some(inner) = map.get(key) {
            let nested = extract_pagination_meta(inner);
            if nested.total_elements.is_some()
                || nested.total_pages.is_some()
                || nested.last.is_some()
            {
                return nested;
            }
        }
    }
    PaginationMeta::default()
}

/// Paginate `MEDICAL_RECORDS_GET_ALL_PATH` with deduplication by `medicalRecordId`, returning
/// `Incomplete` if pagination hits `max_pages` or `totalElements` exceeds fetched unique records.
pub(crate) async fn fetch_all_patient_records(
    transport: DynTransport<'_>,
    patient_id: &Value,
    page_size: usize,
    max_pages: usize,
    policy: RecordListPolicy,
) -> Result<RecordsFetch, NexaError> {
    if page_size == 0 || max_pages == 0 {
        return Ok(RecordsFetch::Incomplete);
    }

    let mut collected: Vec<Map<String, Value>> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut seen_dates = HashMap::new();
    let mut observed_total_elements: Option<usize> = None;
    let mut one_based = false;
    let mut page = 0usize;
    let mut pages_fetched = 0usize;

    while pages_fetched < max_pages {
        if transport.is_cancelled() {
            return Err(NexaError::BatchCancelled);
        }

        let resp = transport
            .post_json(
                MEDICAL_RECORDS_GET_ALL_PATH,
                &json!({ "patientId": patient_id, "page": page, "size": page_size }),
            )
            .await?;
        pages_fetched += 1;

        let meta = extract_pagination_meta(&resp);
        if let Some(total) = meta.total_elements {
            observed_total_elements =
                Some(observed_total_elements.map_or(total, |prev| prev.max(total)));
        }

        let records = find_patient_list(&resp, None);
        let page_len = records.len();
        let strict = policy == RecordListPolicy::PendingReview;
        if strict && recognized_portal_list_len(&resp) != Some(page_len) {
            return Ok(RecordsFetch::Incomplete);
        }
        let mut new_unique = 0usize;
        for rec in records {
            if let Some(rid) = extract_non_null_record_id(&rec) {
                if strict {
                    let exam_date = rec
                        .get("examinationDate")
                        .and_then(normalize_exam_date_value);
                    if let Some(previous) = seen_dates.insert(rid.clone(), exam_date.clone())
                        && previous != exam_date
                    {
                        return Ok(RecordsFetch::Incomplete);
                    }
                }
                if seen_ids.insert(rid) {
                    collected.push(rec);
                    new_unique += 1;
                }
            } else if strict || !collected.iter().any(|existing| existing == &rec) {
                collected.push(rec);
                new_unique += 1;
            }
        }

        let missing_total = observed_total_elements.is_some_and(|total| total > collected.len());
        let current_page_1based = if one_based { page } else { page + 1 };
        let more_by_meta =
            meta.last == Some(false) || meta.total_pages.is_some_and(|tp| current_page_1based < tp);
        if strict
            && (meta
                .total_elements
                .is_some_and(|total| total < collected.len())
                || (meta.total_pages == Some(0)
                    && (!collected.is_empty()
                        || meta.total_elements.is_some_and(|total| total > 0)))
                || (meta.last == Some(true) && (missing_total || more_by_meta)))
        {
            return Ok(RecordsFetch::Incomplete);
        }

        // Strict 1-based servers return empty on page=0; probe page=1 before concluding empty.
        if page == 0 && page_len == 0 {
            let explicitly_empty = if strict {
                meta.total_elements == Some(0) && !more_by_meta
            } else {
                meta.total_elements == Some(0)
                    || meta.total_pages == Some(0)
                    || meta.last == Some(true)
            };
            if explicitly_empty {
                return Ok(RecordsFetch::Complete(collected));
            }
            if pages_fetched >= max_pages {
                return Ok(RecordsFetch::Incomplete);
            }
            one_based = true;
            page += 1;
            continue;
        }

        // 1-based servers that clamp page=0 to page=1 repeat page 1 records when page=1 is fetched;
        // switch to 1-based indexing and advance to page=2 when more pages may exist.
        if page == 1 && !one_based && new_unique == 0 && page_len > 0 {
            one_based = true;
            let may_have_more = missing_total
                || meta.last == Some(false)
                || meta.total_pages.is_some_and(|tp| tp > 1)
                || (page_len >= page_size && observed_total_elements.is_none());
            if may_have_more {
                if pages_fetched >= max_pages {
                    return Ok(RecordsFetch::Incomplete);
                }
                page += 1;
                continue;
            }
            return Ok(RecordsFetch::Complete(collected));
        }

        if page_len == 0 {
            return Ok(if missing_total || (strict && more_by_meta) {
                RecordsFetch::Incomplete
            } else {
                RecordsFetch::Complete(collected)
            });
        }

        if new_unique == 0 {
            // Fail closed when repeated full pages appear with unknown total.
            return Ok(
                if missing_total
                    || (strict && more_by_meta)
                    || (page_len >= page_size && observed_total_elements.is_none())
                {
                    RecordsFetch::Incomplete
                } else {
                    RecordsFetch::Complete(collected)
                },
            );
        }

        if meta.last == Some(true) || meta.total_pages.is_some_and(|tp| current_page_1based >= tp) {
            return Ok(if missing_total {
                RecordsFetch::Incomplete
            } else {
                RecordsFetch::Complete(collected)
            });
        }

        let need_next_page = missing_total
            || more_by_meta
            || (page_len >= page_size && observed_total_elements.is_none());

        if !need_next_page {
            return Ok(RecordsFetch::Complete(collected));
        }
        if pages_fetched >= max_pages {
            return Ok(RecordsFetch::Incomplete);
        }
        page += 1;
    }

    Ok(RecordsFetch::Incomplete)
}

struct ParsedOnlineRecord {
    medical_record_id: Option<String>,
    exam_date_ymd: Option<String>,
}

pub(crate) fn extract_non_null_record_id(record: &Map<String, Value>) -> Option<String> {
    match record.get("medicalRecordId") {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn normalize_exam_date_value(val: &Value) -> Option<String> {
    let tz = FixedOffset::east_opt(7 * 3600)?;
    match val {
        Value::Number(n) => {
            let ms = n.as_i64().or_else(|| {
                n.as_f64()
                    .filter(|f| {
                        f.is_finite()
                            && f.fract() == 0.0
                            && *f >= (i64::MIN as f64)
                            && *f <= (i64::MAX as f64)
                    })
                    .map(|f| f as i64)
            })?;
            let dt = DateTime::from_timestamp_millis(ms)?;
            Some(dt.with_timezone(&tz).format("%Y-%m-%d").to_string())
        }
        Value::String(s) => normalize_exam_date_str(s),
        _ => None,
    }
}

pub(crate) fn normalize_exam_date_str(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let tz = FixedOffset::east_opt(7 * 3600)?;

    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&tz).format("%Y-%m-%d").to_string());
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(s, fmt) {
            return Some(dt.with_timezone(&tz).format("%Y-%m-%d").to_string());
        }
    }

    let date_token = s.split(['T', ' ']).next().unwrap_or(s);
    if let Ok(d) = NaiveDate::parse_from_str(date_token, "%Y-%m-%d") {
        return Some(d.format("%Y-%m-%d").to_string());
    }
    if let Ok(d) = NaiveDate::parse_from_str(date_token, "%d/%m/%Y") {
        return Some(d.format("%Y-%m-%d").to_string());
    }
    if let Ok(d) = NaiveDate::parse_from_str(date_token, "%d-%m-%Y") {
        return Some(d.format("%Y-%m-%d").to_string());
    }

    None
}

fn match_online_record_id(
    raw_records: &[Map<String, Value>],
    row_exam_date: Option<&str>,
) -> Option<String> {
    let parsed: Vec<ParsedOnlineRecord> = raw_records
        .iter()
        .map(|rec| ParsedOnlineRecord {
            medical_record_id: extract_non_null_record_id(rec),
            exam_date_ymd: rec
                .get("examinationDate")
                .and_then(normalize_exam_date_value),
        })
        .collect();

    if let Some(target_ymd) = row_exam_date {
        let matches: Vec<&ParsedOnlineRecord> = parsed
            .iter()
            .filter(|rec| rec.exam_date_ymd.as_deref() == Some(target_ymd))
            .collect();
        if matches.len() == 1 {
            return matches[0].medical_record_id.clone();
        }
        None
    } else if parsed.len() == 1 {
        parsed[0].medical_record_id.clone()
    } else {
        None
    }
}

struct SheetHeaderInfo {
    effective_header_row: usize,
    has_hint_row: bool,
    raw_headers: Vec<String>,
    required_cols: Vec<bool>,
    abs_record_id_col: u16,
    start_col: u16,
}

fn ensure_distinct_output_path(input: &Path, output: &Path) -> Result<(), NexaError> {
    let same = match (fs::canonicalize(input), fs::canonicalize(output)) {
        (Ok(a), Ok(b)) => a == b,
        _ => input == output,
    };
    if same {
        return Err(NexaError::Config(format!(
            "Autofill output path {} must not overwrite input workbook {}",
            output.display(),
            input.display()
        )));
    }
    Ok(())
}

fn clean_header_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            if f.is_finite()
                && f.fract() == 0.0
                && *f >= (i64::MIN as f64)
                && *f <= (i64::MAX as f64)
            {
                (*f as i64).to_string()
            } else {
                f.to_string()
            }
        }
        Data::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        other => other.to_string().trim().to_string(),
    }
}

fn is_calamine_blank(cell: &Data) -> bool {
    match cell {
        Data::Empty => true,
        Data::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

fn inspect_target_sheet(
    input_path: &Path,
    range: &Range<Data>,
    mapping: &MappingConfig,
    record_id_col: &str,
) -> Result<SheetHeaderInfo, NexaError> {
    let effective_header_row = resolve_header_row(range, mapping);
    let (start_row, start_col) = range.start().unwrap_or((0, 0));
    let min_row_1based = start_row as usize + 1;
    let header_cells = if effective_header_row >= min_row_1based {
        range.rows().nth(effective_header_row - min_row_1based)
    } else {
        None
    };

    let Some(row_cells) = header_cells else {
        return Err(NexaError::Config(format!(
            "No header row found at row {} in {}",
            effective_header_row,
            input_path.display()
        )));
    };

    let raw_headers: Vec<String> = row_cells.iter().map(clean_header_cell).collect();
    let norm_record_id_col = normalize_header_key(record_id_col);
    let col_pos = raw_headers
        .iter()
        .position(|h| normalize_header_key(h) == norm_record_id_col)
        .ok_or_else(|| {
            NexaError::Config(format!(
                "Required column '{record_id_col}' not found in header row of {}",
                input_path.display()
            ))
        })?;
    let abs_col = u16::try_from(start_col as usize + col_pos)
        .map_err(|_| NexaError::Excel("Excel column index exceeds u16::MAX".to_string()))?;
    let start_col_u16 = u16::try_from(start_col)
        .map_err(|_| NexaError::Excel("Excel start column exceeds u16::MAX".to_string()))?;

    let hint_cells = if effective_header_row >= 2 {
        let hint_row_1based = effective_header_row + 1;
        range
            .rows()
            .nth(hint_row_1based - min_row_1based)
            .filter(|cells| is_template_hint_row(cells, &raw_headers, mapping))
    } else {
        None
    };
    let has_hint_row = hint_cells.is_some();

    let norm_id_col = normalize_header_key(&mapping.identifier.column);
    let required_cols = raw_headers
        .iter()
        .enumerate()
        .map(|(idx, h)| {
            let norm_h = normalize_header_key(h);
            let mapped_req = norm_h == norm_id_col
                || mapping
                    .columns
                    .iter()
                    .any(|(col, spec)| spec.required && normalize_header_key(col) == norm_h);
            let hint_req = hint_cells
                .and_then(|cells| cells.get(idx))
                .map(clean_header_cell)
                .is_some_and(|t| t.contains("(bắt buộc)") || t.contains("Bắt buộc"));
            mapped_req || hint_req
        })
        .collect();

    Ok(SheetHeaderInfo {
        effective_header_row,
        has_hint_row,
        raw_headers,
        required_cols,
        abs_record_id_col: abs_col,
        start_col: start_col_u16,
    })
}

fn build_autofill_read_mapping(
    mapping: &MappingConfig,
    record_id_col: &str,
    headers: &[String],
    effective_header_row: usize,
) -> MappingConfig {
    let mut kept: IndexMap<String, ColumnSpec> = IndexMap::new();
    let id_col = &mapping.identifier.column;
    if let Some(spec) = mapping.columns.get(id_col) {
        kept.insert(id_col.clone(), spec.clone());
    }
    if let Some((date_col, date_spec)) = mapping.columns.iter().find(|(col, spec)| {
        let norm_col = normalize_header_key(col);
        spec.target == "examinationDate"
            && headers.iter().any(|h| normalize_header_key(h) == norm_col)
    }) {
        kept.insert(date_col.clone(), date_spec.clone());
    }
    if let Some(rid_spec) = mapping.columns.get(record_id_col) {
        kept.insert(record_id_col.to_string(), rid_spec.clone());
    }

    let mut slim = mapping.clone();
    slim.header_row = effective_header_row;
    slim.columns = kept;
    slim
}

fn is_record_id_filled(row: &RawRow, record_id_col: &str) -> bool {
    if let Some(cell) = row.raw.get(record_id_col) {
        return !cell.is_blank();
    }
    row.cell_str(record_id_col).is_some()
}

struct CellFormats {
    text: Format,
    int: Format,
    float: Format,
    bool_fmt: Format,
    date: Format,
    datetime: Format,
    blank: Format,
}

impl CellFormats {
    fn new(unlocked: bool) -> Self {
        Self {
            text: style::data_cell_format(
                Some(style::FMT_TEXT),
                FormatAlign::Left,
                false,
                false,
                unlocked,
            ),
            int: style::data_cell_format(
                Some(style::FMT_INT),
                FormatAlign::Center,
                false,
                false,
                unlocked,
            ),
            float: style::data_cell_format(None, FormatAlign::Center, false, false, unlocked),
            bool_fmt: style::data_cell_format(None, FormatAlign::Center, false, false, unlocked),
            date: style::data_cell_format(
                Some(style::FMT_DATE),
                FormatAlign::Center,
                false,
                false,
                unlocked,
            ),
            datetime: style::data_cell_format(
                Some("dd/mm/yyyy hh:mm:ss"),
                FormatAlign::Center,
                false,
                false,
                unlocked,
            ),
            blank: style::data_cell_format(None, FormatAlign::Left, false, false, unlocked),
        }
    }
}

fn banner_fill_for_label(label: &str) -> u32 {
    let trimmed = label.trim();
    for sec in [
        TemplateSection::AdminInfo,
        TemplateSection::PhysicalExam,
        TemplateSection::ClinicalExam,
        TemplateSection::Conclusion,
    ] {
        let st = style::section_style(sec);
        if trimmed == st.label || trimmed.eq_ignore_ascii_case(st.label) {
            return st.banner_fill;
        }
    }
    style::HERO_BG
}

fn write_banner_row(
    ws: &mut Worksheet,
    abs_row: u32,
    first_abs_col: u16,
    num_cols: usize,
    row_cells: &[Data],
) -> Result<(), NexaError> {
    ws.set_row_height(abs_row, 24.0)
        .map_err(|e| NexaError::Excel(format!("Failed to set banner row height: {e}")))?;

    let mut c = 0usize;
    while c < num_cols {
        let label = row_cells.get(c).map(clean_header_cell).unwrap_or_default();
        if label.is_empty() {
            c += 1;
            continue;
        }

        let mut c_end = c;
        while c_end + 1 < num_cols {
            let next_empty = row_cells
                .get(c_end + 1)
                .is_none_or(|cell| clean_header_cell(cell).is_empty());
            if next_empty {
                c_end += 1;
            } else {
                break;
            }
        }

        let fill_rgb = banner_fill_for_label(&label);
        let banner_fmt = style::banner_format(fill_rgb);
        let first_col = first_abs_col + c as u16;
        let last_col = first_abs_col + c_end as u16;
        style::write_banner_span(ws, abs_row, first_col, last_col, &label, &banner_fmt)
            .map_err(|e| NexaError::Excel(format!("Failed to write banner span: {e}")))?;

        c = c_end + 1;
    }

    Ok(())
}

fn write_enriched_copy(
    in_wb: &mut Sheets<BufReader<fs::File>>,
    target_range: &Range<Data>,
    output_path: &Path,
    target_sheet: &str,
    header_info: &SheetHeaderInfo,
    fills_by_row: &HashMap<usize, String>,
    unmatched_rows: &HashSet<usize>,
) -> Result<(), NexaError> {
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let sheet_names = in_wb.sheet_names().to_vec();

    let mut out_wb = Workbook::new();
    let default_fmt = Format::new()
        .set_font_name(style::FONT_NAME)
        .set_font_size(10.0);
    out_wb
        .set_default_format(&default_fmt, 20, 64)
        .map_err(|e| NexaError::Excel(format!("Failed to set default workbook format: {e}")))?;
    let data_formats = CellFormats::new(true);
    let extra_formats = CellFormats::new(false);

    for sheet_name in sheet_names {
        let ws = out_wb.add_worksheet();
        ws.set_name(&sheet_name)
            .map_err(|e| NexaError::Excel(format!("Failed to name sheet '{sheet_name}': {e}")))?;

        if sheet_name == target_sheet {
            write_styled_target_sheet(
                ws,
                target_range,
                header_info,
                fills_by_row,
                unmatched_rows,
                &data_formats,
            )?;
        } else {
            let range = in_wb.worksheet_range(&sheet_name).map_err(|err| {
                NexaError::Excel(format!("Failed to read sheet '{sheet_name}': {err}"))
            })?;
            write_preserved_extra_sheet(ws, &range, &extra_formats)?;
        }
    }

    out_wb.save(output_path).map_err(|e| {
        NexaError::Excel(format!(
            "Failed to save autofilled workbook {}: {e}",
            output_path.display()
        ))
    })?;

    Ok(())
}

fn write_styled_target_sheet(
    ws: &mut Worksheet,
    range: &Range<Data>,
    header_info: &SheetHeaderInfo,
    fills_by_row: &HashMap<usize, String>,
    unmatched_rows: &HashSet<usize>,
    formats: &CellFormats,
) -> Result<(), NexaError> {
    let num_cols = header_info.raw_headers.len().max(range.width()).max(1);
    let first_abs_col = header_info.start_col;
    let last_abs_col = first_abs_col + (num_cols - 1) as u16;

    let (repeat_start, repeat_end, filter_row, freeze_row, freeze_col) =
        if header_info.effective_header_row == 2 {
            if header_info.has_hint_row {
                (0u32, 2u32, 2u32, 3u32, 1u16)
            } else {
                (0u32, 1u32, 1u32, 2u32, 1u16)
            }
        } else if header_info.effective_header_row == 1 {
            let fc = if num_cols > 1 { 1u16 } else { 0u16 };
            (0u32, 0u32, 0u32, 1u32, fc)
        } else {
            let hdr_r0 = (header_info.effective_header_row - 1) as u32;
            let end_r0 = hdr_r0 + u32::from(header_info.has_hint_row);
            let fc = if num_cols > 1 { 1u16 } else { 0u16 };
            (hdr_r0, end_r0, end_r0, end_r0 + 1, fc)
        };

    style::configure_data_sheet_page(ws, style::TAB_DATA, repeat_start, repeat_end)
        .map_err(|e| NexaError::Excel(format!("Failed to configure page setup: {e}")))?;
    ws.set_default_row_height(20.25);

    let header_fmt =
        style::table_header_format(style::GUIDE_TBL_HDR_BG, style::TEXT_PRIMARY, style::HERO_BG);
    let filled_int_fmt = style::autofill_filled_format();
    let filled_text_fmt = style::autofill_filled_format().set_num_format(style::FMT_TEXT);
    let missing_fmt = style::autofill_missing_format();
    let record_id_already_int_fmt = style::data_cell_format(
        Some(style::FMT_INT),
        FormatAlign::Center,
        false,
        false,
        true,
    );
    let record_id_already_text_fmt = style::data_cell_format(
        Some(style::FMT_TEXT),
        FormatAlign::Center,
        false,
        false,
        true,
    );

    let mut col_max_chars: Vec<usize> = (0..num_cols)
        .map(|i| {
            header_info
                .raw_headers
                .get(i)
                .map(|h| h.chars().count())
                .unwrap_or(0)
        })
        .collect();

    let (start_row, _) = range.start().unwrap_or((0, 0));
    let mut last_data_abs_row = filter_row;

    for (r_off, row_cells) in range.rows().enumerate() {
        let abs_row = start_row + r_off as u32;
        let excel_row_1based = abs_row as usize + 1;

        if header_info.effective_header_row == 2 && excel_row_1based == 1 {
            write_banner_row(ws, abs_row, first_abs_col, num_cols, row_cells)?;
            continue;
        }

        if excel_row_1based == header_info.effective_header_row {
            ws.set_row_height(abs_row, 32.0)
                .map_err(|e| NexaError::Excel(format!("Failed to set header row height: {e}")))?;
            for (c_off, max_chars) in col_max_chars.iter_mut().enumerate() {
                let abs_col = first_abs_col + c_off as u16;
                let text = row_cells
                    .get(c_off)
                    .map(clean_header_cell)
                    .unwrap_or_default();
                *max_chars = (*max_chars).max(text.chars().count());
                ws.write_string_with_format(abs_row, abs_col, &text, &header_fmt)
                    .map_err(|e| NexaError::Excel(format!("Failed to write header cell: {e}")))?;
            }
            continue;
        }

        if header_info.has_hint_row && excel_row_1based == header_info.effective_header_row + 1 {
            ws.set_row_height(abs_row, 34.0)
                .map_err(|e| NexaError::Excel(format!("Failed to set hint row height: {e}")))?;
            for (c_off, max_chars) in col_max_chars.iter_mut().enumerate() {
                let abs_col = first_abs_col + c_off as u16;
                let text = row_cells
                    .get(c_off)
                    .map(clean_header_cell)
                    .unwrap_or_default();
                let is_req = header_info
                    .required_cols
                    .get(c_off)
                    .copied()
                    .unwrap_or(false);
                let hint_fmt = style::hint_row_format(is_req, style::HERO_BG);
                let max_line = text
                    .lines()
                    .map(|line| line.chars().count())
                    .max()
                    .unwrap_or(0);
                *max_chars = (*max_chars).max(max_line);
                ws.write_string_with_format(abs_row, abs_col, &text, &hint_fmt)
                    .map_err(|e| NexaError::Excel(format!("Failed to write hint cell: {e}")))?;
            }
            continue;
        }

        if excel_row_1based < header_info.effective_header_row {
            for (c_off, cell) in row_cells.iter().enumerate() {
                let abs_col = first_abs_col + c_off as u16;
                if !is_calamine_blank(cell) {
                    write_calamine_cell(ws, abs_row, abs_col, cell, formats, false)?;
                }
            }
            continue;
        }

        let is_blank_row = row_cells.iter().all(is_calamine_blank)
            && !fills_by_row.contains_key(&excel_row_1based)
            && !unmatched_rows.contains(&excel_row_1based);
        if is_blank_row {
            continue;
        }

        last_data_abs_row = last_data_abs_row.max(abs_row);
        ws.set_row_height(abs_row, 21.0)
            .map_err(|e| NexaError::Excel(format!("Failed to set data row height: {e}")))?;

        for (c_off, max_chars) in col_max_chars.iter_mut().enumerate() {
            let abs_col = first_abs_col + c_off as u16;
            let cell = row_cells.get(c_off).unwrap_or(&Data::Empty);

            if abs_col == header_info.abs_record_id_col {
                if let Some(record_id) = fills_by_row.get(&excel_row_1based) {
                    *max_chars = (*max_chars).max(record_id.trim().chars().count());
                    write_record_id_value(
                        ws,
                        abs_row,
                        abs_col,
                        record_id,
                        &filled_int_fmt,
                        &filled_text_fmt,
                    )?;
                } else if unmatched_rows.contains(&excel_row_1based) {
                    ws.write_blank(abs_row, abs_col, &missing_fmt)
                        .map_err(|e| {
                            NexaError::Excel(format!("Failed to write missing recordId cell: {e}"))
                        })?;
                } else {
                    *max_chars = (*max_chars).max(cell_display_len(cell));
                    write_existing_record_id_cell(
                        ws,
                        abs_row,
                        abs_col,
                        cell,
                        &record_id_already_int_fmt,
                        &record_id_already_text_fmt,
                        formats,
                    )?;
                }
            } else {
                *max_chars = (*max_chars).max(cell_display_len(cell));
                write_calamine_cell(ws, abs_row, abs_col, cell, formats, true)?;
            }
        }
    }

    for (c_off, max_chars) in col_max_chars.iter().enumerate() {
        let abs_col = first_abs_col + c_off as u16;
        let min_w = if abs_col == header_info.abs_record_id_col {
            18.0
        } else {
            12.0
        };
        let width = ((*max_chars as f64) * 1.15 + 4.0).clamp(min_w, 42.0);
        ws.set_column_width(abs_col, width)
            .map_err(|e| NexaError::Excel(format!("Failed to set column width: {e}")))?;
    }

    ws.set_freeze_panes(freeze_row, freeze_col)
        .map_err(|e| NexaError::Excel(format!("Failed to set freeze panes: {e}")))?;
    ws.autofilter(filter_row, first_abs_col, last_data_abs_row, last_abs_col)
        .map_err(|e| NexaError::Excel(format!("Failed to set autofilter: {e}")))?;

    Ok(())
}

fn write_preserved_extra_sheet(
    ws: &mut Worksheet,
    range: &Range<Data>,
    formats: &CellFormats,
) -> Result<(), NexaError> {
    style::configure_summary_sheet_page(ws, style::TAB_GUIDE);

    let num_cols = range.width();
    let mut col_max_chars = vec![0usize; num_cols];
    let (start_row, start_col) = range.start().unwrap_or((0, 0));

    for (r_off, row_cells) in range.rows().enumerate() {
        let abs_row = start_row + r_off as u32;
        for (c_off, cell) in row_cells.iter().enumerate() {
            let abs_col = start_col as u16 + c_off as u16;
            if !is_calamine_blank(cell) {
                if c_off < col_max_chars.len() {
                    col_max_chars[c_off] = col_max_chars[c_off].max(cell_display_len(cell));
                }
                write_calamine_cell(ws, abs_row, abs_col, cell, formats, false)?;
            }
        }
    }

    for (c_off, max_chars) in col_max_chars.iter().enumerate() {
        let abs_col = start_col as u16 + c_off as u16;
        let width = ((*max_chars as f64) * 1.1 + 3.0).clamp(10.0, 50.0);
        ws.set_column_width(abs_col, width)
            .map_err(|e| NexaError::Excel(format!("Failed to set sheet column width: {e}")))?;
    }

    Ok(())
}

fn cell_display_len(cell: &Data) -> usize {
    match cell {
        Data::Empty => 0,
        Data::String(s) => s.lines().map(|l| l.chars().count()).max().unwrap_or(0),
        Data::DateTime(_) | Data::DateTimeIso(_) => 16,
        other => other.to_string().chars().count(),
    }
}

fn write_existing_record_id_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    cell: &Data,
    int_fmt: &Format,
    text_fmt: &Format,
    fallback: &CellFormats,
) -> Result<(), NexaError> {
    let res = match cell {
        Data::Int(i) => ws
            .write_number_with_format(row, col, *i as f64, int_fmt)
            .map(|_| ()),
        Data::Float(f) => {
            let fmt = if f.is_finite() && f.fract() == 0.0 {
                int_fmt
            } else {
                &fallback.float
            };
            ws.write_number_with_format(row, col, *f, fmt).map(|_| ())
        }
        Data::String(s) => ws
            .write_string_with_format(row, col, s, text_fmt)
            .map(|_| ()),
        _ => return write_calamine_cell(ws, row, col, cell, fallback, true),
    };
    res.map_err(|e| NexaError::Excel(format!("Failed to write existing recordId cell: {e}")))
}

fn write_calamine_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    cell: &Data,
    formats: &CellFormats,
    write_empty_cell: bool,
) -> Result<(), NexaError> {
    let res = match cell {
        Data::Empty => {
            if write_empty_cell {
                ws.write_blank(row, col, &formats.blank).map(|_| ())
            } else {
                Ok(())
            }
        }
        Data::String(s) => ws
            .write_string_with_format(row, col, s, &formats.text)
            .map(|_| ()),
        Data::Int(i) => ws
            .write_number_with_format(row, col, *i as f64, &formats.int)
            .map(|_| ()),
        Data::Float(f) => {
            let fmt = if f.is_finite() && f.fract() == 0.0 {
                &formats.int
            } else {
                &formats.float
            };
            ws.write_number_with_format(row, col, *f, fmt).map(|_| ())
        }
        Data::Bool(b) => ws
            .write_boolean_with_format(row, col, *b, &formats.bool_fmt)
            .map(|_| ()),
        Data::DateTime(dt) => match dt.as_datetime() {
            Some(naive) => {
                let d = naive.date();
                let t = naive.time();
                let edt_opt = if (1900..=9999).contains(&d.year()) {
                    ExcelDateTime::from_ymd(d.year() as u16, d.month() as u8, d.day() as u8)
                        .and_then(|e| {
                            e.and_hms(t.hour() as u16, t.minute() as u8, t.second() as u8)
                        })
                        .ok()
                } else {
                    None
                };
                if let Some(edt) = edt_opt {
                    let fmt = if t == NaiveTime::MIN {
                        &formats.date
                    } else {
                        &formats.datetime
                    };
                    ws.write_datetime_with_format(row, col, &edt, fmt)
                        .map(|_| ())
                } else {
                    ws.write_string_with_format(
                        row,
                        col,
                        naive.format("%Y-%m-%d %H:%M:%S").to_string(),
                        &formats.text,
                    )
                    .map(|_| ())
                }
            }
            None => ws
                .write_number_with_format(row, col, dt.as_f64(), &formats.float)
                .map(|_| ()),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => ws
            .write_string_with_format(row, col, s, &formats.text)
            .map(|_| ()),
        Data::Error(e) => ws
            .write_string_with_format(row, col, e.to_string(), &formats.text)
            .map(|_| ()),
    };
    res.map_err(|e| NexaError::Excel(format!("Failed to write Excel cell: {e}")))
}

fn write_record_id_value(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    record_id: &str,
    int_fmt: &Format,
    text_fmt: &Format,
) -> Result<(), NexaError> {
    let trimmed = record_id.trim();
    let is_plain_int = !trimmed.is_empty()
        && trimmed.len() <= 15
        && trimmed.bytes().all(|b| b.is_ascii_digit())
        && (!trimmed.starts_with('0') || trimmed == "0");

    let res = if is_plain_int && let Ok(num) = trimmed.parse::<i64>() {
        ws.write_number_with_format(row, col, num as f64, int_fmt)
            .map(|_| ())
    } else {
        ws.write_string_with_format(row, col, trimmed, text_fmt)
            .map(|_| ())
    };
    res.map_err(|e| NexaError::Excel(format!("Failed to write autofilled recordId: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::future::Future;

    use async_trait::async_trait;
    use nexa_platform::api::transport::ApiTransport;
    use nexa_platform::config::AppSettings;
    use nexa_platform::storage::SqliteStore;
    use tempfile::tempdir;

    use crate::health_checkup::HealthCheckupModule;

    fn assert_send_future<F: Future + Send>(_: &F) {}

    struct StubTransport {
        responses: VecDeque<Value>,
        calls: Vec<String>,
    }

    #[async_trait]
    impl ApiTransport for StubTransport {
        async fn get_json(
            &mut self,
            path: &str,
            _query: &[(&str, String)],
        ) -> Result<Value, NexaError> {
            self.calls.push(path.to_string());
            Ok(self.responses.pop_front().unwrap_or(Value::Null))
        }

        async fn post_json(&mut self, path: &str, _body: &Value) -> Result<Value, NexaError> {
            self.calls.push(path.to_string());
            Ok(self.responses.pop_front().unwrap_or(Value::Null))
        }

        async fn put_json(&mut self, path: &str, _body: &Value) -> Result<Value, NexaError> {
            self.calls.push(path.to_string());
            Ok(self.responses.pop_front().unwrap_or(Value::Null))
        }

        async fn delete_json(&mut self, path: &str) -> Result<Value, NexaError> {
            self.calls.push(path.to_string());
            Ok(self.responses.pop_front().unwrap_or(Value::Null))
        }

        async fn post_multipart_text(
            &mut self,
            path: &str,
            _fields: &[(&str, String)],
        ) -> Result<Value, NexaError> {
            self.calls.push(path.to_string());
            Ok(self.responses.pop_front().unwrap_or(Value::Null))
        }

        fn is_cancelled(&self) -> bool {
            false
        }
    }

    #[test]
    fn autofill_lookup_keeps_normalized_facility_context_and_omits_irrelevant_columns() {
        let dir = tempdir().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("config"));
        let mappings = HsskMappingService::new(settings).with_workspace_config_dir(None);
        let module = HealthCheckupModule;
        let mapping = mappings
            .load_for_mode(&module, BatchMode::Update, None)
            .unwrap();
        let svc = HsskAutofillService::new(
            Arc::new(SqliteStore::open_in_memory().unwrap()),
            mappings,
            HsskConfig::default(),
        );
        let path = dir.path().join("lookup.xlsx");
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
            .unwrap();
        ws.write_string(0, 1, "Notes").unwrap();
        ws.write_string(0, 2, "Mã hồ sơ").unwrap();
        ws.write_string(0, 3, "Ma\u{0303}\tCơ sở KCB  thực hiện khám*")
            .unwrap();
        ws.write_string(1, 0, "SYNTHETIC").unwrap();
        ws.write_string(1, 1, "Unrelated").unwrap();
        ws.write_string(1, 3, " FAC-01 ").unwrap();
        wb.save(&path).unwrap();

        let pass = svc
            .run_offline_pass(&module, &path, None, &mapping)
            .unwrap();
        assert_eq!(pass.raw_rows.len(), 1);
        let row = &pass.raw_rows[0];
        assert!(!row.raw.contains_key("Notes"));
        let coerced = coerce_row(row, &pass.slim_mapping, module.schema());
        let facility = nexa_tabular::excel::coerce::extract_row_facility_code(
            &coerced,
            Some("healthfacilitiesId"),
        );
        assert_eq!(facility.as_deref(), Some("FAC-01"));
    }

    #[test]
    fn autofill_workbook_online_future_is_send() {
        fn check_send(svc: &HsskAutofillService, module: &dyn ClinicalModule, path: &Path) {
            let fut = svc.autofill_workbook_online(
                module,
                path,
                None,
                None,
                None,
                None,
                None,
                CancellationToken::new(),
            );
            assert_send_future(&fut);
        }
        let _ = check_send;
    }

    #[tokio::test]
    async fn autofill_single_open_online_preserves_extra_sheets_and_fills_offline_and_online() {
        let dir = tempdir().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("config"));
        let store = Arc::new(SqliteStore::open(&dir.path().join("nexa.db")).unwrap());
        let mapping_svc = HsskMappingService::new(settings);
        let svc =
            HsskAutofillService::new(store.clone(), mapping_svc.clone(), HsskConfig::default());
        let module = HealthCheckupModule;
        let mapping = mapping_svc
            .load_for_mode(&module, BatchMode::Update, None)
            .unwrap();

        // Seed row 1 in SQLite ledger for offline match
        let ns = ledger_namespace(HSSK_PROVIDER_ID, module.id());
        store
            .mark_pending(&ns, "001090000001|17/06/2026", 1_700_000_000.0)
            .unwrap();
        store
            .mark_done(
                &ns,
                "001090000001|17/06/2026",
                Some("1001"),
                Some("77001"),
                1_700_000_001.0,
            )
            .unwrap();

        // Build a 2-sheet workbook: Data sheet + extra reference sheet
        let input_path = dir.path().join("multi_sheet.xlsx");
        let mut wb = Workbook::new();
        {
            let ws = wb.add_worksheet();
            ws.set_name("DuLieu").unwrap();
            ws.write_string(0, 0, "Số CCCD/Mã định danh công dân*")
                .unwrap();
            ws.write_string(0, 1, "Ngày khám*").unwrap();
            ws.write_string(0, 2, "Mã hồ sơ").unwrap();
            // Row 2: offline match
            ws.write_string(1, 0, "001090000001").unwrap();
            ws.write_string(1, 1, "17/06/2026").unwrap();
            // Row 3: online match
            ws.write_string(2, 0, "001090000002").unwrap();
            ws.write_string(2, 1, "18/06/2026").unwrap();
        }
        {
            let extra = wb.add_worksheet();
            extra.set_name("DM Ghi chu").unwrap();
            extra.write_string(0, 0, "Ghi chu goc").unwrap();
            extra.write_string(1, 0, "Du lieu phu").unwrap();
        }
        wb.save(&input_path).unwrap();

        let mut transport = StubTransport {
            responses: VecDeque::from([
                // resolve_patient search response for row 3
                json!({
                    "data": [{
                        "patientId": 2002,
                        "identification": "001090000002",
                        "fullname": "Nguyen Van B"
                    }]
                }),
                // MEDICAL_RECORDS_GET_ALL_PATH response for patient 2002
                json!({
                    "data": {
                        "content": [{
                            "medicalRecordId": 88002,
                            "examinationDate": "2026-06-18T07:00:00+07:00"
                        }],
                        "totalElements": 1,
                        "totalPages": 1,
                        "last": true
                    }
                }),
            ]),
            calls: Vec::new(),
        };

        let summary = svc
            .autofill_with_mapping_online(&module, &input_path, None, &mapping, &mut transport)
            .await
            .unwrap();

        assert_eq!(summary.total_rows, 2);
        assert_eq!(summary.matched_offline, 1);
        assert_eq!(summary.matched_online, 1);
        assert_eq!(summary.matched, 2);
        assert_eq!(summary.unmatched, 0);
        assert_eq!(transport.calls.len(), 2);

        // Verify output workbook contains both sheets with exact enriched + preserved cells
        let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
        assert_eq!(out_wb.sheet_names(), &["DuLieu", "DM Ghi chu"]);

        let data_range = out_wb.worksheet_range("DuLieu").unwrap();
        let data_rows: Vec<&[Data]> = data_range.rows().collect();
        assert_eq!(data_rows[1][2].to_string(), "77001");
        assert_eq!(data_rows[2][2].to_string(), "88002");

        let extra_range = out_wb.worksheet_range("DM Ghi chu").unwrap();
        let extra_rows: Vec<&[Data]> = extra_range.rows().collect();
        assert_eq!(extra_rows[0][0].to_string(), "Ghi chu goc");
        assert_eq!(extra_rows[1][0].to_string(), "Du lieu phu");
    }
}
