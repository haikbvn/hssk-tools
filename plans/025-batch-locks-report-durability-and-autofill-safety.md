# Plan 025: Harden batch lock ordering, report/history durability, online autofill pagination, and backend panic guards

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `025`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 461e4c2..HEAD -- crates/nexa-platform/src/config.rs crates/nexa-platform/src/http.rs crates/nexa-platform/src/api/client.rs crates/nexa-tabular/src/mapping.rs crates/nexa-tabular/src/excel/coerce.rs crates/nexa-tabular/src/excel/failed_rows.rs crates/nexa-batch/src/runner.rs crates/nexa-batch/src/export_runner.rs crates/nexa-batch/src/report.rs crates/nexa-tool-hssk/src/services/batch.rs crates/nexa-tool-hssk/src/services/autofill.rs crates/nexa-tool-hssk/src/health_checkup/ops.rs crates/nexa-cli/src/tools/hssk.rs crates/nexa-gui/src/shell/workspace_shell.rs`
> Execute **after Plan `022`** has landed (`022` touches `runner.rs` and `services/batch.rs`). Compare "Current state" excerpts against live code before editing; on a mismatch, treat it as a STOP condition.
>
> **Revision note**: Steps 1–4 of the initial plan landed in `681459c` (merged on `main` through `54d1064`), and code review flagged one blocking pagination defect. **If you are executing the review revision on top of `54d1064`, skip Steps 1–4 above and execute ONLY `## Revision 1` at the bottom of this file.**

## Status

- **Priority**: P1 (Release-Blocking — P0/P1)
- **Effort**: M–L
- **Risk**: LOW–MED
- **Depends on**: `plans/022-patient-matching-tx-safety-and-profile-guard.md`
- **Category**: bug / safety
- **Planned at**: commit `461e4c2`, 2026-12-06

## Why this matters

Five data-integrity, locking, and panic defects put ledgers, run history, delete-ID resolution, and process stability at risk:

1. **Premature ledger wipe & unlocked/TOCTOU batch gaps**: `HsskBatchService::run_batch_internal` (`services/batch.rs:608-611`) deletes the dedup ledger *before* `BatchRunner` acquires `RunLock` (`runner.rs:395`) or validates the input workbook (`runner.rs:397`), and CLI (`cli/tools/hssk.rs:796-798, 887`) runs `--reset-ledger` even on dry-run with zero confirmation. `reset_module_ledger` (`services/batch.rs:507-512`) and `autofill_workbook_online` (`autofill.rs:174-222`) also skip `RunLock`. Additionally, `BatchRunner` does not recheck `store.get_tool_preference(tool_id)` after acquiring `RunLock` (`tool_management.rs:205-211`), leaving a race if a tool is disabled during CLI confirmation.
2. **Report errors hiding live runs + cross-tool `run_id` collisions + stale History**: `write_all_reports(&ctx, sinks)?` (`runner.rs:748`, `report.rs:112-121`) aborts on the first sink error (such as a pre-1900 `DateTime` cell failing `ExcelDateTime::from_ymd` in `failed_rows.rs:109-117`) *before* `store.record_run(&run_record)` (`runner.rs:772`) records the run in `nexa.db`. Also `run_id` (`runner.rs:421`) omits `tool_id`, colliding across tools run in the same second, and GUI `purge_runs` (`workspace_shell.rs:873-889, 1037-1049`) leaves stale deleted entries in `HistoryController`.
3. **Online autofill 50-record cap & offline datetime dedup miss**: `autofill.rs:286` sends `{ "page": 0, "size": 50 }` (`page: 0` vs `page: 1` elsewhere in HSSK!) and assumes 1 match in that 50-item slice is unique—missing duplicates on later pages and feeding a potentially wrong `medicalRecordId` into Delete. Offline autofill (`autofill.rs:389-419`) skips `DD/MM/YYYY` normalization when `mapping.yaml` omits `out_format` (default `%d/%m/%Y %H:%M:%S`), missing ledger keys written by `HealthCheckupCreateOp`.
4. **Backend panics & Windows temp collisions**: `Retry-After: 1e20` (`api/client.rs:235, 263`) or `NaN`/`inf` env floats (`http.rs:46-69, 119-120`) panic `Duration::from_secs_f64`/`rand::random_range`; invalid `out_format` panics `dt.format(...)` (`coerce.rs:420`); `write_atomic` (`config.rs:268-283`) lacks a sequence counter; `validate_segment` (`config.rs:37-49`) permits `:`.

## Current state

- `crates/nexa-tool-hssk/src/services/batch.rs:507-512, 608-611`: `reset_module_ledger` has no `RunLock`, and `run_batch_internal` runs `self.store.reset_namespace(&ns)?;` before `BatchRunner::run`.
- `crates/nexa-batch/src/runner.rs:393-421, 748-772`: acquires `RunLock` at `:395`, reads Excel at `:397`, builds `run_id = run_id_from_dir(&run_dir)` at `:421`, runs `write_all_reports(&ctx, sinks)?;` at `:748`, and `store.record_run(&run_record)?;` at `:772`.
- `crates/nexa-tool-hssk/src/services/autofill.rs:283-300, 389-419, 1231-1249`: single `{ "page": 0, "size": 50 }` POST; no `RunLock` in `autofill_workbook_online`; no `DD/MM/YYYY` fallback in `run_offline_pass`; `ExcelDateTime::from_ymd` errors on year `< 1900`.
- `crates/nexa-tabular/src/excel/failed_rows.rs:109-117`: `ExcelDateTime::from_ymd(d.year() as u16, ...)?` fails on year `< 1900`.
- `crates/nexa-tabular/src/excel/coerce.rs:420`: `dt.format(&spec.out_format).to_string()` panics on invalid format specifiers.
- `crates/nexa-platform/src/api/client.rs:231-235, 261-264` & `http.rs:42-72, 119-120`: unvalidated floats and unbounded `Retry-After`.
- `crates/nexa-platform/src/config.rs:37-49, 268-274`: `validate_segment` checks `['/', '\\', '\0']`; `write_atomic` uses `.{file_name}.{pid}.{nanos}.tmp` without a sequence counter.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Platform / Tabular / Batch tests | `cargo test -p nexa-platform -p nexa-tabular -p nexa-batch --locked` | all pass |
| HSSK & App tests | `cargo test -p nexa-tool-hssk -p nexa-app --locked` | all pass |
| Full lint & test | `cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` | exit 0, all pass |
| Shell isolation | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-platform/src/config.rs`
- `crates/nexa-platform/src/http.rs`
- `crates/nexa-platform/src/api/client.rs` (`wait_interruptible` / `backoff` clamping)
- `crates/nexa-tabular/src/mapping.rs` (`out_format` validation)
- `crates/nexa-tabular/src/excel/coerce.rs` (`write!` non-panicking format)
- `crates/nexa-tabular/src/excel/failed_rows.rs` (pre-1900 `DateTime` fallback)
- `crates/nexa-batch/src/runner.rs` (post-lock enabled recheck, `RunOptions::reset_ledger` after lock + read_rows, `tool_id`-scoped `run_id`, isolated sink errors before `record_run`)
- `crates/nexa-batch/src/export_runner.rs` (`tool_id`-scoped `run_id` `:342-346`)
- `crates/nexa-batch/src/report.rs` (`write_all_reports` best-effort sink fanout)
- `crates/nexa-tool-hssk/src/services/batch.rs`
- `crates/nexa-tool-hssk/src/services/autofill.rs`
- `crates/nexa-tool-hssk/src/health_checkup/ops.rs` (`pub(crate)` helper for `normalize_exam_date_*` reuse)
- `crates/nexa-cli/src/tools/hssk.rs` (require confirmation on `--reset-ledger` unless `--yes`)
- `crates/nexa-gui/src/shell/workspace_shell.rs` (only refresh `history_controller` after `purge_runs` `:882, :1038`)
- Tests across `nexa-platform`, `nexa-tabular`, `nexa-batch`, `nexa-tool-hssk`, `nexa-app` (update any `RunOptions { ... }` struct literals across workspace tests)
- `plans/README.md` (status row)

**Out of scope**:
- `crates/nexa-platform/src/{secrets.rs, updater.rs, support_bundle.rs, maintenance.rs}` (Plans `023` & `026`)
- `crates/nexa-tool-hssk/src/patient.rs` (Plan `022`)
- `crates/nexa-gui/src/tools/hssk/*` (Plans `024` & `028`)

## Git workflow

- Branch: `advisor/025-batch-locks-report-durability-and-autofill-safety`
- Commit style: Conventional Commits, e.g. `fix(batch,hssk,platform): harden lock ordering, report durability, and autofill paging`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Harden panic & atomic-write edges (`config.rs`, `http.rs`, `api/client.rs`, `mapping.rs`, `coerce.rs`)

1. `crates/nexa-platform/src/config.rs`: add `':'` to rejected chars in `validate_segment` (`:40`); add a static `AtomicU64` sequence counter to `write_atomic`'s temp filename (`:273`).
2. `crates/nexa-platform/src/http.rs`: filter `env_parse::<f64>` in `from_env_with_prefix` to `v.is_finite() && v >= 0.0` (`max_retries`/`circuit_breaker_threshold` preserved); clamp `connect_timeout`/`read_timeout` in `build_http_client` with `.is_finite()` fallback to defaults so `NaN`/`inf` never panics `Duration::from_secs_f64`.
3. `crates/nexa-platform/src/api/client.rs`: in `backoff` (`:261-264`), clamp `retry_after` to `self.throttle.backoff_cap.max(300.0)` (finite non-negative); in `wait_interruptible` (`:231-235`), use `Duration::try_from_secs_f64(delay_secs.min(3600.0))` returning `Ok(())` on unexpected float error instead of panicking.
4. `crates/nexa-tabular/src/excel/coerce.rs:420` & `mapping.rs:275-342`: replace `dt.format(&spec.out_format).to_string()` with `use std::fmt::Write; let mut s = String::new(); write!(&mut s, "{}", dt.format(&spec.out_format)).map_err(|_| ...)?;`, and validate `spec.out_format` on `ColumnType::Datetime` inside `validate_mapping` by formatting a sample `NaiveDateTime`.

**Verify**: `cargo test -p nexa-platform -p nexa-tabular --locked` → all pass.

### Step 2: Pre-1900 `DateTime` text fallback (`failed_rows.rs`, `autofill.rs`)

1. In `crates/nexa-tabular/src/excel/failed_rows.rs:109-117` (`write_raw_cell`) and `crates/nexa-tool-hssk/src/services/autofill.rs:1231-1245` (`write_calamine_cell`): check `(1900..=9999).contains(&d.year())` and attempt `ExcelDateTime::from_ymd(...)` / `.and_hms(...)`; if out of range or `Err`, fall back to `ws.write_string_with_format(row, col, dt.format("%Y-%m-%d %H:%M:%S").to_string(), ...)` instead of returning `Err`.

**Verify**: `cargo test -p nexa-tabular --locked` → all pass.

### Step 3: Batch lock ordering, post-lock enabled check, `tool_id`-scoped `run_id`, and durable history (`runner.rs`, `export_runner.rs`, `report.rs`, `services/batch.rs`, `cli/tools/hssk.rs`, `workspace_shell.rs`)

1. Add `pub reset_ledger: bool` to `RunOptions` (`runner.rs:61-72`, updating all struct literals in `services/batch.rs` and tests — grep `RunOptions {` across `crates/` first!).
2. In `BatchRunner::run_with_sinks` (`runner.rs:393-421`):
   - Acquire `_lock = RunLock::acquire_for_tool(&opts.settings, tool_id)?;`
   - Recheck tool enabled status: `if let Some(pref) = store.get_tool_preference(tool_id)? && !pref.enabled { return Err(NexaError::ToolDisabled { tool_id: tool_id.to_string() }); }`
   - Read & validate Excel rows via `reader::read_rows(...)` BEFORE mutating the ledger.
   - Only after lock + enabled check + preflight succeed, if `opts.reset_ledger && uses_ledger { store.reset_namespace(&namespace)?; }`.
   - Scope `run_id = format!("{tool_id}-{}", run_id_from_dir(&run_dir));` (check `export_runner.rs:342-346` and scope `run_id` with `tool_id` too; check existing tests in `jobs_tests.rs`/`multi_tool_tests.rs` to verify whether any assertion assumes exact `run-*` prefix on `run_id`!).
3. Remove `self.store.reset_namespace(&ns)?;` from `services/batch.rs:608-611`; pass `reset_ledger: req.reset_ledger` in `RunOptions`. Acquire `RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?` inside `reset_module_ledger` (`:507-512`).
4. In `crates/nexa-cli/src/tools/hssk.rs:847-888`: if `reset_ledger && batch_mode == BatchMode::Create && !args.yes`, require interactive confirmation before calling `run_batch` (even when `--commit` is false).
5. In `report.rs:112-121` & `runner.rs:748-772`: run every `ReportSink` in `sinks` collecting errors instead of short-circuiting on the first failure; log each sink error via `callbacks.on_log` + `tracing::warn`; **always** call `store.record_run(&run_record)?` even if one or more sinks failed; then return `Ok(outcome)` (or surface sink warnings/errors cleanly without losing the `runs` row—note if returning `Err` after `record_run`, ensure CLI/GUI still sees `runs` row; returning `Err` vs `Ok` with warning: check `jobs_tests.rs` to see if any test asserts `write_all_reports` error propagation, and ensure `store.record_run(&run_record)` ALWAYS executes BEFORE propagating any sink `Err`!).
6. In `crates/nexa-gui/src/shell/workspace_shell.rs:881-889, 1038-1049`: call `self.history_controller.update(cx, |h, cx| h.refresh(cx))` when `removed > 0` (also check `purge_old_reports_prompt`'s closure captures `WeakEntity<Self>`).

**Verify**: `cargo test -p nexa-batch -p nexa-app --locked` → all pass.

### Step 4: Safe online pagination & offline date normalization in `autofill.rs`

In `crates/nexa-tool-hssk/src/services/autofill.rs`:
1. Acquire `let _lock = RunLock::acquire_for_tool(&self.settings, HSSK_PROVIDER_ID)?;` at the start of `autofill_workbook_online` (`:174-222`).
2. In `run_offline_pass` (`:389-419`): share `normalize_exam_date_cell` / `normalize_exam_date_str` (`"DD/MM/YYYY"`) from `health_checkup/ops.rs` and, when `raw_key` and `coerced_key` miss, also query `<ident>|<DD/MM/YYYY>` against `store.lookup_record_id`.
3. In `autofill_with_mapping_online` (`:283-300`):
   - Replace the single `{ "page": 0, "size": 50 }` call with a bounded pagination helper `fetch_all_patient_records(transport, &resolved.patient_id, page_size = 50, max_pages = 20)`:
     - Start at `page = 0` (matching the existing endpoint call) OR detect 0-based vs 1-based paging safely; check `totalElements` / `totalPages` / `last` metadata when present in the response object; advance `page += 1` while page is full (`records.len() == page_size` or `totalElements > collected.len()`) and deduplicate by `medicalRecordId` so 0-based/1-based overlap never double-counts the same record.
     - Return `RecordsFetch::Complete(all_records)` vs `RecordsFetch::Incomplete` (if `page >= max_pages` while more pages remain or `totalElements` exceeds fetched unique records).
   - Call `match_online_record_id` ONLY on `RecordsFetch::Complete(all_records)` — if `Incomplete`, treat the row as unmatched (`None`) rather than asserting uniqueness over a partial slice!

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` → all pass, 0 warnings.

## Test plan

1. **`crates/nexa-batch/tests/jobs_tests.rs`**:
   - `reset_ledger_leaves_entries_intact_when_locked_or_workbook_missing`: verify `LedgerState::Done` survives failed start.
   - `batch_runner_rejects_disabled_tool_after_lock`: set `tool_preferences.enabled = false`, assert `ToolDisabled`.
   - `failing_report_sink_still_runs_other_sinks_and_records_run`: failing custom sink still writes `events.jsonl` and records `RunRecord` in `nexa.db`.
   - `mid_batch_rate_limited_and_auth_expired_abort_cleanly`: simulate `RateLimited` on `execute_send` and `AuthExpired` on `prepare_row`, assert live row stays `Pending`, remaining rows skipped, `aborted = true`.
2. **`crates/nexa-tool-hssk/tests/services_tests.rs`**:
   - `autofill_online_paginates_past_50_and_detects_page2_duplicate`: page 0 (50 items) + page 1 (2 items) detects duplicate same-date record on page 1 (leaves unmatched) and matches unique record on page 1.
   - `autofill_online_refuses_incomplete_truncated_response`: `totalElements: 2000` past page cap refuses to match.
   - `autofill_offline_matches_datetime_default_against_dmy_ledger`: default `%d/%m/%Y %H:%M:%S` mapping matches `DD/MM/YYYY` ledger entry.
   - `autofill_online_respects_run_lock`: returns `AlreadyRunning` when lock is held.
3. **`crates/nexa-platform/tests/{platform_contracts_tests.rs, http_and_api_tests.rs}` & `crates/nexa-tabular/tests/schema_tests.rs` & `crates/nexa-app/tests/multi_tool_tests.rs`**:
   - `Retry-After: 1e20` clamped (no panic), `NaN`/`inf` env throttle ignored, invalid `out_format` returns `Err`, pre-1900 date in `failed_rows.xlsx` writes text, `validate_segment` rejects `:`, same-second multi-tool runs both exist in `runs`.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` exits 0 with all new tests passing
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row for `025` updated to `DONE`

## STOP conditions

Stop and report back (do not improvise) if:
- `RunOptions` has callers outside the listed files that are not simple test literals, OR `run_id` format change breaks a downstream invariant/path expectation in `history_view.rs`.
- `write_all_reports` signature change conflicts with public tests expecting `Err` vs `Ok` (always record `RunRecord` first either way).
- Any excerpt in "Current state" does not match live code after Plan `022`.
- A step's verification fails twice.

## Maintenance notes

- `BatchRunner::run_with_sinks` is the single authority for lock -> enabled recheck -> preflight -> optional ledger reset; tools must never mutate `ledger_entries` outside the per-tool `RunLock`.
- When adding future `BatchOperation` workflows, rely on `RunOptions::reset_ledger` rather than calling `store.reset_namespace` directly in service wrappers.

---

## Revision 1 (blocking review fix — 1-based pagination in `fetch_all_patient_records`)

> **Executor instructions for Revision 1**: Original Plan 025 Steps 1–4 are already merged (`681459c`..`54d1064`). Execute **only** this Revision 1 section.
>
> **Drift check (run first)**: `git diff --stat 54d1064..HEAD -- crates/nexa-tool-hssk/src/services/autofill.rs crates/nexa-tool-hssk/tests/services_tests.rs`
> If either file changed since `54d1064`, compare the excerpts below against live disk before proceeding; on a mismatch, treat it as a STOP condition.

### Revision 1 Status

- **Priority**: P1 (Release-Blocking — Safety)
- **Effort**: S
- **Risk**: LOW
- **Depends on**: merged Plan 025 (`681459c`) + Plan 028 (`54d1064`)
- **Planned at**: commit `54d1064`, 2026-12-07

### Why Revision 1 is required

`fetch_all_patient_records` (`crates/nexa-tool-hssk/src/services/autofill.rs:589-668`) always starts at `page = 0` and terminates immediately on `page_len == 0 || new_unique == 0` (`:637`) and `meta.total_pages.is_some_and(|tp| page + 1 >= tp)` (`:645`). While that works on 0-based Spring Data servers, every other HSSK `get-all` endpoint (`SEARCH_PATH`, `PROVINCES_NEW_PATH`, `WARDS_NEW_PATH`, `JOBS_PATH`, `ICD10_PATH`) uses **1-based** pagination (`page: 1`), creating three failure modes on `MEDICAL_RECORDS_GET_ALL_PATH`:

1. **Silent 50-record truncation (false-unique Delete ID risk)**: When a 1-based server clamps `page: 0` → `1` and omits `totalElements`, `page = 0` returns records `1..=50` and `page = 1` repeats `1..=50` (`new_unique == 0`), so `:637` returns `RecordsFetch::Complete(collected)` with only 50 records and never requests `page = 2`.
2. **Premature `Incomplete` failure**: When a 1-based clamping server returns `totalElements: 52, totalPages: 2`, `page = 1` hits `new_unique == 0` with `missing_total == true` and aborts `Incomplete` at `:638` before requesting `page = 2` (and `:645` `page + 1 >= tp` would prematurely match at `page = 1`).
3. **Strict 1-based empty `page = 0`**: If the server returns `[]` for `page = 0`, `:637` (`page_len == 0`) exits immediately without probing `page = 1`.

### Current state (verified at `54d1064`)

Excerpt from `crates/nexa-tool-hssk/src/services/autofill.rs:603-665`:
```rust
    for page in 0..max_pages {
        if transport.is_cancelled() {
            return Err(NexaError::BatchCancelled);
        }

        let resp = transport
            .post_json(
                MEDICAL_RECORDS_GET_ALL_PATH,
                &json!({ "patientId": patient_id, "page": page, "size": page_size }),
            )
            .await?;

        let meta = extract_pagination_meta(&resp);
        if let Some(total) = meta.total_elements {
            observed_total_elements =
                Some(observed_total_elements.map_or(total, |prev| prev.max(total)));
        }

        let records = find_patient_list(&resp, None);
        let page_len = records.len();
        let mut new_unique = 0usize;
        // ... deduplication ...

        let missing_total = observed_total_elements.is_some_and(|total| total > collected.len());
        if page_len == 0 || new_unique == 0 {
            return Ok(if missing_total {
                RecordsFetch::Incomplete
            } else {
                RecordsFetch::Complete(collected)
            });
        }

        if meta.last == Some(true) || meta.total_pages.is_some_and(|tp| page + 1 >= tp) {
            return Ok(if missing_total {
                RecordsFetch::Incomplete
            } else {
                RecordsFetch::Complete(collected)
            });
        }
```

### Revision 1 Scope

**In scope** (the only files to modify):
- `crates/nexa-tool-hssk/src/services/autofill.rs` (`fetch_all_patient_records` `:587-668` only)
- `crates/nexa-tool-hssk/tests/services_tests.rs`
- `plans/README.md` (status row for `025`)

**Out of scope**:
- Every other file from original Plan 025 (already merged and verified at `54d1064`).

### Revision 1 Steps

#### Step R1: Update `fetch_all_patient_records` (`crates/nexa-tool-hssk/src/services/autofill.rs:587-668`)

Replace `for page in 0..max_pages` with a request-budgeted loop (`let mut one_based = false;`, `let mut page = 0usize;`, `let mut pages_fetched = 0usize;`, while `pages_fetched < max_pages`):
1. Increment `pages_fetched += 1;` right after receiving `resp`.
2. **Strict 1-based empty `page == 0`**: when `page == 0 && page_len == 0`:
   - If `meta.total_elements == Some(0) || meta.total_pages == Some(0) || meta.last == Some(true)` → return `Ok(RecordsFetch::Complete(collected))`.
   - Otherwise → set `one_based = true;`, advance `page += 1;`, and `continue` (or return `Ok(RecordsFetch::Incomplete)` if `pages_fetched >= max_pages`).
3. **1-based clamping overlap on `page == 1`**: when `page == 1 && !one_based && new_unique == 0 && page_len > 0`:
   - Set `one_based = true;`.
   - If `missing_total || meta.last == Some(false) || meta.total_pages.is_some_and(|tp| tp > 1) || (page_len >= page_size && observed_total_elements.is_none())`:
     - If `pages_fetched >= max_pages`, return `Ok(RecordsFetch::Incomplete)`.
     - Advance `page += 1;` and `continue` so `page = 2` is fetched.
   - Otherwise → return `Ok(RecordsFetch::Complete(collected))`.
4. **Later empty or duplicate-only pages** (`page_len == 0 || new_unique == 0`):
   - If `page_len == 0` → return `Ok(if missing_total { RecordsFetch::Incomplete } else { RecordsFetch::Complete(collected) })`.
   - If `new_unique == 0`:
     - Fail closed when repeated full pages appear with unknown total: if `missing_total || (page_len >= page_size && observed_total_elements.is_none())` return `Ok(RecordsFetch::Incomplete)`; else return `Ok(RecordsFetch::Complete(collected))`.
5. **1-based vs 0-based `total_pages` check**:
   - Compute `let current_page_1based = if one_based { page } else { page + 1 };`.
   - Use `current_page_1based >= tp` and `current_page_1based < tp` in place of `page + 1 >= tp` / `page + 1 < tp`.
   - Keep `need_next_page` and `pages_fetched >= max_pages` → `Ok(RecordsFetch::Incomplete)` so existing 0-based tests (`PagedRecordsResponder` `.expect(2)` and `TruncatedManyPagesResponder` `.expect(20)`) pass unchanged. Advance `page += 1;` at the end of the loop.

**Verify**: `cargo test -p nexa-tool-hssk --test services_tests --locked` → all existing tests pass.

#### Step R2: Add 1-based pagination & fail-closed regression tests (`crates/nexa-tool-hssk/tests/services_tests.rs`)

Model after `autofill_online_paginates_past_50_and_detects_page2_duplicate` (`crates/nexa-tool-hssk/tests/services_tests.rs:2310-2404`) and `autofill_online_refuses_incomplete_truncated_response` (`:2407-2487`):
1. `autofill_online_handles_one_based_clamping_server_with_and_without_total_elements`:
   - Patient A (with `totalElements: 52, totalPages: 2`): responder returns items `1..=50` for both `page == 0` and `page == 1`, and items `51..=52` (containing a same-date duplicate) on `page == 2` (`expect(3)`). Assert unmatched (leaves cell blank).
   - Patient B (without `totalElements` / `totalPages` / `last` — bare `{"data": {"content": ...}}`): responder returns items `1..=50` for `page == 0` and `page == 1`, and items `51..=52` on `page == 2` (`expect(3)`). Assert unique match on `page == 2` fills the correct `medicalRecordId`.
2. `autofill_online_handles_strict_one_based_empty_page0`:
   - Patient A: returns `[]` on `page == 0`, items `1..=50` on `page == 1`, items `51..=52` on `page == 2` (`expect(3)`). Assert unique match on `page == 2` fills `medicalRecordId`.
   - Patient B (empty history): returns `[]` on `page == 0` and `[]` on `page == 1` (`expect(2)`). Assert terminates cleanly with 0 matches.
3. `autofill_online_fails_closed_on_repeated_full_pages_without_total_elements`:
   - Responder returns the same 50 items (containing 1 matching date) on `page == 0`, `1`, and `2` with no `totalElements` (`expect(3)`). Assert unmatched (fail-closed `Incomplete`, never false-unique).

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-tool-hssk --test services_tests --locked && cargo test --workspace --locked` → all pass, 0 warnings.

### Revision 1 Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test -p nexa-tool-hssk --test services_tests --locked` passes including all 3 new 1-based pagination tests
- [ ] `cargo test --workspace --locked` exits 0
- [ ] Only `crates/nexa-tool-hssk/src/services/autofill.rs`, `crates/nexa-tool-hssk/tests/services_tests.rs`, and `plans/README.md` modified (`git status --short`)
- [ ] `plans/README.md` status row for `025` updated to `DONE`

### Revision 1 STOP conditions

Stop and report back (do not improvise) if:
- Any existing `autofill_online_*` test in `services_tests.rs` fails its `.expect(N)` request-count assertion.
- Live `autofill.rs:587-668` has drifted from `54d1064`.
- A verification fails twice.
