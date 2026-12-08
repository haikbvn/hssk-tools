# Plan 022: Enforce verified patient matching, transaction-safe creates/deletes, and Column DC facility profile hydration

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `022`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 461e4c2..HEAD -- crates/nexa-platform/src/errors.rs crates/nexa-platform/src/events.rs crates/nexa-platform/src/api/transport.rs crates/nexa-platform/src/api/client.rs crates/nexa-batch/src/runner.rs crates/nexa-batch/src/operation.rs crates/nexa-tool-hssk/src/patient.rs crates/nexa-tool-hssk/src/health_checkup/api.rs crates/nexa-tool-hssk/src/health_checkup/ops.rs crates/nexa-tool-hssk/src/services/batch.rs crates/nexa-gui/src/tools/hssk/batch_workspace.rs crates/nexa-gui/src/i18n/mod.rs crates/nexa-gui/src/i18n/keys.rs crates/nexa-gui/src/i18n/vi.rs crates/nexa-gui/src/i18n/en.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1 (Release-Blocking — P0)
- **Effort**: M–L
- **Risk**: MED
- **Depends on**: none
- **Category**: bug / security
- **Planned at**: commit `461e4c2`, 2026-12-06

## Why this matters

Three clinical-safety and transaction-correctness defects can attach health-checkup records to the wrong patient, create duplicate permanent records, mark failed/HTML responses as `Created`/`Deleted`, or bypass the account-locked Column DC facility guard:

1. **Unverified singleton fallback + accidental patient creation**: `resolve_patient` (`crates/nexa-tool-hssk/src/patient.rs:121-126`) falls back to `candidates` whenever `exact.is_empty()`, accepting a sole returned patient even when its echoed identifiers conflict with the workbook query. Returning `PatientNotFound` here would also authorize `allow_create_patient` (`ops.rs:227-229`) on an unverified match, so unverified matches need a distinct non-creatable error.
2. **Duplicate POST retries & HTTP 200 HTML reaching `mark_done`/`Deleted`**: `ThrottledApiClient::request` (`api/client.rs:318-416`) retries ALL methods—including non-idempotent multipart `POST` checkup creates—after `req.send()` errors, `5xx`, or `resp.text()` failures (which can happen *after* the portal committed the record), while still using `POST` legitimately for idempotent read endpoints (`/api/v1/report/patient/search`). Conversely, an HTTP 200 HTML/WAF/login page becomes `Value::String(text)` (`api/client.rs:416`), passes `check_code_10000` in both `sync_create_checkup` and `delete_checkup_record` (`health_checkup/api.rs:333-360`), and reaches `store.mark_done` (`runner.rs:681`) or `RowStatus::Deleted`.
3. **Silent Column DC facility guard bypass when `profile.json` is missing**: `commit_authenticated_session` (`login.rs:419-437`) soft-fails `fetch_profile`, leaving `profile.json` absent. In CLI (`services/batch.rs:547-550`, `cli/tools/hssk.rs:890`), `run_batch` only loads cached `profile.json` and never hydrates a missing profile; in GUI (`batch_workspace.rs:1336-1341`), `has_facility_id` treats `mapping_default_facility` as sufficient when `profile` is `None`. In both paths, `check_row_facility_mismatch` (`coerce.rs:644-646`) receives `expected_facility_id: None` and returns `None` (pass), skipping Safety Invariant #5.

## Current state

- `crates/nexa-tool-hssk/src/patient.rs:15-31, 86-91, 121-126` — broadcasts `SEARCH_FIELDS` (including `"homePhoneNumber"`), filters `exact` by `ECHOED_ID_FIELDS` (which omits `"homePhoneNumber"`), and falls back to all `candidates`:
  ```rust
  const ECHOED_ID_FIELDS: &[&str] = &[
      "medicalIdentifierCode",
      "identification",
      "citizenIdentification",
      "healthInsuranceNumber",
      "personalPhoneNumber",
      "householdCode",
  ];
  // ...
      let exact: Vec<Map<String, Value>> = candidates
          .iter()
          .filter(|c| echoed_exact(c, query))
          .cloned()
          .collect();
      let mut pool = if exact.is_empty() { candidates } else { exact };
  ```
- `crates/nexa-tool-hssk/src/health_checkup/ops.rs:227-252, 361-372` — `PatientNotFound` authorizes `allow_create_patient`:
  ```rust
              Err(NexaError::PatientNotFound { message, msg }) => {
                  if self.mapping.search.allow_create_patient {
                      (None, None, Vec::new())
                  } else {
  ```
- `crates/nexa-platform/src/errors.rs:127-136, 173-181` — `NexaError` exposes `PatientNotFound`, `MultiMatch`, `ApiError`, `RateLimited`, `AuthExpired`, etc. and `NexaError::msg(&self) -> Option<&Msg>`.
- `crates/nexa-platform/src/api/transport.rs:10-34` & `crates/nexa-platform/src/api/client.rs:285-417` — `ThrottledApiClient::request` retries on `req.send()` error (`:353-360`), `is_retryable_status` (`:375-385`), and `resp.text()` error (`:388-399`), and wraps non-JSON 200 text in `Value::String(text)` (`:416`):
  ```rust
              // 2xx success
              self.consecutive_failures = 0;
              if text.is_empty() {
                  return Ok(Value::Null);
              }
              return Ok(serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)));
  ```
- `crates/nexa-tool-hssk/src/health_checkup/api.rs:333-360` — `sync_create_checkup` and `delete_checkup_record` only run `check_code_10000(&resp, ...)`:
  ```rust
  pub async fn sync_create_checkup(
      transport: DynTransport<'_>,
      payload: &Value,
  ) -> Result<(Option<Value>, Value), NexaError> {
      let dto_json = serde_json::to_string(payload)?;
      let resp = transport
          .post_multipart_text(CREATE_PATH, &[("dto", dto_json)])
          .await?;
      check_code_10000(&resp, "HSSK API returned error code 10000")?;
      Ok((extract_record_id(&resp), resp))
  }
  ```
- `crates/nexa-batch/src/runner.rs:605-688` — `store.mark_pending` runs before `op.execute_send`, and `store.mark_done` runs on any `Ok(outcome)` while any `Err(err)` leaves `Pending`.
- `crates/nexa-tool-hssk/src/services/batch.rs:547-558` — only loads cached `profile.json`:
  ```rust
          let profile = req
              .profile
              .clone()
              .or_else(|| session_svc.load_cached_profile());
  ```
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:1336-1341` — allows `Ready` when `profile == None` if `mapping_default_facility` is present:
  ```rust
      fn has_facility_id(&self, cx: &App) -> bool {
          has_resolved_facility_id(
              self.session.read(cx).profile(),
              self.mapping_default_facility.as_deref(),
          )
      }
  ```
- **Repo conventions & locked invariants**:
  - Preserve `tests/golden/vi_messages_golden.json` (33 cases) and all existing Vietnamese constants in `crates/nexa-tool-hssk/src/health_checkup/{schema.rs, builder.rs, api.rs, mod.rs}`.
  - Every `TextKey` added to `crates/nexa-gui/src/i18n/keys.rs` must be added to `ALL_TEXT_KEYS`, `en.rs`, and `vi.rs` (checked by `nexa-gui` i18n parity tests).
  - Match existing `NexaError` + `Msg::new(MessageCode::...)` patterns in `errors.rs` / `events.rs`. Note `plans/README.md:19`: `mapping.yaml` fallback may still populate blank `healthfacilitiesId` in payload construction, while Column DC mismatch verification must NEVER be silently skipped when an account facility is needed.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Platform HTTP tests | `cargo test -p nexa-platform --test http_and_api_tests --locked` | all pass |
| HSSK patient/checkup tests | `cargo test -p nexa-tool-hssk --locked` | all pass |
| Batch runner tests | `cargo test -p nexa-batch --locked` | all pass |
| Full lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Full test suite | `cargo test --workspace --locked` | exit 0, all pass |
| Shell isolation | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-platform/src/errors.rs`
- `crates/nexa-platform/src/events.rs` (additive `MessageCode` only if needed; preserve all golden codes/renderings)
- `crates/nexa-platform/src/api/transport.rs`
- `crates/nexa-platform/src/api/client.rs`
- `crates/nexa-batch/src/operation.rs` (`NoopTransport`)
- `crates/nexa-batch/src/runner.rs` (`execute_send` uncertain-outcome handling `:617-668`)
- `crates/nexa-tool-hssk/src/patient.rs`
- `crates/nexa-tool-hssk/src/health_checkup/api.rs`
- `crates/nexa-tool-hssk/src/health_checkup/ops.rs`
- `crates/nexa-tool-hssk/src/services/batch.rs`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs` (only `has_facility_id` / `launch_batch_run` facility guard when `profile == None`)
- `crates/nexa-gui/src/i18n/{mod.rs, keys.rs, vi.rs, en.rs}` (only if adding new `MessageCode` / UI message keys)
- Tests: `crates/nexa-platform/tests/http_and_api_tests.rs`, `crates/nexa-batch/tests/jobs_tests.rs`, `crates/nexa-tool-hssk/tests/{patient_search_tests.rs, health_checkup_tests.rs, batch_e2e_tests.rs}`
- `plans/README.md` (status row)

**Out of scope**:
- `crates/nexa-gui/src/shell/*` (must remain completely untouched and HSSK-isolated)
- `crates/nexa-platform/src/secrets.rs` (Plan `023`)
- `crates/nexa-tool-hssk/src/services/autofill.rs` (Plan `025`)
- `tests/golden/vi_messages_golden.json` (MUST NOT BE MODIFIED)
- Vietnamese clinical constants in `crates/nexa-tool-hssk/src/health_checkup/{schema.rs, builder.rs}`

## Git workflow

- Branch: `advisor/022-patient-matching-tx-safety-and-profile-guard`
- Commit style: Conventional Commits, e.g. `fix(hssk,platform): enforce verified patient match and idempotency-safe creates`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Add `UnverifiedPatientMatch` and `UncertainOutcome` error variants

In `crates/nexa-platform/src/errors.rs`:
1. Add two variants to `NexaError`:
   - `UnverifiedPatientMatch { message: String, msg: Option<Msg> }`
   - `UncertainOutcome { message: String, msg: Option<Msg> }`
2. Include both in `NexaError::msg(&self)` (`errors.rs:173-181`).
3. If desired for localized UI display, add `MessageCode::RowUnverifiedPatient` / `MessageCode::RowUncertainOutcome` in `crates/nexa-platform/src/events.rs` (with `render_en_parts` + matching `crates/nexa-gui/src/i18n/{mod,keys,vi,en}.rs` arms) — OR use `MessageCode::Passthrough` if you prefer not touching i18n. Either way, do NOT touch `tests/golden/vi_messages_golden.json` or any existing `MessageCode` rendering.

**Verify**: `cargo check -p nexa-platform --locked` → exit 0.

### Step 2: Require verified patient matching in `resolve_patient` and guard `ops.rs`

In `crates/nexa-tool-hssk/src/patient.rs`:
1. Add `"homePhoneNumber"` to `ECHOED_ID_FIELDS` (`:24-31`) because `SEARCH_FIELDS` broadcasts `"homePhoneNumber"`.
2. In `resolve_patient` (`:121-127`), remove the fallback `let mut pool = if exact.is_empty() { candidates } else { exact };`. Instead:
   - If `exact.is_empty()` (note `candidates` is already non-empty here), return `Err(NexaError::UnverifiedPatientMatch { message: format!("search candidate(s) for {repr_q} did not match echoed identifiers"), msg: Some(...) })`.
   - Use `let mut pool = exact;` for the `> 1` `MultiMatch` / `== 1` selection logic.
3. In `crates/nexa-tool-hssk/src/health_checkup/ops.rs:227-297`:
   - Handle `Err(NexaError::UnverifiedPatientMatch { message, msg })` in its own arm (NOT `PatientNotFound`!), saving `search_response_row_<N>.json` in `artifacts` just like `MultiMatch`/`PatientNotFound`, and returning `PreparedRow::early(..., RowStatus::Failed, ...)` so `allow_create_patient` is **never** entered on an unverified match.

**Verify**: `cargo test -p nexa-tool-hssk --test patient_search_tests --locked` → all existing + new patient-search tests pass.

### Step 3: Enforce idempotency-aware HTTP retries for non-idempotent creates

In `crates/nexa-platform/src/api/transport.rs`, `crates/nexa-platform/src/api/client.rs`, and `crates/nexa-batch/src/operation.rs`:
1. Add an idempotency-explicit method on `ApiTransport` (`transport.rs`), e.g. `async fn post_multipart_text_once(&mut self, path: &str, fields: &[(&str, String)]) -> Result<Value, NexaError>` (with a default implementation delegating to `post_multipart_text` so existing `MockTransport` impls in tests keep compiling, and implement it explicitly on `ThrottledApiClient` and `NoopTransport`). Keep `post_json`, `get_json`, `put_json`, `delete_json` retrying as idempotent reads/idempotent ops.
2. In `ThrottledApiClient` (`client.rs:285-425`), parameterize `request` with `RetryPolicy { Idempotent, NonIdempotentWrite }`. Under `NonIdempotentWrite`:
   - Still enforce the circuit breaker (`:292-297`) and `self.throttle().await?` (`:319`).
   - On `req.send()` error (`:353-360`): retry ONLY if `err.is_connect()` (no bytes sent to server) and `attempt < max_retries`; otherwise increment `self.consecutive_failures += 1` and return `Err(NexaError::UncertainOutcome { ... })` immediately without retrying!
   - On `status_u16 == 401` (`:368-373`): return `NexaError::AuthExpired` as today.
   - On `status_u16 == 429`: retry with `Retry-After` backoff as today (429 means server rejected before processing); on `5xx` (`500..=599`): do NOT retry under `NonIdempotentWrite` — increment `self.consecutive_failures += 1` and return `Err(NexaError::UncertainOutcome { ... })`.
   - On `resp.text().await` error (`:388-399`): do NOT retry under `NonIdempotentWrite` — increment `self.consecutive_failures += 1` and return `Err(NexaError::UncertainOutcome { ... })`.

**Verify**: `cargo test -p nexa-platform --test http_and_api_tests --locked` → all pass.

### Step 4: Reject non-JSON/HTML HTTP 200 responses and preserve `PendingVerify`

In `crates/nexa-tool-hssk/src/health_checkup/api.rs` and `crates/nexa-batch/src/runner.rs`:
1. Add a helper `ensure_json_object_success(resp: &Value, context: &str) -> Result<(), NexaError>` in `health_checkup/api.rs`:
   - Run `check_code_10000(resp, ...)?` first.
   - Inspect `resp`: if `!resp.is_object()` (e.g. `Value::String` HTML/text, `Value::Null`, `Value::Array`, etc.), treat `sync_create_checkup` as `NexaError::UncertainOutcome` (server returned 200 non-JSON, outcome unknown — must NOT mark `done`) and `delete_checkup_record` as `NexaError::ApiError` (must NOT report `Deleted`).
   - Also reject explicit JSON error flags when `resp` is an object: e.g. if `resp.get("success").and_then(Value::as_bool) == Some(false)` or `resp.get("error").and_then(Value::as_bool) == Some(true)` or numeric/string `code` is present and not `"0"` / `"200"` / `0` / `200`, return `NexaError::ApiError` (`sync_create_checkup` / `delete_checkup_record`). Keep valid JSON objects that lack a record ID (e.g. `{}` or `{"status":"ok"}`) returning `Ok((extract_record_id(&resp), resp))` so existing `LogNoRecordId` semantics remain intact.
2. Call `sync_create_checkup` via `transport.post_multipart_text_once(CREATE_PATH, ...)` (`api.rs:339`).
3. In `BatchRunner::run_with_sinks` (`runner.rs:617-668`): add an explicit arm for `Err(NexaError::UncertainOutcome { message, msg })` that emits `RowStatus::PendingVerify` (with `msg` or `Msg::new(MessageCode::RowPendingVerify).with_detail(message)`), leaves the SQLite ledger entry in `LedgerState::Pending` (do NOT call `store.mark_done`), and continues the batch (note: if the circuit breaker subsequently opens, the next row hits `RateLimited` and aborts cleanly).

**Verify**: `cargo test -p nexa-batch --locked && cargo test -p nexa-tool-hssk --locked` → all pass.

### Step 5: Hydrate missing facility profile in CLI and close GUI `profile == None` Column DC bypass

In `crates/nexa-tool-hssk/src/services/batch.rs` and `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`:
1. In `HsskBatchService::run_batch` (`services/batch.rs:547-558`):
   - When `profile` is `None` after `session_svc.load_cached_profile()`, call `session_svc.refresh_profile(token.as_str()).await` once:
     ```rust
     let profile = match req
         .profile
         .clone()
         .or_else(|| session_svc.load_cached_profile())
     {
         Some(p) => Some(p),
         None => match session_svc.refresh_profile(token.as_str()).await {
             Ok(ProfileOutcome::Loaded(p)) => Some(p),
             Ok(ProfileOutcome::Unavailable { reason }) => {
                 tracing::warn!(reason = %reason, "facility profile unavailable before batch run");
                 None
             }
             Err(err) => {
                 tracing::warn!(error = %err, "failed to hydrate facility profile before batch run");
                 None
             }
         },
     };
     ```
   - Notice: if a unit test calls `run_batch` with a local `wiremock` URL and stubbed `/api/v1/resource/sys-users/?isLogin=true` not mocked (returns 404), it logs a warning and preserves `profile = None` ONLY if Column DC is blank. To prevent silent Column DC bypass in **live** runs when `profile` is still `None`: inside `HealthCheckupCreateOp::prepare_row` (`ops.rs:135-149`), if `!self.dry_run` (or if `self.profile` is `None` AND `extract_row_facility_code` returns `Some(_)`), Wait — check `ops.rs:135-149` and `health_checkup_tests.rs` first: if any existing test passes `profile: None` with non-blank Column DC, verify before restricting `prepare_row`! At minimum, in `HsskBatchService::run_batch` for `!req.execution_mode.is_dry_run()` when `profile` is `None`, check whether the workbook has any non-blank Column DC cell (or require `profile.is_some()` unless offline/dry-run when Column DC is populated) and return `NexaError::Config` if account facility cannot be verified against a populated Column DC!
2. In `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:1336-1352`:
   - Inspect `has_facility_id` (`:1336-1341`) and `launch_batch_run` (`:1165-1229`): when `self.session.read(cx).profile()` is `None` (even if `mapping_default_facility` is `Some`), the account-locked Column DC guard cannot verify the signed-in clinic's facility! Require `self.session.read(cx).profile().and_then(|p| p.healthfacilities_id.as_deref()).is_some_and(|s| !s.trim().is_empty())` for live runs (`!dry_run`) — or block live runs with `StartBlockReason::NeedFacility` / error notice until `retry_profile` hydrates the account profile — while still allowing `mapping_default_facility` to fill blank payload defaults once profile is loaded (or during Dry-run if desired).

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` → all pass, 0 warnings.

## Test plan

1. **`crates/nexa-tool-hssk/tests/patient_search_tests.rs`** (model after existing tests in the same file):
   - `resolve_patient_rejects_unverified_singleton_with_conflicting_identifier`: mock returns 1 candidate with `citizenIdentification: "999"` for query `"001"`; assert `Err(NexaError::UnverifiedPatientMatch { .. })`.
   - `resolve_patient_matches_exact_home_phone_number`: mock returns 1 candidate echoing `homePhoneNumber: "0241234567"`; assert `Ok`.
   - `resolve_patient_returns_patient_not_found_on_empty_list`: mock returns `[]`; assert `Err(NexaError::PatientNotFound { .. })`.
2. **`crates/nexa-tool-hssk/tests/health_checkup_tests.rs`**:
   - `unverified_patient_match_does_not_trigger_allow_create_patient`: with `allow_create_patient: true`, conflicting singleton emits `RowStatus::Failed` (never `Created` / new patient).
3. **`crates/nexa-platform/tests/http_and_api_tests.rs`**:
   - `post_multipart_text_once_does_not_retry_on_502_or_body_read_error`: `wiremock` expects `1` request, returns `502`, asserts `Err(NexaError::UncertainOutcome { .. })`.
   - `post_multipart_text_once_retries_on_429_and_idempotent_post_json_retries_on_502`: verifies `429` still retries and `post_json` (search) still retries `502`.
4. **`crates/nexa-batch/tests/jobs_tests.rs` & `crates/nexa-tool-hssk/tests/batch_e2e_tests.rs`**:
   - `create_http_200_html_stays_pending_verify`: live create returning HTTP 200 `"<html>login</html>"` emits `RowStatus::PendingVerify` and leaves ledger `LedgerState::Pending`.
   - `create_valid_json_without_record_id_still_marks_done`: `{"status":"ok"}` marks `Done` with `LogNoRecordId`.
   - `delete_http_200_html_fails_not_deleted`: delete returning HTTP 200 HTML emits `RowStatus::Failed`.
   - `cli_batch_hydrates_missing_profile_and_enforces_column_dc`: missing `profile.json` fetches `sys-users/?isLogin=true` and rejects mismatched Column DC.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` exits 0 with all new tests passing
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] `tests/golden/vi_messages_golden.json` is unmodified (`git diff -- tests/golden/`)
- [ ] Only in-scope files are modified (`git status`)
- [ ] `plans/README.md` status row for `022` updated to `DONE`

## STOP conditions

Stop and report back (do not improvise) if:
- Any excerpt in "Current state" does not match live files at `461e4c2`.
- Existing tests in `health_checkup_tests.rs` or `batch_e2e_tests.rs` fail because they intentionally return empty HTTP 200 `""` (`Value::Null`) on create/delete or pass `profile: None` with non-blank Column DC — report which tests fail instead of weakening them.
- `tests/golden/vi_messages_golden.json` tests fail.
- Any verification fails twice.

## Maintenance notes

- `NexaError::UncertainOutcome` pairs directly with the `PENDING_VERIFY` operator review design in `plans/029-pending-verify-review-design.md`.
- Any future portal tool adding a non-idempotent create endpoint must call `post_json_once` / `post_multipart_text_once` rather than idempotent retrying methods.
- Reviewers should scrutinize `ensure_json_object_success` to verify recognized success envelopes on `hososuckhoe.com.vn` (e.g. `{ "code": 0 }`, `{ "code": 200 }`, `{ "medicalRecordId": ... }`, `{ "data": ... }`) are all accepted.
