# Plan 017a: Build Nexa Foundation Crates (`nexa-platform`, `nexa-sdk`, `nexa-tabular`, `nexa-batch`)

> **Executor instructions**: Follow this plan step by step. Run every verification command and confirm the expected result before moving to the next step. If anything in the "STOP conditions" section occurs, stop and report — do not improvise. When done, update the status row for `017a` in `plans/README.md` — unless a reviewer dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat b04b468..HEAD -- Cargo.toml crates/hssk-platform crates/hssk-schema crates/hssk-jobs`
> Confirm zero unexpected drift in `Cargo.toml`, `crates/hssk-platform/`, `crates/hssk-schema/`, and `crates/hssk-jobs/`, and compare the "Current state" excerpts below against disk; on mismatch, treat it as a STOP condition.
>
> **Master architecture**: see [017-nexa-multi-tool-platform.md](017-nexa-multi-tool-platform.md).

## Status

- **Priority**: P1 (blocks `017b`, `017c`, `017d`, `017e`)
- **Effort**: L
- **Risk**: MED (defines new SQLite WAL v1 schema, `ProviderSecretVault`, `ThrottledApiClient`, `NexaTool` SDK, and generalized `nexa-tabular` / `nexa-batch` engines alongside existing `hssk-*` crates)
- **Depends on**: `plans/016-layered-extensible-architecture.md` (already landed at `b04b468`)
- **Category**: migration / architecture
- **Planned at**: commit `b04b468`, 2026-12-05

## Why this matters

Today `hssk-platform` hardcodes `hososuckhoe.com.vn` URLs, `AuthClient`, `ProfileData` (`PER_DATA`), and a singleton `hssk.db` schema keyed by `module_id`, while `hssk-jobs` assumes every batch writes to an HTTP `ApiTransport` for clinical modules. Creating the 4 portal-agnostic foundation crates (`nexa-platform`, `nexa-sdk`, `nexa-tabular`, `nexa-batch`) decouples shared infrastructure from HSSK while keeping `crates/hssk-*` compiling until `017e` cutover.

## Decisions already made (do not relitigate)

1. **Additive workspace edits only:** Append `crates/nexa-platform`, `crates/nexa-sdk`, `crates/nexa-tabular`, and `crates/nexa-batch` to `Cargo.toml`'s `[workspace].members` alongside existing `crates/hssk-*` crates. Do **not** remove `crates/hssk-*` here (`017e` does that).
2. **No external crates.io additions:** Reuse only `[workspace.dependencies]` already locked in `Cargo.toml` and `Cargo.lock`. Refresh `Cargo.lock` offline with `cargo check --workspace --offline` after editing `Cargo.toml` and before running any `--locked` command.
3. **Clean-cut Nexa config & paths:**
   - `APP_NAME = "nexa"`, `APP_DISPLAY_NAME = "Nexa"`, `APP_BUNDLE_ID = "com.haikbvn.nexa"`, `KR_SERVICE = "nexa"`.
   - Windows `platform_user_data_dir()` returns `dirs::data_local_dir()?.join(APP_NAME)` (`%LOCALAPPDATA%\nexa`, removing the legacy double `.join(APP_NAME).join(APP_NAME)`).
   - `updater.rs` keeps `pub const GITHUB_REPO: &str = "haikbvn/hssk-tools";` (deriving `LATEST_RELEASE_URL` and `RELEASES_PAGE_URL` from it) until the GitHub repo is renamed, and updates `User-Agent` to `format!("nexa/{}", crate::crate_version())`.
4. **Unit variants in `nexa-tabular`:** Add `FieldSection::Root` and `FieldGroup::General` as unit variants (NOT `Custom(&'static str)`, which breaks `#[derive(Deserialize)]`).
5. **Arc blanket impl & sensitive auth header:** Implement `SecretStore for Arc<T>` where `T: SecretStore + ?Sized` in `nexa-platform::secrets`. Re-apply `hv.set_sensitive(true)` on every request inside `ThrottledApiClient` when building request headers from `auth_header`.

## Current state

- `Cargo.toml` (`lines 1–10`): 7 workspace members `crates/hssk-platform`..`crates/hssk-gui`; `[workspace.dependencies]` at `lines 19–59`.
- `crates/hssk-platform/Cargo.toml` (`lines 1–36`): lists `async-trait`, `base64`, `chrono`, `dirs`, `dotenvy`, `fs4`, `httpdate`, `keyring`, `keyring-core`, `rand`, `regex`, `reqwest`, `rusqlite`, `semver`, `serde`, `serde_json`, `sha2`, `thiserror`, `tokio`, `tokio-util`, `tracing`, `tracing-subscriber`, `zeroize`, `zip`; dev-deps `tempfile`, `wiremock`.
- `crates/hssk-platform/src/config.rs` (`lines 9–55, 220–257`): couples `APP_NAME = "hssk-tools"`, `DEFAULT_BASE_URL`, `DEFAULT_LOGIN_URL`, `HSSK_*` env vars, `hssk.db`, and double-nested Windows `base.join(APP_NAME).join(APP_NAME)` (`line 232`).
- `crates/hssk-platform/src/auth/token_store.rs` (`lines 15–16, 107–111`): `KR_SERVICE = "hssk-tools"`, `SecretStore` trait lacks `impl<T: SecretStore + ?Sized> SecretStore for Arc<T>`.
- `crates/hssk-platform/src/api/client.rs` (`lines 42–46, 77–87, 149–178`): `ApiClient` couples `ProfileData` context headers (`health_facility_id`, `role_type`, `doctor_id`, `per_data`) and `----HsskFormBoundary`.
- `crates/hssk-platform/src/storage/{mod.rs, sqlite.rs}` (`lines 21–73`): `hssk.db` v2 DDL (`ledger_entries` keyed by `(module_id, dedup_key)` with `patient_id`, `runs` with `module_id`, `export_presets` with `module_id`, `catalog_cache` with `catalog_key` only).
- `crates/hssk-platform/src/errors.rs` (`lines 7–176`): `thiserror` exemplar (`AuthError`, `StorageError`, `MappingResolveError`, `HsskError` with `.msg()` helper). Match this pattern for `NexaError`.
- `crates/hssk-jobs/src/lock.rs` (`lines 13–51`): `RunLock` using stdlib `std::fs::File::try_lock()`; promote this into `nexa-platform/src/lock.rs` and re-export from `nexa-batch` so both `BatchRunner` and `nexa-app::ToolManagementService` can guard against concurrent tool batches without `nexa-app` depending on `nexa-batch`.
- `crates/hssk-schema/src/schema.rs` (`lines 17–34, 349–369`): `FieldSection`, `FieldGroup`, `RecordSchema`, `record_info_targets_from_fields` (used by `mapping.rs` and `template.rs`).
- `crates/hssk-jobs/src/{operation.rs, runner.rs, export_runner.rs, report.rs}`:
  - `operation.rs:165–182`: `BatchOperation` uses `module_id(&self) -> &'static str`.
  - `export_runner.rs:141–161, 341–363`: `ExportJob` uses `module_id(&self)`, `RunRecord`, `ExportSummary`.
  - `runner.rs:60–70, 226–265, 729–735`: `RunOptions` takes `settings: Settings`; `estimate_batch_seconds` / `token_expiry_warning_from_exp` read `settings.request_delay`/`jitter`; `RunOutcome` & `ReportContext` use `module_id`.
- Exemplar tests: `crates/hssk-platform/tests/{storage_tests.rs, platform_contracts_tests.rs, http_and_api_tests.rs, auth_tests.rs}`, `crates/hssk-schema/tests/schema_tests.rs`, `crates/hssk-jobs/tests/jobs_tests.rs`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Refresh lockfile offline | `cargo check --workspace --offline` | exit 0, updates `Cargo.lock` locally without network |
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Lint foundation crates | `cargo clippy -p nexa-platform -p nexa-sdk -p nexa-tabular -p nexa-batch --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Test foundation crates | `cargo test -p nexa-platform -p nexa-sdk -p nexa-tabular -p nexa-batch --locked` | exit 0, all unit + integration tests pass |
| Workspace compile check | `cargo check --workspace --locked` | exit 0 (existing `hssk-*` crates remain unbroken) |

## Scope

**In scope** (create or modify only these paths):
- `Cargo.toml` (append the 4 `crates/nexa-*` members only) and `Cargo.lock` (updated via `cargo check --workspace --offline`)
- `crates/nexa-platform/**` (create)
- `crates/nexa-sdk/**` (create)
- `crates/nexa-tabular/**` (create)
- `crates/nexa-batch/**` (create)
- `plans/README.md` (status update on completion)

**Out of scope** (do NOT modify):
- Any file under `crates/hssk-*`, `config/`, `packaging/`, `.github/`, `tests/golden/`, or `.gitignore`.
- `crates/nexa-tool-hssk`, `crates/nexa-app`, `crates/nexa-cli`, `crates/nexa-gui` (owned by `017b`–`017d`).

## Git workflow

- Branch: `advisor/017a-foundation-crates`
- Conventional commits per logical crate/step (e.g. `feat(nexa-platform): add portal-agnostic platform foundation`).
- Do **not** push or open a PR unless instructed.

## Steps

### Step 1: Add the 4 foundation members to `Cargo.toml` and scaffold `crates/nexa-platform`
1. Append `"crates/nexa-platform"`, `"crates/nexa-sdk"`, `"crates/nexa-tabular"`, `"crates/nexa-batch"` to `[workspace].members` in `Cargo.toml` (keep all 7 `"crates/hssk-*"` entries intact).
2. Create `crates/nexa-platform/Cargo.toml` matching `crates/hssk-platform/Cargo.toml` dependencies (`name = "nexa-platform"`).
3. Implement `crates/nexa-platform/src/`:
   - `config.rs`: `APP_NAME = "nexa"`, `APP_DISPLAY_NAME = "Nexa"`, `APP_BUNDLE_ID = "com.haikbvn.nexa"`, `AppSettings` (with `output_retention_days`, `data_dir_override`, `config_dir_override`, `secrets_dir_override`, `default_http: HttpThrottleConfig`), env vars `NEXA_DATA_DIR`, `NEXA_CONFIG_DIR`, `NEXA_SECRETS_DIR`, `NEXA_OUTPUT_RETENTION_DAYS`, `NEXA_HTTP_*`. Implement `validate_segment`, `db_file()` → `nexa.db`, `output_dir()`, `tool_output_dir(tool_id)`, `logs_dir()`, `log_file()` → `nexa.log`, `ui_settings_file()`, `gui_lock_file()` → `nexa-gui.lock`, `run_lock_file()` → `nexa.lock`, `tool_run_lock_file(tool_id)` → `locks/<tool_id>.lock`, `tool_config_dir(tool_id)`, `tool_workflow_config_dir(tool_id, workflow_id)`, `provider_secrets_dir(provider_id)`, `ensure_provider_secrets_dir(provider_id)` (`0o700` on Unix), single-join Windows `platform_user_data_dir()` (`%LOCALAPPDATA%\nexa`), and `write_atomic`.
   - `http.rs`: `HttpThrottleConfig` + `HttpThrottleConfig::from_env_with_prefix(prefix, fallback)`, `HeaderProfile` (`Native` → `User-Agent: nexa/<version>`, `Browser`), `insert_origin_and_referer(headers, origin_url)`, `insert_browser_fingerprint_headers(headers)`, `build_http_client`, `parse_retry_after`, `parse_retry_after_secs`.
   - `secrets.rs`: `KR_SERVICE = "nexa"`, `Credentials`, `OtpCode`, `TokenData`, `mask`, `decode_exp`, `SecretStore`, `impl<T: SecretStore + ?Sized> SecretStore for Arc<T>`, `OsKeyringStore`, `InMemorySecretStore`, and `ProviderSecretVault` (`save_json_secret`, `load_json_secret`, `clear_secret`, `save_metadata`, `load_metadata`, `clear_metadata`) storing keyring secrets under `("nexa", "{provider_id}:{key}")` with `0o600` fallback `<secrets_dir>/<provider_id>/<key>.json`. Do **not** include HSSK `AuthClient` or `ProfileData`.
   - `api/{mod.rs, transport.rs, client.rs, adapters.rs}`: `ApiTransport` + `DynTransport<'a>`, `ThrottledApiClient` (generic `base_url`, `default_headers`, `HttpThrottleConfig`, `auth_header: Option<(HeaderName, Zeroizing<String>)>`, `context_headers: Vec<(HeaderName, HeaderValue)>`, re-applying `hv.set_sensitive(true)` when attaching `auth_header` on each request, boundary `----NexaFormBoundary...`), and generic `DriftTracker` only (no HSSK patient/record probing).
   - `storage/{mod.rs, sqlite.rs}`: `FAILED_ROWS_FILENAME = "failed_rows.xlsx"`, `ledger_namespace(tool_id, workflow_id)`, `LedgerState`, `RunRecord` (`tool_id`, `workflow_id`, ...), `RunFilter` (`tool_id`, `workflow_id`, `kind`, `dry_run`, `limit`, `offset`), `ExportPreset` (`namespace`), `CachedCatalog` (`namespace`, `catalog_key`), `ToolKvEntry`, `ToolPreference { tool_id: String, enabled: bool, pinned: bool, sort_order: Option<i64>, updated_at: String }`, `StateStore`, and `SqliteStore` implementing the greenfield v1 DDL (`ledger_entries`, `runs`, `export_presets`, `catalog_cache`, `tool_kv`, `tool_preferences`). Extend `StateStore` with `get_tool_preference`, `list_tool_preferences`, `upsert_tool_preference`, `upsert_tool_preferences_batch` (atomic single SQLite transaction for sidebar reordering), `delete_tool_preference`, `count_catalogs_for_tool` & `delete_catalogs_for_tool` (matching exact `namespace = ?1` OR escaped `namespace LIKE ?2 ESCAPE '\'` for `{escaped_tool_id}:%`), and `count_tool_kv` & `clear_tool_kv`.
   - `ui_settings.rs`: `BatchUiDefaults`, `UiSettings` (`language`, `terms_accepted`, `last_tool_id`, `last_workflow_id`, `batch_defaults`, `check_updates`, `auto_purge`, `window`, `theme`, `sidebar_collapsed`, `ui_zoom`, `tool_settings: BTreeMap<String, Value>`), `get_tool_settings<T>`, `set_tool_settings<T>`.
   - `errors.rs` (`NexaError` including `UnknownTool { tool_id: String, available: String }` and `ToolDisabled { tool_id: String }`, `AuthError`, `StorageError`, `MappingResolveError`), `events.rs` (all `MessageCode`/`Msg`/`LogEvent`/`RowStatus`/`render_en` matching `tests/golden/vi_messages_golden.json`), `logging.rs`, `lock.rs` (`SingleInstanceLock` + promoted `RunLock` with `acquire(path)`, `acquire_for_settings(&AppSettings)`, and `acquire_for_tool(&AppSettings, tool_id)`), `maintenance.rs` (scan both `<output_dir>/run-*` and `<output_dir>/<tool_id>/run-*`), `support_bundle.rs` (collect `<config_dir>/tools/**`, `<output_dir>/*/run-*` optional `events.jsonl`, exclude `secrets/` and `nexa.db*`), `updater.rs` (`GITHUB_REPO = "haikbvn/hssk-tools"`, `User-Agent: nexa/<version>`, using `settings.default_http.connect_timeout`/`read_timeout`).

**Verify**: `cargo check -p nexa-platform --offline && cargo clippy -p nexa-platform --all-targets -- -D warnings` → exit 0 with 0 warnings (Note: placeholder `Cargo.toml`s for the other 3 new crates aren't needed yet if added to `Cargo.toml` step-by-step, OR add `crates/nexa-platform` first, then each crate in Steps 2–4).

### Step 2: Implement `crates/nexa-sdk`
1. Create `crates/nexa-sdk/Cargo.toml` (`nexa-platform`, `serde`, `serde_json`).
2. Create `crates/nexa-sdk/src/lib.rs` with the exact `ToolAuthStatus`, `ToolCategory`, `ToolIcon`, `AuthRequirement`, `ToolCapabilities`, `GuideSection`, `WorkflowDescriptor`, `ToolDescriptor`, `ToolContext`, and `NexaTool` (including default `auth_status` and `clear_session`) definitions from [017-nexa-multi-tool-platform.md](017-nexa-multi-tool-platform.md).

**Verify**: `cargo check -p nexa-sdk --offline && cargo clippy -p nexa-sdk --all-targets -- -D warnings` → exit 0 with 0 warnings.

### Step 3: Implement `crates/nexa-tabular`
1. Create `crates/nexa-tabular/Cargo.toml` (deps matching `crates/hssk-schema/Cargo.toml`, replacing `hssk-platform` with `nexa-platform`).
2. Migrate `crates/hssk-schema/src/**` into `crates/nexa-tabular/src/**`, replacing `HsskError` → `NexaError` and `hssk_platform` → `nexa_platform`.
3. In `crates/nexa-tabular/src/schema.rs`: add unit variants `FieldSection::Root` and `FieldGroup::General`, update `record_info_targets_from_fields` to include `FieldSection::Root | FieldSection::RecordInfo | FieldSection::Identifier`, and ensure `template_section_for` handles `FieldGroup::General`.
4. Re-export `FAILED_ROWS_FILENAME` from `nexa_platform::storage::FAILED_ROWS_FILENAME` in `excel/failed_rows.rs`.

**Verify**: `cargo check -p nexa-tabular --offline && cargo clippy -p nexa-tabular --all-targets -- -D warnings` → exit 0 with 0 warnings.

### Step 4: Implement `crates/nexa-batch`
1. Create `crates/nexa-batch/Cargo.toml` (deps matching `crates/hssk-jobs/Cargo.toml`, replacing `hssk-platform`/`hssk-schema` with `nexa-platform`/`nexa-tabular`).
2. Migrate `crates/hssk-jobs/src/**` into `crates/nexa-batch/src/**`:
   - Add `pub struct NoopTransport;` implementing `ApiTransport` returning `Err(NexaError::Config("offline batch cannot issue HTTP requests".into()))`.
   - Update `BatchOperation` (`operation.rs`) and `ExportJob` (`export_runner.rs`) from `module_id(&self)` to `tool_id(&self) -> &'static str` + `workflow_id(&self) -> &'static str`.
   - Re-export `pub use nexa_platform::lock::RunLock;` in `crates/nexa-batch/src/lock.rs` (and `lib.rs`).
   - Update `RunOptions` (`runner.rs`) to use `AppSettings` + `pub throttle: HttpThrottleConfig` (using `&opts.throttle` in `estimate_batch_seconds` and `token_expiry_warning_from_exp`), acquire `RunLock::acquire_for_tool(&opts.settings, op.tool_id())?` (and likewise in `ExportRunner`), write outputs under `settings.tool_output_dir(op.tool_id())?`, key ledger calls with `&ledger_namespace(op.tool_id(), op.workflow_id())`, and populate `tool_id` + `workflow_id` on `RunOutcome`, `RunRecord`, `ExportSummary`, `ReportContext`, and `RunMetaSink`.
3. Refresh lockfile offline (`cargo check --workspace --offline`) so all 4 crates are locked.

**Verify**: `cargo check --workspace --offline && cargo clippy -p nexa-platform -p nexa-sdk -p nexa-tabular -p nexa-batch --locked --all-targets -- -D warnings` → exit 0 with 0 warnings.

### Step 5: Migrate and expand tests for all 4 foundation crates
1. Migrate and update tests (see **Test plan** below).
2. Run formatting, lints, and tests across all 4 crates plus workspace check.

**Verify**: `cargo fmt --all -- --check && cargo test -p nexa-platform -p nexa-sdk -p nexa-tabular -p nexa-batch --locked && cargo check --workspace --locked` → exit 0, all tests pass.

## Test plan

- **`crates/nexa-platform/tests/`** (model after `crates/hssk-platform/tests/{storage_tests.rs, platform_contracts_tests.rs, http_and_api_tests.rs}`):
  - `storage_tests.rs`: WAL pragmas (`nexa.db`, `user_version == 1`), `namespace`-scoped ledger isolation (`hssk:health-checkup` vs `other:op`), `tool_id`/`workflow_id` `runs` filtering, `export_presets`, `catalog_cache` namespace isolation + `count_catalogs_for_tool`/`delete_catalogs_for_tool` (`hssk` + `hssk:health-checkup` deleted while `hssk_extra` stays untouched via `LIKE ... ESCAPE '\'`), `tool_kv` set/get/delete + `count_tool_kv`/`clear_tool_kv`, and `tool_preferences` CRUD + atomic `upsert_tool_preferences_batch` ordering.
  - `platform_contracts_tests.rs`: `ProviderSecretVault` isolation across two providers (`hssk` vs `mock-portal`) with both `InMemorySecretStore` and `0o600` file fallback + `Arc<dyn SecretStore>`, `AppSettings` / `HttpThrottleConfig` env var parsing + path-traversal validation, `RunLock::acquire_for_tool` contention returning `NexaError::AlreadyRunning`, `UiSettings::tool_settings` round-trip, `maintenance::find_old_runs` nested `<output_dir>/<tool_id>/run-*`, `support_bundle` redaction & exclusion of `secrets/` + `nexa.db*`, and 33-case `../../tests/golden/vi_messages_golden.json` EN checks.
  - `http_and_api_tests.rs`: `ThrottledApiClient` throttling, `Retry-After`, backoff, circuit breaker, cancellation, sensitive `auth_header`, `HeaderProfile::Native` (`nexa/<ver>`) vs `Browser`, `----NexaFormBoundary` multipart encoding (`wiremock`).
- **`crates/nexa-sdk/tests/sdk_tests.rs`** (new): verify `ToolDescriptor`, `AuthRequirement`, `ToolAuthStatus` serde/defaults (`NotRequired` vs `SignedOut`), `ToolCategory`, and `ToolContext` invariants.
- **`crates/nexa-tabular/tests/schema_tests.rs`** (model after `crates/hssk-schema/tests/schema_tests.rs`): migrate synthetic 13-field `TEST_FIELDS` tests + add test verifying `FieldSection::Root` and `FieldGroup::General` serialization, `record_info_targets_from_fields`, and template generation.
- **`crates/nexa-batch/tests/jobs_tests.rs`** (model after `crates/hssk-jobs/tests/jobs_tests.rs`): migrate batch/export/lock tests + add **`noop_transport_offline_batch_writes_results_and_run_history`** verifying a standalone offline `BatchOperation` using `NoopTransport` writes `results.xlsx` under `<output_dir>/<tool_id>/` and records `RunRecord` in SQLite.
- **Verification command**: `cargo test -p nexa-platform -p nexa-sdk -p nexa-tabular -p nexa-batch --locked` → exit 0, 0 failures.

## Done criteria

- [ ] `Cargo.toml` includes `crates/nexa-platform`, `crates/nexa-sdk`, `crates/nexa-tabular`, `crates/nexa-batch` alongside existing `crates/hssk-*`, and `Cargo.lock` is updated offline.
- [ ] `cargo fmt --all -- --check` exits 0.
- [ ] `cargo clippy -p nexa-platform -p nexa-sdk -p nexa-tabular -p nexa-batch --locked --all-targets -- -D warnings` exits 0.
- [ ] `cargo test -p nexa-platform -p nexa-sdk -p nexa-tabular -p nexa-batch --locked` passes 100% of unit, integration, `wiremock`, SQLite WAL, and 33 golden EN tests.
- [ ] `cargo check --workspace --locked` exits 0 (legacy `hssk-*` crates remain intact).
- [ ] `grep -rn "hososuckhoe\|PER_DATA\|healthfacilities" crates/nexa-platform/ crates/nexa-sdk/ crates/nexa-tabular/ crates/nexa-batch/` returns 0 matches.
- [ ] `plans/README.md` status row for `017a` updated to `DONE`.

## STOP conditions

Stop and report back (do not improvise) if:
- Drift check shows edits in `crates/hssk-platform/`, `crates/hssk-schema/`, or `crates/hssk-jobs/` that contradict the "Current state" excerpts.
- Any verification command fails twice after a reasonable fix attempt.
- Any external crates.io download is required when running `cargo check --workspace --offline`.
- Any of the 33 cases in `tests/golden/vi_messages_golden.json` fails EN parity in `nexa-platform`.

## Maintenance notes

- Notice that `crates/nexa-platform/tests/auth_tests.rs` is intentionally NOT in `nexa-platform`: HSSK's 2-step `signin_v2` → `check-otp` auth tests migrate with `HsskAuthClient` into `nexa-tool-hssk` in Plan `017b`.
- `GITHUB_REPO` in `crates/nexa-platform/src/updater.rs` stays `"haikbvn/hssk-tools"` until the remote GitHub repository is renamed.
