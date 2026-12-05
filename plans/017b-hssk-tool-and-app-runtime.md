# Plan 017b: Build `nexa-tool-hssk` and Cross-Tool `nexa-app` Runtime

> **Executor instructions**: Follow this plan step by step. Run every verification command and confirm the expected result before moving to the next step. If anything in the "STOP conditions" section occurs, stop and report — do not improvise. When done, update the status row for `017b` in `plans/README.md` — unless a reviewer dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat b04b468..HEAD -- Cargo.toml crates/hssk-modules crates/hssk-app crates/hssk-platform/src/auth config/health-checkup`
> Confirm Plan `017a` has landed cleanly (`crates/nexa-platform`, `nexa-sdk`, `crates/nexa-tabular`, `crates/nexa-batch` present and passing) and compare the "Current state" excerpts below against disk; on mismatch, treat it as a STOP condition.
>
> **Master architecture**: see [017-nexa-multi-tool-platform.md](017-nexa-multi-tool-platform.md).

## Status

- **Priority**: P1 (blocks `017c`, `017d`, `017e`)
- **Effort**: L
- **Risk**: HIGH (consolidates HSSK auth, context headers, 153-field clinical schema, Vietnamese constants, and SQLite ledger/autofill namespaces; any namespace or wire drift breaks `hososuckhoe.com.vn` parity)
- **Depends on**: `plans/017a-foundation-crates.md`
- **Category**: migration / architecture
- **Planned at**: commit `b04b468`, 2026-12-05

## Why this matters

Currently, HSSK-specific authentication (`signin_v2`/`check-otp`/`ProfileData`), context headers (`health_facility_id`/`role_type`/`doctor_id`/`per_data`), patient matching, catalogs, and clinical services are split across `hssk-platform`, `hssk-modules`, and `hssk-app`. Consolidating all `hososuckhoe.com.vn` logic into `nexa-tool-hssk` and turning `nexa-app` into a lean cross-tool facade (`ToolRegistry`, `HistoryService`, `AppRuntime`) makes HSSK a self-contained plugin and proves via tests that offline utilities and second external portals operate without collisions.

## Decisions already made (do not relitigate)

1. **Copy, do NOT delete, `config/health-checkup/` here:** Copy `config/health-checkup/*` to `config/hssk/health-checkup/*` so `nexa-tool-hssk` embeds `../../../../config/hssk/health-checkup/mapping*.example.yaml` while legacy `hssk-modules` continues compiling until `017e` deletes `config/health-checkup/`.
2. **SQLite ledger namespace alignment (critical):** `HsskBatchService` (`reset_module_ledger`, `has_pending_ledger`, `run_batch_internal`) and `HsskAutofillService` (`autofill_workbook` / `autofill_workbook_online`) **must** pass `&ledger_namespace("hssk", module.id())` (`"hssk:health-checkup"`) to `StateStore` — **never** bare `module.id()`.
3. **Catalog cache namespace:** `HsskBatchService` scopes catalog cache reads/writes with `namespace = "hssk"`.
4. **Mapping resolution paths:** `HsskMappingService` resolves `<explicit>` → `settings.tool_workflow_config_dir("hssk", module_id)` (`<config_dir>/tools/hssk/<module_id>/mapping.yaml`) → workspace `config/hssk/<module_id>/mapping[.example].yaml` → embedded module default.
5. **Re-exports for frontends:** `nexa-tool-hssk/src/lib.rs` re-exports all batch/tabular types needed by `nexa-cli` and `nexa-gui` (`BatchMode`, `BatchOperation`, `Callbacks`, `ExecutionMode`, `LiveConfirmation`, `RowOutcome`, `RowResult`, `RunOutcome`, `RunSummary`, `status_token`, `is_failed_status`, `TemplateMode`, `TemplateOptions`, `MappingConfig`, `DefaultsSpec`, `FieldMeta`, `FieldKind`, `FieldGroup`, `FieldSection`, `RecordSchema`, `OFFICIAL_FACILITY_COLUMN_HEADER`, `FAILED_ROWS_FILENAME`, `ExamTypeOption`, `CATALOG_KEY_EXAM_TYPES`, etc.) so frontends never depend directly on `nexa-batch`, `nexa-tabular`, `rusqlite`, `calamine`, `rust_xlsxwriter`, or `reqwest`.
6. **Wire parity except two intentional rebrands:** Keep exact wire shapes for `signin_v2`, `check-otp`, `send-otp`, `ProfileData` (`Origin`+`Referer` in both `Native` & `Browser` auth requests; `Origin`+`Referer` only in `Browser` API requests; `health_facility_id`, `role_type`, `doctor_id`, `per_data`), patient search/create, 153-field `HEALTH_CHECKUP_SCHEMA`, 9-key create DTO, and `DELETE_4210_PATH`. Only `User-Agent: nexa/<version>` (in `Native` profile) and `----NexaFormBoundary` differ intentionally.
7. **Safe cross-surface `ToolManagementService`:** `nexa-app::ToolManagementService` owns `list_snapshots`, `get_snapshot`, `is_enabled`, `ensure_enabled`, `set_enabled`, `set_pinned`, `can_move_in_sidebar`, `move_in_sidebar`, and `reset_tool` (guarded by `nexa_platform::lock::RunLock::acquire_for_tool` and strictly preserving `ledger_entries`, `runs`, and `mapping*.yaml`).

## Current state

- `crates/hssk-platform/src/auth/{mod.rs, login.rs, profile.rs}`: 2-step `signin_v2` → `check-otp`, `send-otp`, `ProfileData` (`display_name`, `username`, `healthfacilities_id`, `role_type`, `doctor_id`, `per_data_header()`).
- `crates/hssk-platform/src/api/adapters.rs` (`lines 12–213`): `find_patient_list` + `extract_record_id`.
- `crates/hssk-modules/src/`: `catalogs.rs`, `data/vn_admin_2025.tsv`, `patient.rs`, `traits.rs`, `health_checkup/{mod.rs, api.rs, builder.rs, ops.rs, schema.rs}`.
  - `crates/hssk-modules/src/health_checkup/mod.rs:19–22`: `include_str!("../../../../config/health-checkup/mapping*.example.yaml")` (must update to `config/hssk/health-checkup/`).
- `crates/hssk-app/src/`: `registry.rs`, `session.rs`, `mapping_service.rs`, `validation_service.rs`, `batch_service.rs`, `autofill_service.rs`, `export_preset_service.rs`, `history_service.rs`.
  - `crates/hssk-app/src/autofill_service.rs:358, 365, 379, 385` & `batch_service.rs:471, 478, 561`: currently pass `module.id()` to `StateStore`.
  - `crates/hssk-app/src/history_service.rs:9`: imports `FAILED_ROWS_FILENAME` from `hssk_schema` (switch to `nexa_platform::storage::FAILED_ROWS_FILENAME`).
- Exemplar tests: `crates/hssk-platform/tests/auth_tests.rs`, `crates/hssk-modules/tests/{health_checkup_tests.rs, patient_search_tests.rs}`, `crates/hssk-app/tests/{services_tests.rs, batch_e2e_tests.rs}`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Refresh lockfile offline | `cargo check --workspace --offline` | exit 0, updates `Cargo.lock` locally |
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Lint HSSK & App crates | `cargo clippy -p nexa-tool-hssk -p nexa-app --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Test HSSK & App crates | `cargo test -p nexa-tool-hssk -p nexa-app --locked` | exit 0, all tests pass |
| Workspace compile check | `cargo check --workspace --locked` | exit 0 |

## Scope

**In scope** (create or modify only these paths):
- `Cargo.toml` (append `crates/nexa-tool-hssk`, `crates/nexa-app` alongside existing members) and `Cargo.lock`
- `config/hssk/health-checkup/mapping.example.yaml` & `config/hssk/health-checkup/mapping.update.example.yaml` (copied from `config/health-checkup/`)
- `crates/nexa-tool-hssk/**` (create)
- `crates/nexa-app/**` (create)
- `plans/README.md` (status update on completion)

**Out of scope** (do NOT modify or delete):
- `config/health-checkup/*` (must remain until `017e` cutover so `hssk-modules` keeps compiling)
- Any file under `crates/hssk-*`, `crates/nexa-platform`, `crates/nexa-sdk`, `crates/nexa-tabular`, `crates/nexa-batch`
- Vietnamese diacritics and exact API constants in `health_checkup/{schema.rs, builder.rs, api.rs}`

## Git workflow

- Branch: `advisor/017b-hssk-tool-and-app-runtime`
- Conventional commits (e.g. `feat(nexa-tool-hssk,nexa-app): extract HSSK tool crate and cross-tool AppRuntime`).
- Do **not** push or open a PR unless instructed.

## Steps

### Step 1: Copy HSSK example configs and create `crates/nexa-tool-hssk`
1. Copy `config/health-checkup/mapping.example.yaml` and `config/health-checkup/mapping.update.example.yaml` to `config/hssk/health-checkup/`.
2. Append `"crates/nexa-tool-hssk"` and `"crates/nexa-app"` to `Cargo.toml`'s `[workspace].members`.
3. Create `crates/nexa-tool-hssk/Cargo.toml` with workspace deps (`nexa-platform`, `nexa-sdk`, `nexa-tabular`, `nexa-batch`), external deps (`async-trait`, `base64`, `calamine`, `chrono`, `indexmap`, `regex`, `reqwest`, `rust_xlsxwriter`, `serde`, `serde_json`, `thiserror`, `tokio`, `tokio-util`, `tracing`, `zeroize`), and dev-deps (`tempfile`, `wiremock`).
4. Implement `crates/nexa-tool-hssk/src/`:
   - `config.rs`: `HsskConfig` (`NEXA_HSSK_*` env vars + `HttpThrottleConfig::from_env_with_prefix("NEXA_HSSK", &app_settings.default_http)`) and `HsskUiSettings` (`last_username`, `last_module_id`, `mode`, `last_file`, `recent_files`, `splitter_ratio`, `results_split_view`) serializable inside `UiSettings.tool_settings["hssk"]`.
   - `auth/{mod.rs, login.rs, profile.rs}`: `HsskAuthClient` (`signin_v2` → `check-otp` → `send-otp`, `Origin`+`Referer` in both `Native`/`Browser`, redirect disabled) persisting tokens via `ProviderSecretVault::new(&app_settings, secrets, "hssk")` under key `"token"` and `ProfileData` via `save_metadata("profile", ...)` (`<secrets_dir>/hssk/profile.json`).
   - `api/{mod.rs, client.rs, adapters.rs}`: `HsskApiClient` wrapping `ThrottledApiClient` (with `AUTHORIZATION` `Bearer {token}`, `Origin`+`Referer` only in `Browser` profile, `.with_profile(Option<&ProfileData>)` setting `health_facility_id`, `role_type`, `doctor_id`, `per_data`) + `find_patient_list` / `extract_record_id`.
   - `catalogs.rs`, `data/vn_admin_2025.tsv`, `patient.rs`, `traits.rs`: migrated from `hssk-modules/src/`.
   - `health_checkup/{mod.rs, schema.rs, builder.rs, api.rs, ops.rs}`:
     - Update `include_str!` in `health_checkup/mod.rs` to `"../../../../config/hssk/health-checkup/mapping.example.yaml"` and `"../../../../config/hssk/health-checkup/mapping.update.example.yaml"`.
     - Update user guide text (`hssk.db` → `nexa.db`, `HSSK Tools` → `Nexa`) while preserving every clinical instruction, constant, and schema field verbatim.
     - Implement `BatchOperation::tool_id(&self) -> "hssk"` and `workflow_id(&self) -> "health-checkup"` on `HealthCheckupCreateOp` and `HealthCheckupDeleteOp`.
   - `services/{mod.rs, registry.rs, session.rs, mapping.rs, validation.rs, batch.rs, autofill.rs, export_presets.rs}`:
     - `HsskMappingService` uses `settings.tool_workflow_config_dir("hssk", module_id)` and workspace fallback `PathBuf::from("config/hssk")`.
     - `HsskBatchService` uses `&opts.throttle` (`HsskConfig.http` + `--delay` override), namespace `ledger_namespace("hssk", module.id())` for `reset_namespace`/`has_pending`, and catalog cache namespace `"hssk"`.
     - `HsskAutofillService` uses `ledger_namespace("hssk", module.id())` for `lookup_record_id`, `lookup_unique_record_id_by_prefix`, and `HsskApiClient`.
     - `HsskToolRuntime`: wraps `(ToolContext, HsskConfig)` exposing `registry()`, `session_service()`, `mapping_service()`, `batch_service()`, `autofill_service()`, `export_preset_service()`.
   - `tool.rs`: `HsskTool` implementing `nexa_sdk::NexaTool` (`id = "hssk"`, `cli_command = "hssk"`, `ToolCategory::PortalIntegrations`, `ToolIcon::Stethoscope`, `AuthRequirement::Provider { provider_id: "hssk", provider_name: "HSSK (hososuckhoe.com.vn)", supports_offline_work: true }`), plus `auth_status(&self, ctx)` (zero-network read of `ProviderSecretVault("hssk")` `"token"` via `decode_exp` + `token_exp_skew_secs` and optional `"profile"` with `mask(&p.username)` + `display_name`/`healthfacilities_id`) and `clear_session(&self, ctx)` (clearing `"token"` and `"profile"`).
   - `lib.rs`: clean public API + re-exports for `nexa-cli` and `nexa-gui`.

**Verify**: `cargo check -p nexa-tool-hssk --offline` → exit 0.

### Step 2: Implement `crates/nexa-app`
1. Create `crates/nexa-app/Cargo.toml` (`nexa-platform`, `nexa-sdk`, `nexa-tool-hssk`, `indexmap`, `serde`, `serde_json`, `thiserror`; dev-deps `nexa-batch`, `nexa-tabular`, `tempfile`, `tokio`, `tokio-util`, `wiremock`, `zeroize`).
2. Implement `crates/nexa-app/src/`:
   - `registry.rs`: `ToolRegistry` holding `IndexMap<&'static str, Arc<dyn NexaTool>>`, `with_builtin_tools()` registering `HsskTool`, plus `list_by_category(ToolCategory)`.
   - `tool_management.rs`: `MoveDirection::{Up, Down}`, `ToolResetScope` (`cache`, `preferences`, `session` + `default_safe()`, `all()`, `is_empty()`), `ToolResetSummary`, `ManagedToolSnapshot`, and `ToolManagementService`:
     - `list_snapshots(lang)` & `get_snapshot(tool_id, lang)` joining `ToolRegistry`, `tool_preferences`, `auth_status`, `workflows`, `count_catalogs_for_tool`, `count_tool_kv`, `config_dir`, and `output_dir`, ordered deterministically by `(sort_order.unwrap_or(i64::MAX), registration_idx)` per sidebar group.
     - `is_enabled(tool_id)` (defaults `true` when no SQLite row exists) & `ensure_enabled(tool_id)` (`NexaError::UnknownTool` / `NexaError::ToolDisabled`).
     - `set_enabled(tool_id, enabled)` (acquires `RunLock::acquire_for_tool` before disabling; preserves `pinned` and `sort_order`).
     - `set_pinned(tool_id, pinned)` (appends to the end of target group's `sort_order`).
     - `can_move_in_sidebar(tool_id) -> Result<(bool, bool), NexaError>` & `move_in_sidebar(tool_id, dir) -> Result<bool, NexaError>` (reorders enabled peers within `Pinned` or `ToolCategory`, normalizing dense `0..N` `sort_order` via `upsert_tool_preferences_batch`).
     - `reset_tool(tool_id, scope) -> Result<ToolResetSummary, NexaError>` (guards with `RunLock::acquire_for_tool`; clears requested `catalog_cache`, `tool_kv` + `UiSettings.tool_settings[tool_id]` + pin/order, and/or `tool.clear_session(&ctx)`; **never** deletes `ledger_entries`, `runs`, or `mapping*.yaml`).
   - `history_service.rs`: tool-agnostic `HistoryService` over `StateStore::list_runs(&RunFilter)` using `nexa_platform::storage::FAILED_ROWS_FILENAME`.
   - `runtime.rs`: `AppRuntime::open(AppSettings)` and `AppRuntime::with_backends(settings, store, secrets, hssk_config)` assembling `ToolContext`, `ToolRegistry`, `ToolManagementService`, `HistoryService`, and `HsskToolRuntime`, exposing `pub fn tool_manager(&self) -> &ToolManagementService`.
   - `lib.rs`: re-export all `tool_management` types for CLI and GUI.
3. Refresh `Cargo.lock` offline via `cargo check --workspace --offline`.

**Verify**: `cargo check --workspace --offline && cargo clippy -p nexa-tool-hssk -p nexa-app --locked --all-targets -- -D warnings` → exit 0 with 0 warnings.

### Step 3: Migrate HSSK tests and add multi-tool isolation E2E tests
1. Migrate all tests into `crates/nexa-tool-hssk/tests/` (`auth_tests.rs`, `health_checkup_tests.rs`, `patient_search_tests.rs`, `services_tests.rs`, `batch_e2e_tests.rs`), updating `User-Agent` assertions to `nexa/<ver>`, boundary assertions to `NexaFormBoundary`, and verifying `"hssk:health-checkup"` ledger namespace round-trip between `HsskBatchService` and `HsskAutofillService`.
2. Create `crates/nexa-app/tests/multi_tool_tests.rs` testing:
   - `ToolRegistry` registration & category grouping alongside `HistoryService` cross-tool filtering.
   - `HsskTool::auth_status` (`SignedOut` → `Authenticated` with masked identity → `Expired` → `clear_session` back to `SignedOut`) vs offline tool (`ToolAuthStatus::NotRequired`).
   - `ToolManagementService`: default-enabled behavior for newly registered tools, `set_enabled` + `ensure_enabled` (`NexaError::ToolDisabled`), `set_pinned` + `move_in_sidebar(Up/Down)` dense `sort_order` normalization across 3 tools, `RunLock::acquire_for_tool` blocking `set_enabled(false)` and `reset_tool` while a tool lock is held (`NexaError::AlreadyRunning`), and proof that `reset_tool("hssk", ToolResetScope::all())` clears `catalog_cache`, `tool_kv`, `UiSettings.tool_settings["hssk"]`, and session secrets while preserving `ledger_entries` and `runs` untouched.
   - **Mock standalone offline utility** (`AuthRequirement::None`, `ToolCategory::LocalUtilities`, using `NoopTransport` + `BatchRunner` + `tool_kv` + `UiSettings::tool_settings`) running without any HSSK credentials or config.
   - **Mock second external portal tool** (`AuthRequirement::Provider { provider_id: "mock-portal", ... }`, using `ProviderSecretVault("mock-portal")` + `ThrottledApiClient` + `wiremock`), verifying complete secret, SQLite namespace (`ledger_entries`, `catalog_cache`, `runs`), `RunLock`, and `tool_settings` isolation from `hssk`.

**Verify**: `cargo fmt --all -- --check && cargo test -p nexa-tool-hssk -p nexa-app --locked && cargo check --workspace --locked` → exit 0, all tests pass.

## Test plan

- `crates/nexa-tool-hssk/tests/auth_tests.rs` (migrated from `hssk-platform`): 2-step `signin_v2` → `check-otp` → `send-otp`, `ProviderSecretVault("hssk")`, `Native` (`nexa/<ver>`) vs `Browser` header parity (`wiremock`).
- `crates/nexa-tool-hssk/tests/health_checkup_tests.rs` & `patient_search_tests.rs` (migrated from `hssk-modules`): 153-field schema, 107-column template + catalogs, DTO parity, zero-PII `validate_payload`, Column DC mismatch block, exact patient resolution, `DELETE_4210_PATH`.
- `crates/nexa-tool-hssk/tests/services_tests.rs` & `batch_e2e_tests.rs` (migrated from `hssk-app`): `HsskBatchService` create/delete E2E (`wiremock`), `failed_rows.xlsx`, offline + online `HsskAutofillService` matching `"hssk:health-checkup"` ledger entries.
- `crates/nexa-app/tests/multi_tool_tests.rs` (new): multi-tool isolation across `HsskTool` + mock standalone offline utility (`NoopTransport`) + mock second external portal (`wiremock`) sharing one `SqliteStore` and `InMemorySecretStore`, plus `HsskTool::auth_status`/`clear_session` and `ToolManagementService` enable/disable/pin/reorder/lock-guard/non-destructive-reset tests.
- **Verification command**: `cargo test -p nexa-tool-hssk -p nexa-app --locked` → exit 0, 0 failures.

## Done criteria

- [ ] `config/hssk/health-checkup/mapping*.example.yaml` exists and `config/health-checkup/` remains untouched for `hssk-modules`.
- [ ] `Cargo.toml` and `Cargo.lock` include `nexa-tool-hssk` and `nexa-app`.
- [ ] `cargo fmt --all -- --check` exits 0.
- [ ] `cargo clippy -p nexa-tool-hssk -p nexa-app --locked --all-targets -- -D warnings` exits 0.
- [ ] `cargo test -p nexa-tool-hssk -p nexa-app --locked` passes all migrated HSSK parity tests and new multi-tool isolation tests.
- [ ] `cargo check --workspace --locked` exits 0.
- [ ] `plans/README.md` status row for `017b` updated to `DONE`.

## STOP conditions

Stop and report back (do not improvise) if:
- Any wire payload, DTO key, `ProfileData` header (`health_facility_id`, `role_type`, `doctor_id`, `per_data`), or `Origin`/`Referer` test fails parity (other than the two intentional rebrands: `User-Agent: nexa/<ver>` and `----NexaFormBoundary`).
- Offline `HsskAutofillService` fails to find `record_id` created by `HsskBatchService` (check `ledger_namespace("hssk", module.id())`).
- Deleting or moving `config/health-checkup/` is tempted before `017e`.
- Any verification command fails twice.

## Maintenance notes

- Watch carefully in review that `nexa-app` does not gain runtime dependencies on `nexa-tabular`, `nexa-batch`, `calamine`, `rust_xlsxwriter`, or `reqwest` outside `[dev-dependencies]`.
- Future portal tools (e.g., `nexa-tool-bhxh`) should follow `crates/nexa-tool-hssk/`'s `config.rs` + `tool.rs` + `services/` structure.
