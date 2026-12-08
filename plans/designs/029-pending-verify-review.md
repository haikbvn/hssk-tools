Status: awaiting maintainer decision — if approved, a build plan should be added to plans/ as the next number.

# Design: Operator Review Workflow for `PENDING_VERIFY` Creates Before Retry

> Grounded against HEAD `54d1064` (post-Plans `022`, `025`, and `028`). This document specifies
> the design only — **zero production Rust, SQL, Cargo, or test changes** are made here.

## Context & Problem Statement

Nexa's write-ahead deduplication ledger (`crates/nexa-platform/src/storage/sqlite.rs:24-35`,
`crates/nexa-batch/src/runner.rs:653-749`) persists every live create as `pending` in SQLite
(`PRAGMA synchronous = FULL`) *before* `op.execute_send` and upgrades it to `done` *only* on
confirmed API success. Once a row is left in `pending`, subsequent runs skip it with
`RowStatus::PendingVerify` unless the operator opts into `--retry-pending` (CLI) or *Retry pending
verification* (GUI).

Today, operators have **no way to inspect or selectively resolve** `pending` entries:

- `StateStore` (`crates/nexa-platform/src/storage/mod.rs:124-154`) exposes `has_pending(namespace)`
  and `reset_namespace(namespace)` (all-or-nothing wipe), but no `list_pending` or per-key
  resolution methods.
- `HsskBatchService` (`crates/nexa-tool-hssk/src/services/batch.rs:511-524`) exposes only
  `has_pending_ledger(&self, module_id)` -> `bool` and `reset_module_ledger(&self, module_id)`.
- `BatchJobController` (`crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs:147, 176, 449,
  924-925`) sets `has_pending_verify` **only** when a batch run finishes in the current session with
  `RowStatus::PendingVerify > 0` — closing/reopening the app, switching files/modes, or validating
  clears it even though `pending` rows remain in `nexa.db`.
- Enabling `--retry-pending` / *Retry pending* is a blunt all-or-nothing override: if 1 of 3
  `pending` rows actually committed on `hososuckhoe.com.vn` before a timeout, retrying all 3 creates
  a duplicate permanent checkup record on the portal.

---

## 1. Failure Modes & Scope

### 1.1 Scope

- **In scope**: `Create` workflows with `BatchOperation::uses_ledger() == true`, specifically
  `HealthCheckupCreateOp` (`crates/nexa-tool-hssk/src/health_checkup/ops.rs:121-123`) in namespace
  `hssk:health-checkup` (`crates/nexa-platform/src/storage/mod.rs:13-19`), plus any future
  ledger-backed `ClinicalModule` `Create` workflow via the same `StateStore` contract.
- **Out of scope**:
  - `HealthCheckupDeleteOp` (`ops.rs:448-450` sets `uses_ledger() == false` — deletes never write
    to `ledger_entries`).
  - `BatchMode::Update` (`HealthCheckupModule` sets `supports_update: false` and `HsskCommand::Update`
    passes `retry_pending = false` at `crates/nexa-cli/src/tools/hssk.rs:288-291`).
  - `ExecutionMode::DryRun` (`runner.rs:642-652` never calls `mark_pending`). Note, however, that
    Dry-run **still checks** `store.get_state(&namespace, &key)` (`runner.rs:502-524`) and emits
    `RowStatus::PendingVerify` for pre-existing `pending` rows unless `retry_pending` is enabled.

### 1.2 Every Path That Leaves `LedgerState::Pending`

In `BatchRunner::run_with_sinks` (`crates/nexa-batch/src/runner.rs:653-664`), once a live `Create`
row passes `coerce_row`, `prepare_row` (patient resolution, catalog/ICD-10 validation, payload
build), and has no `early_outcome`, `store.mark_pending(&namespace, &key, now_unix_secs())?`
commits `state = 'pending'` (`entity_id = NULL, record_id = NULL` on conflict,
`sqlite.rs:257-266`) immediately before `op.execute_send(&prepared, transport).await` (`runner.rs:666`).
`store.mark_done` (`runner.rs:739-749`) executes **only** when `execute_send` returns `Ok(send_outcome)`.

Every path that leaves `ledger_entries.state = 'pending'` is:

1. **Process crash / SIGKILL / power loss mid-send** — between `store.mark_pending`
   (`runner.rs:660`) and `store.mark_done` (`runner.rs:742`). Server state is unknown (bytes may
   or may not have been processed by `hososuckhoe.com.vn`).
2. **User cancellation during `execute_send`** — `Err(NexaError::BatchCancelled)` (`runner.rs:668-672`)
   aborts the batch loop immediately while the in-flight row stays `pending`.
3. **Authentication expiry mid-send** — `Err(NexaError::AuthExpired(_))` (`runner.rs:673-688`,
   triggered on HTTP `401` at `crates/nexa-platform/src/api/client.rs:447-452`) emits
   `RowStatus::AuthExpired` and aborts the batch; the row stays `pending` (server almost certainly
   rejected the request, though `mark_pending` already committed).
4. **Rate limit / circuit breaker / pre-connect retry exhaustion mid-send** —
   `Err(NexaError::RateLimited(_))` (`runner.rs:689-704`) from open circuit breaker
   (`client.rs:367-372`), `429` retry exhaustion (`client.rs:459-474`), or pre-connect
   `err.is_connect()` retry exhaustion (`client.rs:430-440`) emits `RowStatus::RateLimited` and
   aborts; the row stays `pending`.
5. **Plan `022` `UncertainOutcome` (post-connect ambiguity)** — `HealthCheckupCreateOp::execute_send`
   (`ops.rs:400-411`) calls `api::sync_create_checkup` (`crates/nexa-tool-hssk/src/health_checkup/api.rs:466-478`)
   -> `ThrottledApiClient::post_multipart_text_once` (`client.rs:247-260`,
   `RetryPolicy::NonIdempotentWrite`). Four distinct sub-paths return `NexaError::UncertainOutcome`
   without retrying, leaving the row `pending` and emitting `RowStatus::PendingVerify` (counted in
   `RunSummary::failed_count` via `is_failed_status` at `runner.rs:107-118, 208-221`):
   - Post-connect `req.send()` error (`!err.is_connect()`, e.g., read timeout or connection reset
     after request bytes were sent, `client.rs:430-433`).
   - HTTP `500..=599` post-send (`client.rs:454-457`).
   - `resp.text().await` read failure (`client.rs:476-483`).
   - HTTP `200` with non-JSON-object body (e.g., HTML login/gateway page falling back to
     `Value::String` at `client.rs:508`, rejected by `ensure_json_object_success` at
     `api.rs:405-411`).
6. **Deterministic post-`mark_pending` error** — HTTP `4xx` other than `401`/`429` (`client.rs:493-501`)
   or HTTP `200` JSON error envelopes (`code == 10000`, `success == false`, `error == true`, or
   non-`0`/`200` `code` at `api.rs:385-390, 413-455`) return `Err(NexaError::ApiError { .. })` at
   `runner.rs:717-727`, emitting `RowStatus::Failed` while leaving the write-ahead `pending` row in
   SQLite (so subsequent runs without `--retry-pending` skip it as `PendingVerify`).
7. **Failed retry attempt before `execute_send`** — when `opts.retry_pending == true`
   (`runner.rs:515-523`), if `prepare_row` subsequently fails (`PatientNotFound`,
   `UnverifiedPatientMatch`, `MultiMatch`, `PayloadInvalid`, `AuthExpired`, `RateLimited`) or
   returns `early_outcome` (`runner.rs:529-635`), `mark_done` is never reached and the prior
   `pending` entry remains `pending`.

---

## 2. Data Model & `StateStore` Contract

### 2.1 `ledger_entries` v1 vs Optional v2 Diagnostic Metadata

Current schema (`SCHEMA_VERSION_V1 = 1` at `crates/nexa-platform/src/storage/sqlite.rs:14, 24-35`):

```sql
CREATE TABLE IF NOT EXISTS ledger_entries (
    namespace   TEXT NOT NULL,
    dedup_key   TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('pending', 'done')),
    entity_id   TEXT,
    record_id   TEXT,
    updated_at  REAL NOT NULL,
    PRIMARY KEY (namespace, dedup_key)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_ledger_namespace_state
    ON ledger_entries (namespace, state);
```

- **`dedup_key` composition**: `HealthCheckupCreateOp::dedup_key` (`ops.rs:51-58, 129-138`) formats
  `make_dedup_key(id, dt)` (`crates/nexa-tabular/src/excel/reader.rs:144-150`) as
  `<escaped_identifier>|<escaped_DD/MM/YYYY>` (escaping `\` and `|`).
- **Privacy boundary (`SECURITY.md:39-47, 59, 70-72`)**: `nexa.db` must never store full patient
  names, clinical values, raw Excel payloads, or server response bodies. Existing `dedup_key` already
  carries the row identifier + exam date (required for deduplication); **no patient name, phone
  number, address, or clinical payload** may be added.

**Evaluation: v1-only vs `PRAGMA user_version = 2`**:

| Option | Columns added | Pros | Cons |
|---|---|---|---|
| **Option A: v1-only (no migration)** | None (`namespace, dedup_key, state, entity_id, record_id, updated_at`) | Zero schema migration risk; backward-compatible if an older binary opens `nexa.db`; zero risk of accidentally persisting PII in a diagnostic string. | Review UI/CLI cannot show *why* a row stayed `pending` (e.g., `UncertainOutcome` vs `ApiError 400` vs crash) or which `run_id` created it unless correlated against `runs` / `events.jsonl` by timestamp. |
| **Option B: v2 migration (`PRAGMA user_version = 2`)** | `last_run_id TEXT NULL`, `last_error_code TEXT NULL` (bounded enum/HTTP token such as `"uncertain_timeout"`, `"http_502"`, `"http_400"`, `"auth_expired"`, `"interrupted"` — **never** free-text messages) | Operator sees immediately whether a row failed deterministically (`http_400`) vs ambiguously (`uncertain_timeout`) without opening `events.jsonl`; `last_run_id` links directly to Run History. | Requires `migrate()` (`sqlite.rs:151-166`) `ALTER TABLE ledger_entries ADD COLUMN ...` and breaks opening a v2 DB with an older v1 binary (`sqlite.rs:162-164` rejects unknown `user_version`). |

**Recommendation**: **Option B (`PRAGMA user_version = 2`) with strictly non-PII bounded columns
`last_run_id TEXT` and `last_error_code TEXT`**, *or* defer to Option A if maintainer prefers zero
downgrade friction (see §7 Q1). Under Option B:
- `last_error_code` stores **only** static machine tokens (`"in_flight"`, `"uncertain_transport"`,
  `"uncertain_5xx"`, `"uncertain_non_json"`, `"http_4xx"`, `"api_error"`, `"auth_expired"`,
  `"rate_limited"`, `"cancelled"`), never raw error strings or server bodies.
- `mark_pending` sets `last_run_id` (if supplied) and `"in_flight"` before `execute_send`; on post-send
  `Err` in `BatchRunner`, a best-effort `record_pending_outcome` updates `last_error_code` (`mark_done`
  clears `last_error_code = NULL`).
- Even with Option A, `list_pending` and the entire review + cross-check workflow work cleanly using
  `dedup_key` + `updated_at` alone.

### 2.2 `StateStore` Trait Additions (`crates/nexa-platform/src/storage/mod.rs`)

Add a non-PII DTO and three explicit pending-lifecycle methods to `StateStore` (`mod.rs:122-155`):

```rust
/// Non-PII ledger entry returned by [`StateStore::list_pending`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingLedgerEntry {
    pub namespace: String,
    pub dedup_key: String,
    pub entity_id: Option<String>,
    pub record_id: Option<String>,
    pub updated_at: f64,
    // If Option B (v2) is approved:
    // pub last_run_id: Option<String>,
    // pub last_error_code: Option<String>,
}

/// Outcome of mutating a single `pending` ledger entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingMutationOutcome {
    /// Entry existed with `state = 'pending'` and was updated/removed.
    Applied,
    /// Entry was missing or already `state = 'done'` (no-op; protects `done` rows).
    NotPending,
}
```

Required `StateStore` methods (implemented in `SqliteStore` using `idx_ledger_namespace_state` at
`sqlite.rs:34-35`):

1. `fn list_pending(&self, namespace: &str) -> Result<Vec<PendingLedgerEntry>, StorageError>;`
   - SQL:
     `SELECT namespace, dedup_key, entity_id, record_id, updated_at FROM ledger_entries WHERE namespace = ?1 AND state = 'pending' ORDER BY updated_at ASC, dedup_key ASC`
   - Uses `idx_ledger_namespace_state (namespace, state)`.
2. `fn count_pending(&self, namespace: &str) -> Result<usize, StorageError>;`
   - Lightweight count for GUI badges/banners without allocating full rows if unneeded (`SELECT COUNT(*) FROM ledger_entries WHERE namespace = ?1 AND state = 'pending'`).
3. `fn resolve_pending_done(&self, namespace: &str, dedup_key: &str, entity_id: Option<&str>, record_id: Option<&str>, now_secs: f64) -> Result<PendingMutationOutcome, StorageError>;`
   - **Conditional update only**:
     `UPDATE ledger_entries SET state = 'done', entity_id = ?3, record_id = ?4, updated_at = ?5 WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'pending'`
   - Returns `Applied` if `changed == 1`, `NotPending` if `changed == 0`. Never overwrites an
     already-`done` row's `entity_id`/`record_id` on a stale/TOCTOU resolution request.
4. `fn clear_pending_entry(&self, namespace: &str, dedup_key: &str) -> Result<PendingMutationOutcome, StorageError>;`
   - **Conditional delete only**:
     `DELETE FROM ledger_entries WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'pending'`
   - Returns `Applied` if `changed == 1`, `NotPending` if `changed == 0`. Strictly refuses to delete
     `state = 'done'` rows (unlike `reset_namespace`, which deletes both `pending` and `done`).

### 2.3 Key Parsing Helper & `HsskBatchService` Facade

- Add a pure unescape/split helper next to `make_dedup_key` (`crates/nexa-tabular/src/excel/reader.rs:144-150`), e.g. `parse_dedup_key(key: &str) -> Option<(String, String)>`, reversing `escape_key_part` (`\\` and `\|`) so identifiers containing `|` or `\` round-trip accurately into `(identifier, exam_date_raw)`.
- Expose `list_pending_ledger(&self, module_id: &str)`, `pending_ledger_count(&self, module_id: &str)`, `resolve_pending_done(...)`, and `clear_pending_entry(...)` on `HsskBatchService` (`crates/nexa-tool-hssk/src/services/batch.rs:511-524`), with mutations acquiring `RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?`.

---

## 3. Optional Read-Only Portal Cross-Check

### 3.1 Design & Reuse of Existing Sequential Primitives

The portal cross-check answers one question per `pending` entry: *"Does `hososuckhoe.com.vn`
already have a health-checkup record matching this `(identifier, exam_date)`?"*

It reuses the exact read-only primitives already hardened by Plans `022` and `025` in
`crates/nexa-tool-hssk/src/patient.rs` and `crates/nexa-tool-hssk/src/services/autofill.rs`:

1. **Preconditions**:
   - Opt-in only (button click in GUI review dialog, or `--verify-online` in CLI).
   - Acquire `RunLock::acquire_for_tool(settings, HSSK_PROVIDER_ID)` (same pattern as
     `autofill_workbook_online` at `autofill.rs:194`) and require a valid token via
     `HsskSessionService::load_valid_token()` (`autofill.rs:216`).
   - Construct a strictly sequential `HsskApiClient` (`&mut self`, `ThrottledApiClient`) honoring
     `--delay` / UI `delay_secs` and `CancellationToken` (`autofill.rs:227-228, 257-259`).
   - Keep `header_profile` / facility context consistent with `autofill_workbook_online`
     (`autofill.rs:219-228`).
2. **Per-entry read-only lookup loop**:
   - Parse `dedup_key` into `(identifier, date_str)` via `parse_dedup_key`.
   - Normalize `date_str` to UTC+7 `YYYY-MM-DD` using `autofill.rs`'s `normalize_exam_date_str`
     (`autofill.rs:708-741`, accepting `DD/MM/YYYY`, `YYYY-MM-DD`, RFC3339, etc.).
   - If `identifier` is blank, classify immediately without network calls.
   - **Step A (patient lookup)**: call `resolve_patient(transport, identifier, &search_spec, None, None)`
     (`crates/nexa-tool-hssk/src/patient.rs:108-191`), enforcing `echoed_exact` over `ECHOED_ID_FIELDS`
     (`patient.rs:24-32, 87-92, 124-134`) and `MultiMatchPolicy::Error` (default safe config).
     - `PatientNotFound` -> `PortalCheckStatus::PatientNotFound` (no checkup can exist for a
       non-existent patient unless search index is stale — see §3.2).
     - `UnverifiedPatientMatch` / `MultiMatch` -> `PortalCheckStatus::AmbiguousOrIncomplete` (never
       guess a patient).
     - `BatchCancelled` / `AuthExpired` / `RateLimited` -> abort the cross-check cleanly and return
       partial results collected so far (plus abort reason).
   - **Step B (paginated checkup list)**: call `fetch_all_patient_records(transport, &resolved.patient_id, ONLINE_RECORDS_PAGE_SIZE, ONLINE_RECORDS_MAX_PAGES)`
     (`autofill.rs:48-51, 589-668`, `50` records/page, up to `20` pages = `1000` records, deduplicated
     by `medicalRecordId` and validating `extract_pagination_meta` at `autofill.rs:560-585`).
     - If `RecordsFetch::Incomplete` (hit `max_pages` or `observed_total_elements > collected.len()` at
       `autofill.rs:636-667`) -> `PortalCheckStatus::AmbiguousOrIncomplete`.
     - If `RecordsFetch::Complete(records)`:
       - When `target_exam_date` (`Some(ymd)`) is present: count records whose `examinationDate`
         normalizes (`autofill.rs:686-741`) to `ymd`.
         - `1` match -> `PortalCheckStatus::FoundUnique { patient_id, record_id, exam_date_ymd }`.
         - `0` matches -> `PortalCheckStatus::NotFoundOnDate { patient_id, exam_date_ymd, total_records_checked }`.
         - `>= 2` matches -> `PortalCheckStatus::AmbiguousOrIncomplete { reason: MultipleRecordsOnDate(n) }`.
       - When `target_exam_date` is `None` (blank date in original Excel row):
         - **Differ from `autofill.rs:766-768`**: `autofill` matches `parsed.len() == 1` when no date
           is supplied; for duplicate-create prevention, if `dedup_key` had no exam date, we should
           report `AmbiguousOrIncomplete` (listing record count + IDs if 1) rather than claiming
           an exact date match, unless `records.is_empty()` (`NotFoundOnDate`).

### 3.2 Strict Advisory Contract

- **Read-only guarantee**: Cross-check sends **only** read/search POSTs (`SEARCH_PATH`,
  `MEDICAL_RECORDS_GET_ALL_PATH`) and **never** calls `CREATE_PATH`, `DELETE_4210_PATH`, `mark_done`,
  or `clear_pending_entry`.
- **Advisory statuses** rendered to the operator:
  - `FoundUnique`: *"Found 1 matching checkup on YYYY-MM-DD (Record ID …)"* — suggests **Mark Done**
    (carrying `patient_id` and `record_id` to pre-fill `resolve_pending_done`).
  - `NotFoundOnDate` / `PatientNotFound`: *"No matching checkup found on YYYY-MM-DD (checked N
    record(s))"* — suggests **Clear Pending (Allow Retry)**, while reminding the operator of portal
    visibility lag / `PatientNotFound` caveats.
  - `AmbiguousOrIncomplete`: *"Ambiguous or incomplete result (…)"* (e.g., multiple patients,
    multiple checkups on same date, or truncated pagination > 1000 records) — **no recommendation**;
    operator must check `hososuckhoe.com.vn` manually.
  - `Error` / `Unchecked`: network/HTTP error or not yet checked.
- **No auto-mutation**: Even on `FoundUnique` or `NotFoundOnDate`, `ledger_entries` is modified
  **only** after an explicit operator action + confirmation.

---

## 4. Operator UX (GUI + CLI)

### 4.1 GUI (`crates/nexa-gui/src/tools/hssk/`)

#### A. Fixing `has_pending_verify` Hydration Gap

In `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs:147, 165-178, 449, 924-925`,
`ContextSafetyState::has_pending_verify` currently tracks only the *last in-memory run outcome* and
is cleared by `reset_for_context_change` (`:165-169`) and `try_begin_validation_finish` (`:449`).

- Replace/augment this with DB-backed pending awareness: store `pending_count: usize` (derived from
  `StateStore::count_pending("hssk:<module_id>")`) on `BatchJobController`, refreshed off the UI
  thread via `spawn_tokio_once` / background task (honoring Plan `028`'s zero-UI-thread-SQLite rule)
  whenever:
  1. The HSSK tool mounts or `BatchJobController` initializes,
  2. `module_id` or `batch_mode` changes,
  3. A batch run finishes (`BatchStreamMsg::Finished`),
  4. A pending-review mutation or `reset_module_ledger` completes.
- `has_pending_verify()` becomes `self.pending_count > 0` (and `clear_check_and_run_state()` no
  longer erases DB-backed `pending_count` when re-validating an Excel file!).

#### B. Entry Points in `BatchWorkspaceView`

1. **Band 4 (`batch_workspace.rs:2121-2123, 2203-2217`)**:
   - Keep `ws-retry-pending` gated by `mode == BatchMode::Create && (b.has_pending_verify() || retry_pending)`.
   - Place a compact secondary/outline button **`"Review pending ({n})…"` / `"Xem xét ({n})…"`**
     immediately alongside `ws-retry-pending` whenever `mode == BatchMode::Create && b.has_pending_verify()`
     (disabled while `busy`).
2. **Contextual banner (`batch_workspace.rs:2366-2558`)**:
   - Note that `PendingVerify` is already counted in `RunSummary::failed_count()` (`runner.rs:107-118,
     208-221`), so post-run `failed_count > 0` enters `batch_workspace.rs:2512-2535`.
   - When `mode == BatchMode::Create && b.has_pending_verify()`, add a `BannerAction` (*"Review
     pending…"* / *"Xem xét dòng chờ…"*) on the post-run warning banner when `summary.count(RowStatus::PendingVerify) > 0`,
     and surface a persistent non-blocking warning slot (between priority 4 autofill strip and
     priority 5 post-run summary, or when `last_outcome` is `None` on startup) when `pending_count > 0`
     from a prior session.
   - `results_panel.rs:246-251` hint text (`RowStatus::PendingVerify`) can also align with the new
     review dialog.

#### C. Pending Review Modal Dialog (`PendingVerifyReviewDialog`)

Follow the exact retained-entity and safety patterns of `login_dialog.rs:18-22, 63-108` and
`confirm_production.rs:31-61, 348-381, 520-591`:

- **Retained view entity**: Construct `Entity<PendingVerifyReviewView>` **outside**
  `window.open_dialog(...)` so async progress / portal check updates never reset scroll or filter
  state (`login_dialog.rs:63-75`).
- **Dialog chrome**: `.centered()`, `.on_ok(|_, _, _| false)`, dynamic
  `.keyboard(!checking).overlay_closable(!checking).close_button(!checking)` while an online
  cross-check or ledger commit is running.
- **Header & summary strip** (modeled on `render_autofill_strip` at `batch_workspace.rs:1991-2035`):
  - Shows active module (`health-checkup`), count of `pending` entries in `nexa.db`, and a clear
    advisory notice: *"Portal check is read-only. Nothing changes in the ledger until you confirm an
    action."*
  - Top-bar button: **"Check portal (read-only)"** (disabled if offline/unauthenticated — offering a
    *"Sign in…"* prompt via `RequestSignIn` — or while checking; replaced by **"Stop"** using
    `CancellationToken` during active checks).
- **Row list columns**:
  1. **Identifier & Exam Date** (parsed from `dedup_key`, e.g., `001090000001` · `05/12/2026`).
  2. **Recorded at** (local-formatted `updated_at`, plus `last_error_code` / `last_run_id` if v2 is
     approved).
  3. **Workbook match** (optional: if an Excel file is currently loaded in `BatchWorkspaceView` and
     has been read/validated, show `Row N` badge when a loaded row produces the same `dedup_key`,
     without persisting any workbook PII).
  4. **Portal cross-check badge** (`SemanticTone` via `shared/theme.rs:326-348`: `Muted` *Unchecked*,
     `Success` *Found 1 on portal (ID …)*, `Warning` *Not found on portal*, `Danger`/`Warning`
     *Ambiguous / Incomplete*).
  5. **Per-row explicit actions**:
     - **Mark Done (Confirmed on portal)**: transitions `pending` -> `done` (storing `entity_id` and
       `record_id` if returned by `FoundUnique`, or optional manual `record_id` input).
     - **Clear Pending (Allow Retry)**: deletes the `pending` row so the next normal run (even
       *without* `--retry-pending`) will process it again.
- **Cancel-focused confirmation before every mutation**:
  - Clicking **Mark Done** or **Clear Pending** opens a nested or inline Cancel-focused confirmation
    step (`ConfirmProductionPolicy` pattern: `initial_focus: ConfirmAction::Cancel`,
    `on_stray_enter -> Cancel`, `on_escape -> Cancel`, `Rc<Cell<bool>>` initial focus on Cancel,
    Cancel `.secondary()` before action button; see `confirm_production.rs:31-61, 565-591` and
    `tool_manager_view.rs:432-482`).
  - On confirm: acquire `RunLock::acquire_for_tool(&settings, HSSK_PROVIDER_ID)` on the worker task,
    apply `resolve_pending_done` or `clear_pending_entry`, reload `list_pending`, and emit refresh so
    `BatchJobController::pending_count` and Band 4 update immediately.

#### D. Bilingual i18n Keys (`crates/nexa-gui/src/i18n/`)

All new `TextKey` variants must be registered in `ALL_TEXT_KEYS` (`i18n/mod.rs:624-687`) with
non-empty VI + EN strings, typographic `'…'` (never `'...'`), no `'ledger.jsonl'`/`'HSSK Tools'`/`'hssk.db'`,
and no `'⚠'` or ALL CAPS in action button labels.

### 4.2 CLI (`crates/nexa-cli/src/tools/hssk.rs`)

Add a `Pending` subcommand under `HsskCommand` (`crates/nexa-cli/src/tools/hssk.rs:25-181`),
automatically guarded by `ensure_tool_enabled(&settings, HSSK_TOOL_ID)` at `crates/nexa-cli/src/main.rs:68-74`:

```
nexa hssk pending list [--verify-online] [--input <XLSX>] [--mapping <PATH>] [--delay <SECS>] [--module <ID>]
nexa hssk pending resolve --key <KEY> (--mark-done [--record-id <ID>] [--entity-id <ID>] | --allow-retry) [--yes] [--module <ID>]
```

- **`nexa hssk pending list`**:
  - Calls `ensure_mode_supported` / `registry().resolve(&args.module)`.
  - Reads `list_pending_ledger(&args.module)` (offline, zero network, no `RunLock` needed for pure
    SQLite read — or brief read).
  - If `--input <XLSX>` is provided: loads mapping (`load_for_mode(module, BatchMode::Create, args.mapping)`)
    and reads rows (`reader::read_rows`) to annotate matching `row_index` for each `dedup_key`
    (read-only, never mutates workbook or DB).
  - If `--verify-online` is provided: validates `--delay` (`validate_delay` at `hssk.rs:706`), loads
    valid token (`load_valid_token()`), acquires `RunLock::acquire_for_tool`, attaches Ctrl+C
    `CancellationToken` (`hssk.rs:712-719`), and runs the sequential read-only portal cross-check
    from §3.1, printing each row's `dedup_key`, `updated_at`, optional `row_index`, and advisory
    portal verdict + exact `resolve` command hint.
  - Exits `0` cleanly when `pending` is empty (printing `"No pending ledger entries for module '<id>'."`).
- **`nexa hssk pending resolve`**:
  - Enforces clap `ArgGroup` requiring exactly one of `--mark-done` or `--allow-retry` (`--record-id`
    and `--entity-id` require `--mark-done`).
  - Prints the exact target (`namespace`, `dedup_key`, current `updated_at`, and proposed state
    transition: `pending -> done` vs `delete pending`).
  - Requires interactive `[y/N]` TTY confirmation unless `--yes` is passed, reusing the exact
    non-TTY/EOF-safe reader pattern from `confirm_reset_ledger_with_reader` /
    `resolve_reset_ledger_confirmation_with_reader` (`crates/nexa-cli/src/tools/hssk.rs:758-760, 813-857`).
  - Acquires `RunLock::acquire_for_tool(&settings, HSSK_PROVIDER_ID)`, verifies the entry is still
    `LedgerState::Pending` (`PendingMutationOutcome::Applied`), and returns non-zero if `--key` is
    not found or is already `done` (never silently succeeding on a typo).

---

## 5. Safety Invariants & Interaction with `--retry-pending`

1. **`RunLock` discipline across CLI & GUI (`crates/nexa-platform/src/lock.rs:46-89`)**:
   - `BatchRunner::run_with_sinks` (`runner.rs:422`), `HsskBatchService::reset_module_ledger`
     (`services/batch.rs:512`), `HsskAutofillService::autofill_workbook_online` (`autofill.rs:194`),
     `ToolManagementService::set_enabled` on disable (`crates/nexa-app/src/tool_management.rs:207-211`),
     and `ToolManagementService::reset_tool` (`tool_management.rs:355`) all acquire
     `locks/hssk.lock` via `RunLock::acquire_for_tool`.
   - Both the online portal cross-check (§3) and ledger mutations (`resolve_pending_done`,
     `clear_pending_entry`) **must** acquire `RunLock::acquire_for_tool(settings, HSSK_PROVIDER_ID)`.
   - **Never hold `RunLock` idle while a GUI modal is open waiting for human input** — doing so would
     block unrelated `nexa hssk` CLI commands or confuse the user if they switch away. Instead,
     acquire `RunLock` for the duration of the online check task, release when it finishes, and
     re-acquire `RunLock` for each commit mutation, relying on the SQL `WHERE state = 'pending'`
     guard (`PendingMutationOutcome::NotPending`) to reject any TOCTOU race if a batch ran in
     between.
2. **Throttling & non-mutation guarantee**:
   - Online cross-checks run strictly sequentially through `HsskApiClient` / `ThrottledApiClient`
     (`&mut self`), honoring `request_delay`, `jitter`, `429` `Retry-After`, circuit breaker, and
     `CancellationToken`.
   - Portal verdicts are advisory only — `ledger_entries` is never modified during `--verify-online`
     or GUI *Check portal*.
3. **Interaction with `--retry-pending` & GUI *Retry pending***:
   - Today `--retry-pending` (`hssk.rs:122-125`, `runner.rs:515-523`) and GUI `ws-retry-pending`
     (`batch_workspace.rs:2203-2217`, `confirm_production.rs:228-238`) blindly re-attempt **every**
     `pending` row encountered in the workbook.
   - **Recommended contract**:
     - Once an operator resolves a row via *Mark Done*, it becomes `LedgerState::Done` and is
       permanently skipped as `RowStatus::SkippedAlready` (`runner.rs:503-514`) regardless of
       `--retry-pending`.
     - Once an operator resolves a row via *Clear Pending (Allow Retry)*, it is deleted from
       `ledger_entries`, so the next **normal** live run (with `retry_pending = false`) processes it
       fresh with write-ahead `mark_pending` — removing the need to turn on the global
       `retry_pending` switch for the whole file.
     - Keep `--retry-pending` and `ws-retry-pending` as an explicit **break-glass override** (or
       add pending-count visibility in CLI preflight + `confirm_production.rs:228-238` warning),
       unless the maintainer elects to deprecate/require confirmation when unreviewed `pending` rows
       exist (see §7 Q2).
4. **Preservation by `nexa tools reset`**:
   - `ToolManagementService::reset_tool` (`crates/nexa-app/src/tool_management.rs:345-406`) and
     `nexa tools reset` (`crates/nexa-cli/src/tools/manager.rs:48-66`) clear only `catalog_cache`,
     `tool_kv` / `UiSettings.tool_settings` / `tool_preferences`, and optional provider session —
     explicitly preserving `ledger_entries`, `runs`, `export_presets`, and `mapping*.yaml`
     (`multi_tool_tests.rs:1116-1228`). That invariant remains untouched: only explicit pending
     resolution or `--reset-ledger` touches `ledger_entries`.
5. **Zero-PII & secret hygiene**:
   - No patient names, clinical data, or raw server error bodies are persisted in `ledger_entries`
     (`SECURITY.md:39-47, 59, 70-72`). Tokens remain exclusively in `ProviderSecretVault`.

---

## 6. Test Plan Sketch

1. **`crates/nexa-platform/tests/storage_tests.rs`** (extending `SqliteStore::open_in_memory()` /
   tempdir WAL patterns at `:15-45`):
   - `migrate_v1_to_v2_preserves_existing_ledger_rows` (if Option B v2 is chosen): create v1 DB,
     insert `pending` and `done` rows, reopen, verify `schema_version() == 2` and all rows intact.
   - `list_pending_and_count_pending_filter_by_namespace_and_state`: verify `done` rows and other
     namespaces are excluded and results are deterministically ordered.
   - `resolve_pending_done_transitions_only_pending_and_preserves_done`: transitions `pending` ->
     `done` with `entity_id`/`record_id` (`Applied`), returns `NotPending` when called on an
     already-`done` or missing key without overwriting existing IDs.
   - `clear_pending_entry_deletes_only_pending_and_protects_done`: removes `pending` (`Applied`),
     returns `NotPending` on `done` or missing keys without deleting `done` entries.
2. **`crates/nexa-tool-hssk/tests/services_tests.rs`** (extending `wiremock::MockServer` +
   `SqliteStore::open_in_memory()` patterns at `:2243-2265`):
   - Online cross-check returns `FoundUnique` when `resolve_patient` + paginated `get-all` (including
     page 2) finds 1 record matching `examinationDate` in UTC+7.
   - Online cross-check returns `NotFoundOnDate` when patient exists with 0 matching-date records,
     and `PatientNotFound` when search returns empty.
   - Online cross-check returns `AmbiguousOrIncomplete` on `RecordsFetch::Incomplete` (truncated
     `totalElements` / `max_pages`) or multiple records on the same date, and never mutates
     `ledger_entries` in any branch.
   - Cancellation (`CancellationToken::cancel()`) aborts mid-check cleanly; `RunLock` contention
     returns `NexaError::AlreadyRunning` for both online cross-check and resolution mutations.
3. **`crates/nexa-tool-hssk/tests/batch_e2e_tests.rs` & `crates/nexa-cli/src/tools/hssk.rs`**:
   - E2E flow: `UncertainOutcome` (HTTP 503 / HTML 200) leaves `pending` -> `clear_pending_entry`
     allows subsequent live run **without** `retry_pending` to create & mark `done`; conversely,
     `resolve_pending_done` causes subsequent run to emit `RowStatus::SkippedAlready` with stored
     `record_id`.
   - CLI unit tests (mirroring `hssk.rs:1049-1131`): `pending resolve` aborts on `!is_tty` or EOF
     without `--yes`, accepts `y`/`--yes`, and fails non-zero when key is missing or already `done`.
4. **`crates/nexa-gui/src/tools/hssk/`**:
   - `controllers/batch_job.rs` (extending `make_test_controller` at `:1166-1174`): `pending_count`
     hydrates from `SqliteStore`, survives Excel re-validation (`clear_check_and_run_state`), and
     updates after `resolve_pending_done` / `clear_pending_entry`.
   - `confirm_production.rs` / review confirm policy test: Cancel-focused initial focus, stray
     Enter/Esc -> `Cancel`.
   - `i18n/mod.rs` (`:624-687`): existing parity & hygiene sweep automatically validates all new VI/EN
     `TextKey`s.

---

## 7. Open Questions for Maintainer

1. **Schema `v2` (`last_run_id`, `last_error_code`) vs `v1`-only (`§2.1`)**:
   - Adding `last_run_id` and a bounded non-PII `last_error_code` via `PRAGMA user_version = 2`
     helps operators distinguish a network timeout (`uncertain_transport`) from a deterministic
     HTTP 400 (`http_4xx`), at the cost of preventing older `v1` Nexa binaries from opening the DB.
   - **Recommendation**: Approve `v2` with strictly static `last_error_code` tokens (zero free-text
     messages) — or choose `v1`-only if zero schema bump is preferred.
2. **Keep `--retry-pending` / GUI *Retry pending* as-is vs require pending review (`§5.3`)**:
   - Should `--retry-pending` (CLI) and `ws-retry-pending` (GUI) remain an independent all-in-one
     break-glass toggle (perhaps showing the exact count of pending rows in the confirmation modal),
     or should `nexa hssk run --retry-pending` require interactive confirmation / warn loudly when
     pending rows haven't been checked?
   - **Recommendation**: Keep `--retry-pending` as a break-glass toggle for backwards CLI workflow
     compatibility, display the exact pending count in both `confirm_production.rs` and CLI preflight,
     and steer operators to *"Review pending…"* / `nexa hssk pending` as the primary path.
3. **Cross-check handling when `dedup_key` has a blank exam date or patient search hits `MultiMatch` (`§3.1`)**:
   - If an input row had an empty `examinationDate`, `dedup_key` is `<id>|`. Should `--verify-online`
     / *Check portal* always classify date-less keys as `AmbiguousOrIncomplete` (showing total
     portal checkup count), or allow `FoundUnique` when the patient has `0` records (`NotFound`) vs
     `1` record?
   - **Recommendation**: Allow `NotFound` when `records.is_empty()`, and treat `>= 1` records without
     a target date as `AmbiguousOrIncomplete` so the operator inspects the date on the portal.
4. **Bulk actions vs strictly per-row resolution (`§4.1.C` & `§4.2`)**:
   - For clinics hitting a mid-batch network outage affecting 40 rows, resolving rows one-by-one in
     the GUI or via 40 CLI `pending resolve --key ...` calls is tedious. Should the build plan
     include batch selection (e.g., *"Mark all portal-confirmed rows as Done"* / *"Clear all
     not-found rows"*, still gated by a single Cancel-focused confirmation modal listing exact
     counts), or strictly per-row actions in v1?
   - **Recommendation**: Support multi-select / *"Apply to portal-confirmed (N)"* in the GUI modal
     (only for `FoundUnique` rows on `--mark-done`, and only for `NotFoundOnDate` rows on
     `--allow-retry`) behind a Cancel-focused summary confirmation; keep CLI `resolve` per-key (or
     optional `--all-matched` only in a follow-up).
5. **Blank `--record-id` on `--mark-done` (`§2.2` & `§4.2`)**:
   - `StateStore::lookup_record_id` (`sqlite.rs:300-302`) only returns non-empty `record_id`s for
     offline `autofill`, whereas `StateStore::get_state` (`sqlite.rs:225-235`) treats `state = 'done'`
     with `record_id = NULL` as `LedgerState::Done` (`SkippedAlready`). Should `--mark-done` allow
     omitting `--record-id` (sufficient to prevent duplicate creates, with a note that offline
     `autofill` will need `--online`), or require it?
   - **Recommendation**: Allow `record_id = None` (auto-populated whenever `FoundUnique` found it,
     optional on manual confirmation) while noting the `autofill` implication in UI/CLI output.
