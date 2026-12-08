# Plan 030: Implement `PENDING_VERIFY` Operator Review Workflow in GUI and CLI

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat dfa8b47..HEAD -- crates/nexa-tabular/src/excel/reader.rs crates/nexa-platform/src/storage/mod.rs crates/nexa-platform/src/storage/sqlite.rs crates/nexa-platform/tests/storage_tests.rs crates/nexa-batch/src/runner.rs crates/nexa-batch/tests/jobs_tests.rs crates/nexa-tool-hssk/src/lib.rs crates/nexa-tool-hssk/src/services/mod.rs crates/nexa-tool-hssk/src/services/autofill.rs crates/nexa-tool-hssk/src/services/batch.rs crates/nexa-tool-hssk/src/services/pending_review.rs crates/nexa-tool-hssk/tests/services_tests.rs crates/nexa-tool-hssk/tests/batch_e2e_tests.rs crates/nexa-cli/src/tools/hssk.rs crates/nexa-gui/src/tools/hssk/mod.rs crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs crates/nexa-gui/src/tools/hssk/pending_review_dialog.rs crates/nexa-gui/src/tools/hssk/batch_workspace.rs crates/nexa-gui/src/tools/hssk/confirm_production.rs crates/nexa-gui/src/tools/hssk/results_panel.rs crates/nexa-gui/src/i18n/keys.rs crates/nexa-gui/src/i18n/vi.rs crates/nexa-gui/src/i18n/en.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1
- **Effort**: L
- **Risk**: MED
- **Depends on**: [plans/022-patient-matching-tx-safety-and-profile-guard.md](022-patient-matching-tx-safety-and-profile-guard.md), [plans/025-batch-locks-report-durability-and-autofill-safety.md](025-batch-locks-report-durability-and-autofill-safety.md), [plans/028-gui-responsiveness-and-local-io-performance.md](028-gui-responsiveness-and-local-io-performance.md), [plans/029-pending-verify-review-design.md](029-pending-verify-review-design.md)
- **Category**: direction
- **Planned at**: commit `dfa8b47`, 2026-12-07

## Why this matters

When a live `Create` row fails mid-send, hits an `UncertainOutcome` (post-connect timeout, HTTP `5xx`, or HTML-200 response), or loses power between `mark_pending` and `mark_done`, SQLite keeps `ledger_entries.state = 'pending'`. Today operators only have all-or-nothing switches (`--retry-pending` / `--reset-ledger`) and no way to inspect or selectively resolve individual pending entries, while the GUI drops its in-memory `has_pending_verify` flag on restart or file re-validation.

This plan builds the full operator review workflow specified in [plans/designs/029-pending-verify-review.md](designs/029-pending-verify-review.md) with all five maintainer decisions locked in: SQLite `v2` non-PII diagnostic metadata, break-glass `--retry-pending` retention with pending counts surfaced, strict blank-date cross-check handling, bulk GUI confirmation behind Cancel-focused modals with per-key CLI resolution, and optional `--record-id` on `--mark-done`.

## Locked Maintainer Decisions (from `029` §7)

1. **SQLite `v2` schema (`SCHEMA_VERSION_V2 = 2`)**: Add `last_run_id TEXT` and `last_error_code TEXT` to `ledger_entries`. `last_error_code` stores **strictly static non-PII machine tokens** (`"in_flight"`, `"uncertain_transport"`, `"uncertain_5xx"`, `"uncertain_non_json"`, `"http_4xx"`, `"api_error"`, `"auth_expired"`, `"rate_limited"`, `"cancelled"`) — never free-text messages, patient names, or server response bodies.
2. **Keep `--retry-pending` (CLI) and `ws-retry-pending` (GUI)** as break-glass overrides, display the exact pending count in CLI preflight (`cmd_run`) and `confirm_production.rs`, and steer operators toward **Review pending…** / `nexa hssk pending` as the primary path.
3. **Blank-date `dedup_key` cross-check**: Return `NotFoundOnDate` **only** when `records.is_empty()`, and classify `>= 1` records without a target exam date as `AmbiguousOrIncomplete` (never auto-claiming a unique date match).
4. **Bulk GUI actions, per-key CLI**: Support *"Apply to portal-confirmed (N)"* in the GUI modal (strictly `FoundUnique` → Mark Done, `NotFoundOnDate` → Clear Pending) gated by a Cancel-focused confirmation summary; keep `nexa hssk pending resolve` strictly per-key (`--key <KEY>`).
5. **Optional `--record-id` on `--mark-done`**: Allow `record_id: None` (auto-filled when `FoundUnique` finds one, optional on manual confirmation), with a clear UI/CLI note that offline `autofill` requires `--online` when blank.

## Current state

- `crates/nexa-tabular/src/excel/reader.rs:139-150`:
  ```rust
  fn escape_key_part(part: Option<&str>) -> String {
      part.unwrap_or("").replace('\\', "\\\\").replace('|', "\\|")
  }

  pub fn make_dedup_key(identifier: Option<&str>, secondary: Option<&str>) -> String {
      format!(
          "{}|{}",
          escape_key_part(identifier),
          escape_key_part(secondary)
      )
  }
  ```
- `crates/nexa-platform/src/storage/mod.rs:122-155` defines `StateStore` (`get_state`, `has_pending`, `mark_pending`, `mark_done`, `lookup_record_id`, `lookup_unique_record_id_by_prefix`, `reset_namespace`), with `SqliteStore` in `crates/nexa-platform/src/storage/sqlite.rs:14-36, 151-166` as the sole implementor (`SCHEMA_VERSION_V1 = 1`).
- `crates/nexa-batch/src/runner.rs:653-749` calls `store.mark_pending(&namespace, &key, now_unix_secs())?` before `op.execute_send(...)`, handles `BatchCancelled`, `AuthExpired`, `RateLimited`, `UncertainOutcome`, and generic `Err(err)` without recording why `pending` remained, and calls `store.mark_done(...)` on `Ok(send_outcome)`.
- `crates/nexa-tool-hssk/src/services/autofill.rs:50-51, 589-793` already implements 1-based/0-based fail-closed pagination (`fetch_all_patient_records`) and UTC+7 date parsing (`normalize_exam_date_str`, `normalize_exam_date_value`, `extract_non_null_record_id`) as private module items.
- `crates/nexa-tool-hssk/src/services/batch.rs:511-524` exposes only `reset_module_ledger` and `has_pending_ledger`.
- `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs:147, 165-178, 616-618, 924-925` tracks `has_pending_verify: bool` strictly in memory on `ContextSafetyState`, cleared on `clear_check_and_run_state` and never hydrated from SQLite at startup.
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:2121-2217, 2512-2535` renders `ws-retry-pending` only when `mode == BatchMode::Create && (b.has_pending_verify() || retry_pending)`.
- `crates/nexa-gui/src/tools/hssk/login_dialog.rs:16-111` establishes the retained-entity modal pattern (`Entity<View>` constructed outside `window.open_dialog(...)`, dynamic `.keyboard(!busy).overlay_closable(!busy).close_button(!busy)`).
- `crates/nexa-gui/src/tools/hssk/confirm_production.rs:31-61, 565-591` establishes `ConfirmProductionPolicy` (Cancel-focused initial focus, stray Enter/Esc → Cancel, `Rc<Cell<bool>>`).

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Full lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Storage & batch tests | `cargo test -p nexa-platform --test storage_tests --locked && cargo test -p nexa-batch --test jobs_tests --locked` | all pass |
| HSSK online tests | `NO_PROXY=127.0.0.1,localhost cargo test -p nexa-tool-hssk --locked` | all pass (`NO_PROXY` required if shell sets `HTTP_PROXY`) |
| CLI & GUI tests | `cargo test -p nexa-cli --locked && cargo test -p nexa-gui --locked` | all pass |
| Full workspace tests | `NO_PROXY=127.0.0.1,localhost cargo test --workspace --locked` | all pass |
| Shell isolation guard | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope** (the only files you should create or modify):
- `crates/nexa-tabular/src/excel/reader.rs`
- `crates/nexa-platform/src/storage/mod.rs`
- `crates/nexa-platform/src/storage/sqlite.rs`
- `crates/nexa-platform/tests/storage_tests.rs`
- `crates/nexa-batch/src/runner.rs`
- `crates/nexa-batch/tests/jobs_tests.rs`
- `crates/nexa-tool-hssk/src/lib.rs`
- `crates/nexa-tool-hssk/src/services/mod.rs`
- `crates/nexa-tool-hssk/src/services/autofill.rs`
- `crates/nexa-tool-hssk/src/services/batch.rs`
- `crates/nexa-tool-hssk/src/services/pending_review.rs` (create)
- `crates/nexa-tool-hssk/tests/services_tests.rs`
- `crates/nexa-tool-hssk/tests/batch_e2e_tests.rs`
- `crates/nexa-cli/src/tools/hssk.rs`
- `crates/nexa-gui/src/i18n/keys.rs`
- `crates/nexa-gui/src/i18n/vi.rs`
- `crates/nexa-gui/src/i18n/en.rs`
- `crates/nexa-gui/src/tools/hssk/mod.rs`
- `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs`
- `crates/nexa-gui/src/tools/hssk/pending_review_dialog.rs` (create)
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
- `crates/nexa-gui/src/tools/hssk/confirm_production.rs`
- `crates/nexa-gui/src/tools/hssk/results_panel.rs`

**Out of scope** (do NOT touch):
- `crates/nexa-gui/src/shell/` — must remain completely free of `nexa_tool_hssk` or `hososuckhoe` references.
- `HealthCheckupDeleteOp` (`uses_ledger() == false`) and `BatchMode::Update` (`supports_update: false`).
- `ToolManagementService::reset_tool` / `nexa tools reset` (must keep preserving `ledger_entries`).
- `tests/golden/vi_messages_golden.json` and `crates/nexa-platform/src/events.rs` golden message strings.

## Git workflow

- Branch: `advisor/030-pending-verify-operator-review`
- Commit per logical layer (schema, runner, service, CLI, GUI); message style: `feat(platform,batch,hssk,cli,gui): add PENDING_VERIFY operator review workflow`
- Do NOT push or open a PR unless instructed.

## Steps

### Step 1: Add `parse_dedup_key` helper (`crates/nexa-tabular/src/excel/reader.rs`)

Next to `make_dedup_key` (`reader.rs:144-150`), add `pub fn parse_dedup_key(key: &str) -> Option<(String, String)>`:
- Scan `key.chars()` tracking backslash escape sequences (`\\` → `\`, `\|` → `|`, unknown `\x` → literal `x`), splitting on the unescaped `|` separator into `(identifier, secondary)`. Return `None` only if no unescaped `|` separator exists.
- Add unit tests in `reader.rs` verifying round-trip for plain IDs, IDs containing `|` or `\`, empty secondary date (`"001090000001|"` → `Some(("001090000001", ""))`), and malformed keys without unescaped `|`.

**Verify**: `cargo test -p nexa-tabular --locked` → all pass, including new `parse_dedup_key` tests.

### Step 2: SQLite `v2` schema + `StateStore` pending lifecycle (`nexa-platform`)

In `crates/nexa-platform/src/storage/mod.rs`:
- Add static error token constants / helper:
  ```rust
  pub const PENDING_ERR_IN_FLIGHT: &str = "in_flight";
  pub const PENDING_ERR_UNCERTAIN_TRANSPORT: &str = "uncertain_transport";
  pub const PENDING_ERR_UNCERTAIN_5XX: &str = "uncertain_5xx";
  pub const PENDING_ERR_UNCERTAIN_NON_JSON: &str = "uncertain_non_json";
  pub const PENDING_ERR_HTTP_4XX: &str = "http_4xx";
  pub const PENDING_ERR_API_ERROR: &str = "api_error";
  pub const PENDING_ERR_AUTH_EXPIRED: &str = "auth_expired";
  pub const PENDING_ERR_RATE_LIMITED: &str = "rate_limited";
  pub const PENDING_ERR_CANCELLED: &str = "cancelled";
  ```
- Add non-PII `PendingLedgerEntry` (`namespace`, `dedup_key`, `entity_id`, `record_id`, `updated_at: f64`, `last_run_id: Option<String>`, `last_error_code: Option<String>`) and `PendingMutationOutcome { Applied, NotPending }`.
- Extend `StateStore` (`storage/mod.rs:122-155`) with:
  - `fn mark_pending_with_meta(&self, namespace: &str, dedup_key: &str, last_run_id: Option<&str>, last_error_code: Option<&str>, now_secs: f64) -> Result<(), StorageError>` (keep existing `mark_pending` calling `mark_pending_with_meta(..., None, Some(PENDING_ERR_IN_FLIGHT), now_secs)` so existing callers/tests compile cleanly).
  - `fn record_pending_outcome(&self, namespace: &str, dedup_key: &str, last_run_id: Option<&str>, last_error_code: &str, now_secs: f64) -> Result<(), StorageError>` (updates `last_run_id`, `last_error_code`, `updated_at` **only** `WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'pending'`).
  - `fn list_pending(&self, namespace: &str) -> Result<Vec<PendingLedgerEntry>, StorageError>` ordered by `updated_at ASC, dedup_key ASC`.
  - `fn count_pending(&self, namespace: &str) -> Result<usize, StorageError>`.
  - `fn resolve_pending_done(&self, namespace: &str, dedup_key: &str, entity_id: Option<&str>, record_id: Option<&str>, now_secs: f64) -> Result<PendingMutationOutcome, StorageError>` (strictly `WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'pending'`, sets `state = 'done'`, clears `last_error_code = NULL`, returns `Applied` if `changed == 1`, else `NotPending`).
  - `fn clear_pending_entry(&self, namespace: &str, dedup_key: &str) -> Result<PendingMutationOutcome, StorageError>` (strictly `DELETE FROM ledger_entries WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'pending'`, never deletes `'done'`).

In `crates/nexa-platform/src/storage/sqlite.rs`:
- Bump to `const SCHEMA_VERSION_V2: i64 = 2;` (`migrate()` handles `0` → latest DDL + `user_version = 2`, `1` → `ALTER TABLE ledger_entries ADD COLUMN last_run_id TEXT; ALTER TABLE ledger_entries ADD COLUMN last_error_code TEXT; PRAGMA user_version = 2;`, `2` → `Ok(())`, else `InvalidState`).
- Update `mark_done` SQL (`:270-290`) to clear `last_error_code = NULL` (keeping `last_run_id` or updating as appropriate; wait: ensure `ON CONFLICT ... DO UPDATE SET ..., last_error_code = NULL`).
- Implement all new `StateStore` methods in `SqliteStore`.
- Add tests in `crates/nexa-platform/tests/storage_tests.rs`: `v1 -> v2` migration preserving `pending` & `done` rows, `list_pending`/`count_pending` namespace filtering, `record_pending_outcome` ignores `done` rows, `resolve_pending_done` guards `done` rows, `clear_pending_entry` deletes only `pending`.

**Verify**: `cargo test -p nexa-platform --test storage_tests --locked` → all pass.

### Step 3: Record static `last_error_code` & `last_run_id` in `BatchRunner` (`crates/nexa-batch/src/runner.rs`)

- Pass `&run_id` and `PENDING_ERR_IN_FLIGHT` via `store.mark_pending_with_meta(&namespace, &key, Some(&run_id), Some(PENDING_ERR_IN_FLIGHT), now_unix_secs())?` at `runner.rs:653-664`.
- On post-`mark_pending` `Err` arms (`:668-727`), if `let Some(ref key) = ledger_key`, perform a best-effort (`let _ = store.record_pending_outcome(...)`) mapping **only** static non-PII tokens (never store raw error messages or portal text):
  - `NexaError::BatchCancelled` → `PENDING_ERR_CANCELLED`
  - `NexaError::AuthExpired(_)` → `PENDING_ERR_AUTH_EXPIRED`
  - `NexaError::RateLimited(_)` → `PENDING_ERR_RATE_LIMITED`
  - `NexaError::UncertainOutcome { message, .. }` → classify statically from existing prefix/status without saving PII (`"HTTP 5"` → `PENDING_ERR_UNCERTAIN_5XX`, `"JSON"` / `"HTML"` / `"content-type"` → `PENDING_ERR_UNCERTAIN_NON_JSON`, else `PENDING_ERR_UNCERTAIN_TRANSPORT`)
  - `NexaError::ApiError { status: Some(400..=499), .. }` → `PENDING_ERR_HTTP_4XX`
  - Other `Err` → `PENDING_ERR_API_ERROR`
- Add test assertions in `crates/nexa-batch/tests/jobs_tests.rs` verifying `UncertainOutcome` and `BatchCancelled` persist `last_run_id` and static `last_error_code` without storing raw messages or PII.

**Verify**: `cargo test -p nexa-batch --test jobs_tests --locked` → all pass.

### Step 4: Implement `HsskPendingReviewService` & `HsskBatchService` facade (`crates/nexa-tool-hssk`)

1. In `crates/nexa-tool-hssk/src/services/autofill.rs`, widen `ONLINE_RECORDS_PAGE_SIZE`, `ONLINE_RECORDS_MAX_PAGES`, `RecordsFetch`, `fetch_all_patient_records`, `extract_non_null_record_id`, `normalize_exam_date_value`, and `normalize_exam_date_str` to `pub(crate)`.
2. Create `crates/nexa-tool-hssk/src/services/pending_review.rs` (exported via `services/mod.rs` and `lib.rs`):
   - Types:
     ```rust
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
             reason: String,
         },
         Error {
             message: String,
         },
     }

     #[derive(Debug, Clone)]
     pub struct PendingReviewItem {
         pub entry: PendingLedgerEntry,
         pub identifier: String,
         pub exam_date_raw: String,
         pub portal_status: PortalCheckStatus,
     }

     #[derive(Debug, Clone)]
     pub struct PendingCheckReport {
         pub items: Vec<PendingReviewItem>,
         pub aborted_reason: Option<String>,
     }
     ```
   - `verify_pending_online` preconditions: acquires `RunLock::acquire_for_tool(settings, HSSK_PROVIDER_ID)?`, loads valid token (`load_valid_token()`), validates delay, builds sequential `HsskApiClient` honoring `CancellationToken`. **Never mutates `ledger_entries`, `CREATE_PATH`, or `DELETE_4210_PATH`.**
   - Per-entry loop: parses `dedup_key` via `parse_dedup_key`; normalizes `exam_date_raw` via `normalize_exam_date_str`; calls `resolve_patient(transport, ident, &SearchSpec::default(), None, None)` enforcing exact match:
     - `Err(NexaError::PatientNotFound(_))` → `PortalCheckStatus::NotFoundOnDate { patient_id: None, exam_date_ymd, total_records_checked: 0 }`.
     - `Err(NexaError::UnverifiedPatientMatch(_)) | Err(NexaError::MultiMatch(_))` → `PortalCheckStatus::AmbiguousOrIncomplete`.
     - `Err(BatchCancelled | AuthExpired | RateLimited)` → record `aborted_reason`, break loop cleanly keeping remaining items `Unchecked`.
     - Otherwise calls `fetch_all_patient_records`:
       - `RecordsFetch::Incomplete` → `AmbiguousOrIncomplete`.
       - `RecordsFetch::Complete(records)`:
         - If `target_ymd` is `Some(ymd)`: `1` match → `FoundUnique`, `0` → `NotFoundOnDate`, `>= 2` → `AmbiguousOrIncomplete`.
         - If `target_ymd` is `None` (Locked Decision #3): `records.is_empty()` → `NotFoundOnDate { ..., total_records_checked: 0 }`; else (`>= 1` records) → `AmbiguousOrIncomplete` with total count.
3. In `crates/nexa-tool-hssk/src/services/batch.rs` (`:511-524`), add:
   - `list_pending_ledger(&self, module_id: &str) -> Result<Vec<PendingLedgerEntry>, NexaError>`
   - `pending_ledger_count(&self, module_id: &str) -> Result<usize, NexaError>`
   - `resolve_pending_done(&self, module_id: &str, dedup_key: &str, entity_id: Option<&str>, record_id: Option<&str>) -> Result<PendingMutationOutcome, NexaError>` (acquires `RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?`)
   - `clear_pending_entry(&self, module_id: &str, dedup_key: &str) -> Result<PendingMutationOutcome, NexaError>` (acquires `RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?`)
4. Add unit/integration tests in `services_tests.rs` & `batch_e2e_tests.rs` (including `FoundUnique`, `NotFoundOnDate`, `PatientNotFound`, blank-date `0` vs `>= 1` records, `Incomplete` / multi-record ambiguity, `RunLock` contention, `CancellationToken`, and E2E `PendingVerify` → `clear_pending_entry` → live retry *without* `--retry-pending` vs `resolve_pending_done` → `SkippedAlready`).

**Verify**: `NO_PROXY=127.0.0.1,localhost cargo test -p nexa-tool-hssk --locked` → all pass.

### Step 5: Add `nexa hssk pending` CLI commands & `--retry-pending` preflight count (`crates/nexa-cli/src/tools/hssk.rs`)

- Add `HsskCommand::Pending { #[command(subcommand)] action: PendingCommand }`:
  - `List { --verify-online, -i/--input <XLSX>, -m/--mapping <PATH>, --delay <SECS>, --module <ID> }`:
    - Lists `dedup_key`, `updated_at`, `last_error_code`, `last_run_id`, optional matching Excel `row_index` (read-only via `reader::read_rows` when `--input` is given), and when `--verify-online` is set, prints advisory portal verdicts + exact `nexa hssk pending resolve --key ...` hints. Exits 0 cleanly when empty.
  - `Resolve { --key <KEY>, --mark-done, --record-id <ID>, --entity-id <ID>, --allow-retry, --yes, --module <ID> }`:
    - Clap `ArgGroup` requiring exactly one of `--mark-done` or `--allow-retry`; `--record-id` and `--entity-id` require `--mark-done`; `--record-id` optional (Locked Decision #5, printing a note when omitted that offline `autofill` needs `--online`).
    - Reuses non-TTY/EOF-safe `[y/N]` prompt pattern (`:813-857`), acquires `RunLock` via `HsskBatchService`, fails non-zero on `PendingMutationOutcome::NotPending` (never silently succeeding on a typo or already-`done` row).
- In `cmd_batch` (`hssk.rs:866-901`), when `batch_mode == BatchMode::Create && retry_pending`, check `hssk.batch_service().pending_ledger_count(&args.module)?` and print the exact pending row count before live confirmation.
- Add CLI unit tests covering argument validation, TTY/non-TTY confirmation, and `NotPending` non-zero error handling.

**Verify**: `cargo test -p nexa-cli --locked` → all pass.

### Step 6: Build GUI DB hydration, Band 4 button, and `PendingVerifyReviewView` modal (`nexa-gui`)

1. **i18n (`keys.rs`, `vi.rs`, `en.rs`)**: Add bilingual `TextKey`s registered in `ALL_TEXT_KEYS` (e.g., `BtnReviewPending`, `PendingReviewTitle`, `PendingReviewAdvisory`, `BtnCheckPortalReadOnly`, `BtnApplyConfirmed`, `PendingConfirmDoneTitle`, `PendingConfirmClearTitle`, `PendingBtnMarkDone`, `PendingBtnAllowRetry`, `PendingStatusUnchecked`, `PendingStatusFound`, `PendingStatusNotFound`, `PendingStatusAmbiguous`, `PendingRecordIdOptionalNote`, `PendingEmpty`, plus `ConfirmPendingRetryCount`), using typographic `…`, no `'...'`, no `'ledger.jsonl'`/`'hssk.db'`, and no `'⚠'` or ALL CAPS on buttons.
2. **DB-backed `pending_count` (`controllers/batch_job.rs`)**:
   - Store `pending_count: usize` on `BatchJobController` (not erased by `ContextSafetyState::clear_check_and_run_state` / file re-validation).
   - Refresh `pending_count` off-UI-thread via `spawn_tokio_once` calling `StateStore::count_pending("hssk:<module_id>")` on init, module switch, `BatchJobEvent::Finished`, and after pending-review mutations or ledger reset; keep `has_pending_verify() -> self.pending_count > 0 || self.safety.has_pending_verify`.
3. **Modal dialog (`crates/nexa-gui/src/tools/hssk/pending_review_dialog.rs`)**:
   - Construct retained `Entity<PendingVerifyReviewView>` **outside** `window.open_dialog(...)` (`login_dialog.rs:63-108` pattern).
   - Use only `cx.theme()` tokens (`SemanticTone` badges), dynamic `.keyboard(!busy).overlay_closable(!busy).close_button(!busy)`, and `.on_ok(|_, _, _| false)`.
   - Never hold `RunLock` while waiting for human input: acquire `RunLock` only inside the background *Check portal (read-only)* task and inside each mutation task.
   - Support per-row **Mark Done** (pre-filling `record_id`/`entity_id` from `FoundUnique`, optional manual `record_id`) and **Allow Retry**, plus bulk **Apply to portal-confirmed (N)** (Locked Decision #4: strictly `FoundUnique` → Done + `NotFoundOnDate` → Clear) — every mutation gated behind a Cancel-focused `ConfirmProductionPolicy` confirmation step (`Rc<Cell<bool>>` initial focus on Cancel).
4. **Workspace wiring (`batch_workspace.rs`, `confirm_production.rs`, `results_panel.rs`, `tools/hssk/mod.rs`)**:
   - Band 4 (`batch_workspace.rs:2121-2217`): alongside `ws-retry-pending`, render compact outline/secondary `Button::new("ws-review-pending")` labeled with `pending_count` (`"Review pending (N)…"` / `"Xem xét (N)…"`).
   - Post-run / startup contextual banner (`batch_workspace.rs:2512-2535`): add *"Review pending…"* `BannerAction` opening the modal whenever `mode == BatchMode::Create && pending_count > 0`.
   - `confirm_production.rs`: display exact `pending_count` when `retry_pending` is checked (Locked Decision #2).
   - `results_panel.rs:246-251`: update `RowStatus::PendingVerify` hint text to direct users to *Review pending*.
5. Add unit tests in `batch_job.rs` (`pending_count` survives re-validation and reflects DB updates), `pending_review_dialog.rs` (bulk filter selects only `FoundUnique` / `NotFoundOnDate` and Cancel-focused confirm policy), and existing `i18n` parity sweep.

**Verify**: `cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked` → pass, 0 warnings.

### Step 7: Final Verification & Isolation Check

Run formatting, clippy, full test suite, and invariant guards.

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && NO_PROXY=127.0.0.1,localhost cargo test --workspace --locked && ! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/ && git diff dfa8b47..HEAD -- tests/golden/` → all exit 0 cleanly.

## Test plan

- `nexa-tabular`: `parse_dedup_key` round-trips escaped `|` / `\`, empty secondary date, missing separator.
- `nexa-platform` (`storage_tests.rs`): `v1 -> v2` migration preserves rows, `list_pending`/`count_pending`, `record_pending_outcome` ignores `done`, `resolve_pending_done` / `clear_pending_entry` protect `done` rows.
- `nexa-batch` (`jobs_tests.rs`): `last_run_id` + static `last_error_code` recorded on `UncertainOutcome` / `BatchCancelled`, cleared on `mark_done`.
- `nexa-tool-hssk` (`services_tests.rs`, `batch_e2e_tests.rs`): online cross-check (`FoundUnique`, `NotFoundOnDate`, `PatientNotFound`, blank-date `0` vs `>=1`, `Incomplete`, read-only non-mutation, `RunLock`, `CancellationToken`) + E2E resolve-then-retry without `--retry-pending`.
- `nexa-cli` (`tools/hssk.rs`): `pending list` / `pending resolve` arg groups, TTY/non-TTY prompts, `NotPending` non-zero failure.
- `nexa-gui`: `pending_count` DB hydration across re-validation, bulk selection invariant, Cancel-focused confirmation, VI/EN `ALL_TEXT_KEYS` parity.
- Verification: `NO_PROXY=127.0.0.1,localhost cargo test --workspace --locked` → all pass.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `NO_PROXY=127.0.0.1,localhost cargo test --workspace --locked` exits 0
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] `tests/golden/vi_messages_golden.json` is unmodified
- [ ] `last_error_code` stores only static tokens from `PENDING_ERR_*` (zero PII/error strings in `ledger_entries`)
- [ ] Only in-scope files are modified (`git status`)
- [ ] `plans/README.md` status row for `030` updated

## STOP conditions

Stop and report back (do not improvise) if:
- Any `StateStore` implementor outside `crates/nexa-platform/src/storage/sqlite.rs` is discovered when updating the trait.
- Any in-scope file in `crates/nexa-tool-hssk/src/services/batch.rs` or `batch_workspace.rs` has already been changed by another plan (`031` or `033`) and conflicts with the Current state excerpts.
- Any verification fails twice after a targeted fix.

## Maintenance notes

- **Overlap note**: `crates/nexa-tool-hssk/src/services/batch.rs` (`run_batch` `:552-569`) and `crates/nexa-gui/src/tools/hssk/batch_workspace.rs` (`render_contextual_banner` `:2426-2459`) are also touched by Plan `031` (non-overlapping functions), and `batch_workspace.rs` (`switch_to_mode` / `load_workbook_for_mode`) + `results_panel.rs` (`reset` / `render_td`) by Plan `033`. Re-check drift if executing concurrently.
- **Reviewer focus**: Verify SQL `WHERE state = 'pending'` guards on every mutation, zero `RunLock` held across UI idle waits, and strict non-PII static tokens in `last_error_code`.
