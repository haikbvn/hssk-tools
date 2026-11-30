# Plan 015c: Port Throttled API Client, Write-Ahead Ledger Pipeline, Reports, Ops & CLI Batch Commands

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git status -sb && cargo test --workspace`
> Confirm Plan `015b` is complete (`mapping`, `excel`, `payload` modules and `offline_parity_tests` passing).
>
> **Master architecture**: see [015-native-gpui-and-login.md](015-native-gpui-and-login.md).

## Status

- **Priority**: P1 (owns all server-safety, deduplication, and release-integrity invariants)
- **Effort**: XL
- **Risk**: HIGH (a bug in throttling, write-ahead `pending` markers, `RunLock`, or SHA-256 updater verification risks server bans, duplicate patient records, or insecure downloads)
- **Depends on**: [015b](015b-phase2-offline-engine-parity.md)
- **Category**: architecture / network pipeline & ops parity
- **Planned at**: commit `36f9b00` (v1.18.0), 2026-11-25

## Why this matters

Phase 3 ports the entire networked execution engine (`api/`, `pipeline/`, `report.py`, `maintenance.py`, `support_bundle.py`, GUI-free `update_check.py`/`update_download.py`) and completes `hssk run`, `hssk update`, and `hssk delete` in `hssk-cli`. Every safety invariant locked in `CLAUDE.md` — sequential throttling, full-jitter exponential backoff, circuit breaker, `RunLock` across GUI+CLI, `fsync` write-ahead `pending` ledger markers, `PENDING_VERIFY` recovery, report formats, support-bundle secret exclusion, and fail-closed SHA-256 updater verification — lives here.

## Decisions already made (maintainer-approved — do not relitigate)

1. **Sequential throttling is non-negotiable**: All data API HTTP traffic flows through one sequential `ApiClient` (zero parallel/concurrent requests).
2. **Facility-ID guard**: `run` (create) and `run_update` (update) verify that the final built payload carries a non-empty `medicalRecordInfo.healthfacilitiesId` (`ensure_facility_resolved`) before dry-run/commit; `run_update` extracts `existing_facility_id` from `records::fetch_detail` as fallback when `profile` and `mapping.defaults` omit it. Missing facility ID produces a per-row `INVALID` (`ROW_PAYLOAD_INVALID`) outcome rather than silently sending `null`.
3. **Updater lives in `hssk-core`**: Move release-check + checksum-verified download logic into `hssk-core::updater` (separate from `ApiClient`, anonymous GitHub-only client, strict host + TLS + SHA-256 enforcement) so `hssk-gui` remains a thin UI layer.
4. **Separate lock files**: `SingleInstanceLock` stays on `data_dir()/hssk-gui.lock`; `RunLock` uses `data_dir()/hssk.lock` so CLI + GUI cannot race `ledger.jsonl`.

## Current state

Python reference modules & parity fixtures inspected at `36f9b00`:
- `src/hssk/api/client.py` (186 lines): sequential `ApiClient`, `request_delay` + random `0..jitter`, `_RETRYABLE_STATUS = {429, 500, 502, 503, 504}`, RFC 7231 HTTP-date + numeric `Retry-After`, full-jitter exponential backoff, circuit breaker (`circuit_breaker_threshold`), `401` → `AuthExpired`, other `>= 400` → `ApiError` (resets `_consecutive_failures`!), interruptible waits (`cancel`).
- `src/hssk/api/adapters.py` (147 lines): `find_patient_list`, `extract_patient_ref`, `extract_record_id`, narrow locate-failure-only `on_drift` (`_search_shape_unrecognised`, `_detail_shape_unrecognised`).
- `src/hssk/api/{patients,exams,records}.py`:
  - `SEARCH_PATH = "/api/v1/report/patient/search"` (6-field broadcast + `_ECHOED_ID_FIELDS` narrowing + `multi_match` handling + `patientId` / `id` fallback)
  - `CREATE_PATH = "/api/v1/medical-record/medical-record/health-examination/create"`
  - `DETAIL_PATH = "/api/v1/medical-record/medical-record/health-examination/get-detail"`
  - `UPDATE_PATH = "/api/v1/medical-record/medical-record/health-examination/update"`
  - `DELETE_PATH = "/api/v1/medical-record/medical-record/medical-record-object-information/delete"` (`POST` with empty body / `Content-Length: 0`)
- `src/hssk/pipeline/{ledger,lock,results,runner}.py`:
  - `Ledger`: `make_key` (`\` → `\\`, `|` → `\|`), `corrupt_lines`, `mark_pending` + `fsync`, `mark_done` + `fsync`, `pending()` = `in _pending && !in _done`. Fixture: `tests/fixtures/parity/sample_ledger.jsonl` (5 lines incl. pending, done, escaped `ABC\|DEF`, and 1 corrupt line).
  - `RunLock`: cross-process non-blocking lock on `data_dir()/hssk.lock`.
  - `runner.py` (720 lines): `_run_batch` + `run` + `run_update` + `run_delete`, `token_expiry_warning` (`LOG_TOKEN_SHORT`), once-per-endpoint `drift_logger` (`LOG_DRIFT`), `first_search_response.json` (`LOG_FIRST_SEARCH_SAVED`), `search_response_row_{N}.json` (`LOG_SEARCH_SAVED_ROW`), `LOG_NO_RECORD_ID`, `payloads/row_{N}.json`.
- `src/hssk/report.py` (80 lines): `new_run_dir`, `results.csv` (UTF-8 BOM `\u{FEFF}`, CRLF via Python `csv.writer`, 8 columns), `events.jsonl` (`codes` list, empty `""` for missing `patientId`/`recordId`), `results.xlsx` (`Results` sheet). Fixtures: `tests/fixtures/parity/sample_report/{results.csv,events.jsonl}`.
- `src/hssk/maintenance.py` (52 lines), `src/hssk/support_bundle.py` (101 lines), `src/hssk_gui/{update_check,update_download}.py`.
- `src/hssk/cli.py` (lines 25–95, 173–283): `_cmd_batch`, `_confirm_production` (aborts on non-interactive/EOF stdin), `run`, `update`, `delete` flags.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format & lint | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| Pipeline/ops tests | `cargo test -p hssk-core --test pipeline_and_ops_tests` | all wiremock/ledger/lock/report/updater tests pass |
| Workspace tests | `cargo test --workspace` | exit 0 |
| Python baseline | `.venv/bin/pytest -q` | exit 0 |

## Scope

**In scope**:
- `Cargo.toml`, `crates/hssk-core/Cargo.toml`
- `crates/hssk-core/src/lib.rs`, `crates/hssk-core/src/errors.rs`, `crates/hssk-core/src/config.rs` (add `run_lock_file()`)
- `crates/hssk-core/src/api/{mod.rs, client.rs, adapters.rs, patients.rs, exams.rs, records.rs}`
- `crates/hssk-core/src/pipeline/{mod.rs, ledger.rs, lock.rs, results.rs, runner.rs}`
- `crates/hssk-core/src/report.rs`, `crates/hssk-core/src/maintenance.rs`, `crates/hssk-core/src/support_bundle.rs`, `crates/hssk-core/src/updater.rs`
- `crates/hssk-cli/src/main.rs` (`run`, `update`, `delete` subcommands)
- `crates/hssk-core/tests/pipeline_and_ops_tests.rs`

**Out of scope**:
- Changes to `crates/hssk-gui/` (`015d`), `packaging/` or `.github/` (`015e`), or `src/hssk/`

## Git workflow

- Commit style: `feat(core,cli): port throttled API client, write-ahead ledger runner, reports, ops, and batch CLI`
- Do **not** push unless instructed.

## Steps

### Step 1: Dependencies & Engine Error Types

1. Add workspace deps in `Cargo.toml` and `crates/hssk-core/Cargo.toml`: `rand`, `sha2`, `zip`, `csv`, `httpdate`, `semver`, `tokio-util`.
2. Add typed errors to `crates/hssk-core/src/errors.rs`:
   - `AuthExpired(String)` (server 401 or invalid/missing local token)
   - `ApiError { message: String, status: Option<u16>, body: Option<String> }`
   - `RateLimited(String)` (retries exhausted or circuit breaker open)
   - `BatchCancelled`
   - `AlreadyRunning` (`RunLock` held by another process)
   - `PatientNotFound { message: String, msg: Option<Msg> }`
   - `MultiMatch { message: String, candidates: Vec<Value>, msg: Option<Msg> }`
3. Add `Settings::run_lock_file(&self) -> Result<PathBuf, HsskError>` returning `self.data_dir()?.join("hssk.lock")` (distinct from `gui_lock_file()` `hssk-gui.lock`).

### Step 2: Port `api/` (`client.rs`, `adapters.rs`, `patients.rs`, `exams.rs`, `records.rs`)

1. `crates/hssk-core/src/api/client.rs`:
   - Struct `ApiClient` owning `reqwest::Client` (`redirect::Policy::none()`), `settings: Settings`, `token: Zeroizing<String>` (never logged), `last_request: Option<Instant>`, `consecutive_failures: usize`, `cancel: CancellationToken`, and `on_log: Arc<dyn Fn(LogEvent) + Send + Sync>`.
   - Send requests strictly sequentially via `&mut self` (so concurrent requests are impossible at the type level).
   - Headers: `Authorization: Bearer <token>`, `Accept: */*`, `User-Agent: hssk-tools/<version>` (plus `Origin`/`Referer`/browser headers when `settings.auth_header_profile == AuthHeaderProfile::Browser`, mirroring `auth/login.rs` for WAF compatibility).
   - `_throttle()`: wait `max(0, request_delay - elapsed_since_last)` + random `0..jitter` using `tokio::select! { _ = tokio::time::sleep(d) => {}, _ = cancel.cancelled() => return Err(BatchCancelled) }`; update `last_request`.
   - Retry loop `0..=max_retries` (`_RETRYABLE_STATUS = [429, 500, 502, 503, 504]` + timeout/connect/transport errors):
     - On retryable failure with attempts left: compute `Retry-After` (numeric float/int seconds OR RFC 7231 HTTP-date via `httpdate::parse_http_date`, clamped `>= 0.0`), else full-jitter backoff `rand::random_range(0.0..=min(backoff_cap, backoff_base * 2^attempt))`; emit `LogEvent` with `MessageCode::LogRetry` (`{"delay": "{:.1}", "attempt": "..."}`), then interruptibly sleep.
     - When retries exhaust: `consecutive_failures += 1`, return `Err(HsskError::RateLimited(...))`.
     - If `consecutive_failures >= settings.circuit_breaker_threshold` at entry, return `Err(HsskError::RateLimited("circuit breaker open ..."))` immediately without issuing HTTP calls.
   - Status handling:
     - `401` → reset `consecutive_failures = 0`, return `AuthExpired` (aborts batch).
     - `>= 400` (non-retryable, e.g. `403`, `404`, `422`) → reset `consecutive_failures = 0`, return `ApiError` with up to 1000 chars of response text (per-row `FAILED`).
     - `2xx` → reset `consecutive_failures = 0`; empty body returns `Value::Null`, JSON parses to `Value`, invalid JSON falls back to `Value::String(text)`.
   - Expose `get(&mut self, path, query)` and `post(&mut self, path, body: Option<&Value>)`: when `body` is `None`, send **no body** (so `records::delete` sends an empty `POST`, matching `records.py:53`).
2. `crates/hssk-core/src/api/adapters.rs`:
   - Transcribe `find_patient_list`, `extract_patient_ref`, and `extract_record_id` identically to `src/hssk/api/adapters.py:1-147` including `_LIST_KEYS`, `_ENVELOPE_KEYS`, `_REF_CONTAINER_KEYS`, and narrow `on_drift` rules (located-but-empty responses never trigger drift!).
3. `crates/hssk-core/src/api/{patients.rs, exams.rs, records.rs}`:
   - Exact endpoint paths and field lists (`SEARCH_FIELDS`, `_ECHOED_ID_FIELDS`, `MultiMatchPolicy::Skip | First | Error`, `fetch_detail` `data` unwrap, `delete` returning `(medical_record_id, raw_resp)`).

### Step 3: Port `pipeline/` (`ledger.rs`, `lock.rs`, `results.rs`, `runner.rs`)

1. `crates/hssk-core/src/pipeline/ledger.rs`:
   - `make_key(identifier: Option<&str>, exam_date: Option<&str>) -> String` escaping `\` → `\\` and `|` → `\|`.
   - `load(path: &Path) -> Result<Ledger, HsskError>`: reads JSONL line-by-line, counts unparseable lines in `corrupt_lines` (valid JSON without `"key"` ignored without incrementing `corrupt_lines`), populates `pending` vs `done` (`recordId`).
   - `done(&key)`, `pending(&key)` (`in pending && !in done`), `has_pending(&self) -> bool` (`self.pending.iter().any(|k| !self.done.contains_key(k))`), `record_id(&key)`, `mark_pending(&mut self, &key)`, `mark_done(&mut self, &key, Option<Value>)`, `reset(&mut self)`.
   - All writes open with append (`fs::OpenOptions::new().create(true).append(true)`), write serialized JSON + `\n`, call `flush()` AND `sync_all()`.
2. `crates/hssk-core/src/pipeline/lock.rs`:
   - `RunLock::acquire(path: &Path) -> Result<RunLock, HsskError>`: opens `path` with `create(true).append(true)`, tries `fs4::FileExt::try_lock(&file)`; on `WouldBlock` returns `Err(HsskError::AlreadyRunning)`. `Drop` unlocks.
3. `crates/hssk-core/src/pipeline/results.rs`:
   - `RowOutcome { row_index, identifier, status: Status, patient_id: Option<Value>, record_id: Option<Value>, msgs: Vec<Msg>, warnings: Vec<Msg>, timestamp: String }` with `message() -> String` (`render_en` joined by `"; "`) and `warning_texts() -> Vec<String>`.
   - `RunSummary { total, counts: HashMap<Status, usize>, outcomes: Vec<RowOutcome>, run_dir: PathBuf, aborted: bool, abort_reason: String }`.
4. `crates/hssk-core/src/pipeline/runner.rs`:
   - Callbacks trait/struct (`on_progress(done, total)`, `on_row(RowOutcome)`, `on_log(LogEvent)`).
   - `RunOptions`: `input_path`, `mapping`, `token`, `dry_run`, `limit: Option<usize>`, `settings: Settings`, `ledger_override: Option<Ledger>`, `retry_pending: bool`, `cancel: CancellationToken`.
   - Implement `estimate_batch_seconds` (`(request_delay + jitter / 2.0 + 0.8) * 2.0 * rows`), `token_expiry_warning` (using `decode_exp`, emitting `LOG_TOKEN_SHORT` in commit mode when remaining < needed), and shared `run_batch_locked` acquiring `RunLock` at entry.
   - Implement `run` (create), `run_update` (update — ledger-free), and `run_delete` (delete — ledger-free, dry-run marker `{"action":"delete","medicalRecordId":...,"patientId":...,"medicalIdentifierCode":...}`) mirroring `src/hssk/pipeline/runner.py:380-720`:
     - Enforce `ensure_facility_resolved(&payload)` in `run` and `run_update` (extracting `existing_facility_id` from `detail` as fallback in `run_update`); turn failures into per-row `Status::Invalid` (`ROW_PAYLOAD_INVALID`).
     - In `run` commit mode: call `ledger.mark_pending(&key)?` immediately **before** `exams::create`, and `ledger.mark_done(&key, rid)` immediately **after** `exams::create`. When `!retry_pending && ledger.pending(&key)`, emit `Status::PendingVerify` with `MessageCode::RowPendingVerify`.
     - Write `first_search_response.json`, `search_response_row_{N}.json` (on `NO_PATIENT`/`MULTI_MATCH`), and `payloads/row_{N}.json` (in dry-run).
     - Call `report::write_report(&run_dir, &outcomes, dry_run)` at the end of every batch (even when aborted/cancelled mid-run!).

### Step 4: Port `report.rs`, `maintenance.rs`, `support_bundle.rs`, `updater.rs`

1. `crates/hssk-core/src/report.rs` (`src/hssk/report.py`):
   - `new_run_dir(base: &Path, dry_run: bool)`: `run-YYYYMMDD-HHMMSS[-dryrun]` using local clock.
   - `write_report(run_dir: &Path, outcomes: &[RowOutcome], dry_run: bool)`:
     - `results.csv`: write UTF-8 BOM `\u{FEFF}`, CRLF line terminators (`csv::Terminator::CRLF`), 8 headers `["row","identifier","status","patientId","recordId","message","warnings","timestamp"]`.
     - `events.jsonl`: one JSON object per line with those 8 fields (converting `None` `patientId`/`recordId` to `""` to match `tests/fixtures/parity/sample_report/events.jsonl`) plus `"codes": [{"code": ..., "params": ...}]`.
     - `results.xlsx`: `"Results"` worksheet written via `rust_xlsxwriter`.
2. `crates/hssk-core/src/maintenance.rs` (`src/hssk/maintenance.py`):
   - `find_old_runs(base: &Path, retention_days: u64, now_unix: Option<f64>) -> Vec<PathBuf>`: matches only directories named `run-*` whose `modified()` timestamp is older than `now - retention_days * 86_400`, sorted; `retention_days == 0` returns empty.
   - `purge_runs(paths: &[PathBuf]) -> usize`: removes each recursively, ignoring per-dir `io::Error`.
3. `crates/hssk-core/src/support_bundle.rs` (`src/hssk/support_bundle.py`):
   - `build_support_bundle(settings: &Settings, dest_zip: &Path, include_events: bool, extra_snapshot: Option<Value>) -> Result<PathBuf, HsskError>`:
     - Writes `snapshot.json` (`generated_at`, `platform`, `versions`, redacted non-secret `settings`, optional `ui`),
     - Double-redacts `data_dir()/logs/*.log*` via `redact_secrets` into `logs/<name>`,
     - Copies `mapping.yaml` and `mapping.update.yaml` (if present) into `config/`,
     - Adds newest `output/run-*/events.jsonl` as `events.jsonl` **only** when `include_events == true`,
     - **Never** reads or includes `secrets/` (`token.json`, `profile.json`), `payloads/`, or `search_response_*.json`.
4. `crates/hssk-core/src/updater.rs` (`src/hssk_gui/{update_check,update_download}.py`):
   - `is_newer(latest_tag: &str, current: &str) -> bool`: parse with `semver::Version` after stripping leading `v`/`V` (normalizing 2-part versions like `1.0` to `1.0.0` if needed) so `2.0.0 > 2.0.0-alpha.1` works accurately!
   - `select_asset(assets: &[Asset], os: &str, arch: &str) -> Option<&Asset>`: `windows` → `.exe`; `macos` + `x86_64` → `-intel.dmg`; `macos` + `aarch64` → `-apple-silicon.dmg`.
   - `fetch_release_info(client_override_url: Option<&str>) -> Option<ReleaseInfo>`: `GET` GitHub releases/latest (`Accept: application/vnd.github+json`, `User-Agent: hssk-tools/<ver>`), parsing `digest: "sha256:<hex>"`.
   - `download_asset(asset: &Asset, settings: &Settings, dest_dir: Option<&Path>, on_progress, cancel) -> Result<PathBuf, UpdateDownloadError>`:
     - **Fail closed** if `asset.sha256` is `None`/empty.
     - Reject non-`https` (unless loopback HTTP in tests) or initial host not in `{"github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"}`.
     - Configure `reqwest::redirect::Policy::custom(...)` allowing at most 5 redirects **only** to `https` URLs whose host is in `_ALLOWED_HOSTS` (stop on any other redirect target!).
     - Stream 64 KiB chunks to `<name>.part`, check `cancel.is_cancelled()`, verify exact byte count `== asset.size` and lowercase hex `sha2::Sha256` `== asset.sha256` before atomic rename to final path and deleting stale files in `data_dir()/updates/`.

### Step 5: Complete `hssk-cli` (`run`, `update`, `delete`) & Integration Tests

1. Update `crates/hssk-cli/src/main.rs` adding `Run`, `Update`, and `Delete` subcommands mirroring `src/hssk/cli.py:244-283` (`-i/--input`, `-m/--mapping`, `--commit`, `--limit`, `--delay`, `--yes`, plus `--reset-ledger` and `--retry-pending` on `run`):
   - `_confirm_production(action)`: prints `"⚠️  PRODUCTION — this will {action} LIVE medical records."` and prompts `"Proceed? [y/N]: "` **only when stdin is a terminal** (`std::io::IsTerminal`); non-interactive stdin aborts safely unless `--yes` is passed!
   - Uses `TokenStore::os_default` + `is_valid(settings.token_exp_skew)` (note: if expired/missing, fail with clear error telling user to run `hssk login`).
   - Hooks `Ctrl+C` (`tokio::signal::ctrl_c`) to trip `CancellationToken` cleanly so an active backoff aborts promptly and writes partial report.
2. Add `crates/hssk-core/tests/pipeline_and_ops_tests.rs` covering:
   - `ApiClient` sequential throttling, `Retry-After` seconds + HTTP-date, exponential backoff on 429/5xx, circuit breaker opening, `401` → `AuthExpired`, `403`/`422` → `ApiError` (resetting breaker), immediate `CancellationToken` abort during backoff.
   - `adapters` probe & narrow `on_drift` (empty `items: []` never triggers drift; malformed unexpected object triggers once per endpoint).
   - `Ledger` compatibility loading `tests/fixtures/parity/sample_ledger.jsonl` (`MIC001` done, `MIC002` pending, `ABC|DEF` escaped done, `corrupt_lines == 1`), write-ahead `pending` → `PENDING_VERIFY` on next run → `--retry-pending` recovery.
   - `RunLock` cross-handle contention (`AlreadyRunning`).
   - Full wiremock `run` (create dry-run + commit), `run_update` (ledger-free, `existing_facility_id` fallback), `run_delete` (empty-body POST, ledger-free), and missing-`healthfacilitiesId` per-row `INVALID`.
   - `report` parity against `tests/fixtures/parity/sample_report/{results.csv,events.jsonl}`.
   - `maintenance` old-run pruning, `support_bundle` zip verifying zero secrets/payloads & double-redacted logs, and `updater` SHA-256 mismatch fail-closed + disallowed redirect host rejection + `semver` upgrade ordering.

## Verification

```bash
cargo fmt --all -- --check && \
cargo clippy --workspace --all-targets -- -D warnings && \
cargo test --workspace && \
.venv/bin/pytest -q
```
Expected:
- All `hssk-core`, `hssk-cli`, and `hssk-gui` tests pass, clippy clean, Python regression suite green.

## STOP conditions

- Any wiremock test reveals `reqwest` failing to send an exact zero-byte body (`Content-Length: 0`) on `records::delete` POST — stop and verify HTTP headers/body wiring.
- `runner.rs` parity check produces a different CSV/JSONL byte representation than `tests/fixtures/parity/sample_report/{results.csv,events.jsonl}` — stop and inspect before moving to `015d`.
- A test fails to release `RunLock` or `Ledger` panics under `CancellationToken` abort — stop and resolve before proceeding.
