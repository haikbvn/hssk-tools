# AGENTS.md

Guidance for coding agents working in this repository.

## What this is

**Nexa** (`v2.0.0`) is a cross-platform (Windows + macOS) native Rust (`1.100.0`, edition `2024`) +
GPUI (`gpui-kit 0.11`) multi-tool desktop application (`nexa-gui`) and CLI (`nexa`). Its 8-crate
compiler-enforced layered workspace and embedded SQLite WAL state engine (`nexa.db`) support:

1. **Standalone offline/local utilities** requiring zero login, portal credentials, or clinical schemas.
2. **External portal integrations**, each owning its own authentication flow, endpoints, headers, and
   provider-scoped secret vault while sharing Nexa's throttled HTTP engine, SQLite WAL store, run
   history, and locking.
3. **HSSK (`nexa-tool-hssk`)**, the first built-in tool, which bulk-pushes health-checkup
   ("khám sức khỏe") data from Excel workbooks into **hososuckhoe.com.vn** via that site's
   **internal/undocumented** API using the operator's own authorized account.

> The 7 hard safety constraints below (throttling, dry-run default, write-ahead ledger, locking,
> exact-match + Column DC guard, zero-PII validation, secret hygiene) are product requirements
> locked with the project owner — treat them as invariants, not implementation details to be
> optimized away.

## Commands

Rust toolchain is pinned in `rust-toolchain.toml` (`1.100.0`, edition `2024`).

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings   # Linux CI subset
cargo clippy --workspace --locked --all-targets -- -D warnings                      # macOS / Windows full lint
cargo test --workspace --locked
cargo build --release --locked --workspace

cargo run -p nexa-gui                      # launch the GPUI desktop app
cargo run -p nexa-cli -- --help            # run CLI subcommands
```

### CLI subcommands (`crates/nexa-cli/src/`)

All tool commands are namespaced under `nexa <tool> <action>`; flat legacy top-level commands
(`run`, `login`, `template`, etc.) are rejected.

**Tool management & cross-tool history** (`crates/nexa-cli/src/main.rs`, `src/tools/manager.rs`):

- `nexa tools` / `nexa tools list [--enabled | --disabled]` — list registered tools, status, pin state, category, and auth status
- `nexa tools info <ID>` — show metadata, capabilities, live non-network auth status, workflows, storage counts, and directories
- `nexa tools enable <ID>` / `nexa tools disable <ID>` — enable or disable a tool in CLI and GUI (persisted in `nexa.db` `tool_preferences`)
- `nexa tools pin <ID> [--unpin]` — pin or unpin a tool in the GUI sidebar
- `nexa tools reset <ID> [--cache] [--preferences] [--session] [--all] [--yes]` — non-destructive reset (default: `--cache --preferences`; clearing `--session` requires interactive confirmation or `--yes`; **never** deletes `ledger_entries`, `runs`, `export_presets`, or user `mapping*.yaml`)
- `nexa history [--tool <ID>] [--workflow <ID>] [--limit <N>]` — query cross-tool batch run history stored in `nexa.db`

**Disabled-tool execution guard**: invoking `nexa <tool> ...` when `<tool>` is disabled exits
non-zero with an actionable hint to run `nexa tools enable <id>`.

**HSSK tool** (`crates/nexa-cli/src/tools/hssk.rs`):

- `nexa hssk login [--username <USER>]` — interactive 2-step `signin_v2` → SMS OTP (`check-otp`) login
- `nexa hssk logout` — clear saved token and cached facility profile from `ProviderSecretVault`
- `nexa hssk modules` — list registered HSSK clinical modules and their capabilities
- `nexa hssk template [-o <PATH>] [-m <MAPPING>] [--no-examples] [--no-protect] [--update | --delete] [--refresh-catalogs] [--offline] [--module <ID>]` — `--update` is reserved for future modules with `supports_update: true` (`health-checkup` sets `supports_update: false` and rejects `update`)
- `nexa hssk validate -i <INPUT> [-m <MAPPING>] [--delete] [--module <ID>]` — offline mapping & cell validation
- `nexa hssk autofill -i <INPUT> [-o <PATH>] [-m <MAPPING>] [--online] [--delay <SECS>] [--module <ID>]` — fill blank `Mã hồ sơ` cells from `nexa.db` (and optionally portal API with `--online`) into `<stem>_autofilled.xlsx` (or `-o`)
- `nexa hssk run -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--reset-ledger] [--retry-pending] [--yes] [--module <ID>]`
- `nexa hssk update -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--yes] [--module <ID>]` — reserved for future modules with `supports_update: true` (`health-checkup` sets `supports_update: false` and rejects `update`)
- `nexa hssk delete -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--yes] [--module <ID>]`

### Runtime configuration & environment variables

Settings are loaded from `.env` (if present) and environment variables:

- **Platform (`AppSettings::from_env` in `crates/nexa-platform/src/config.rs`)**:
  - Directories & retention: `NEXA_DATA_DIR`, `NEXA_CONFIG_DIR`, `NEXA_SECRETS_DIR`, `NEXA_OUTPUT_RETENTION_DAYS` (default `90`)
  - Default HTTP throttling: `NEXA_HTTP_REQUEST_DELAY`, `NEXA_HTTP_JITTER`, `NEXA_HTTP_MAX_RETRIES`, `NEXA_HTTP_BACKOFF_BASE`, `NEXA_HTTP_BACKOFF_CAP`, `NEXA_HTTP_CIRCUIT_BREAKER_THRESHOLD`, `NEXA_HTTP_CONNECT_TIMEOUT`, `NEXA_HTTP_READ_TIMEOUT`
  - App identity & paths (`APP_NAME = "nexa"`, `APP_BUNDLE_ID = "com.haikbvn.nexa"`): `<data_dir>/nexa.db`, `<data_dir>/secrets/<provider_id>/`, `<data_dir>/output/<tool_id>/`, `<data_dir>/logs/nexa.log`, `<data_dir>/nexa-gui.lock`, `<data_dir>/locks/<tool_id>.lock`, `<config_dir>/ui-settings.json`, `<config_dir>/tools/<tool_id>/<workflow_id>/`
- **HSSK (`HsskConfig::from_env` in `crates/nexa-tool-hssk/src/config.rs`)**:
  - Endpoints & auth: `NEXA_HSSK_BASE_URL` (default `https://api.hososuckhoe.com.vn`), `NEXA_HSSK_LOGIN_URL` (default `https://hososuckhoe.com.vn`), `NEXA_HSSK_TOKEN_EXP_SKEW` (default `120`), `NEXA_HSSK_AUTH_HEADER_PROFILE` (`native` default / `browser`)
  - Per-tool HTTP throttle overrides (inheriting `AppSettings.default_http`): `NEXA_HSSK_REQUEST_DELAY`, `NEXA_HSSK_JITTER`, `NEXA_HSSK_MAX_RETRIES`, `NEXA_HSSK_BACKOFF_BASE`, `NEXA_HSSK_BACKOFF_CAP`, `NEXA_HSSK_CIRCUIT_BREAKER_THRESHOLD`, `NEXA_HSSK_CONNECT_TIMEOUT`, `NEXA_HSSK_READ_TIMEOUT`

## Architecture

### 8-crate Cargo workspace (`crates/`)

Dependency boundaries are compiler-enforced in Cargo:

- `crates/nexa-platform` — UI-free, portal-agnostic foundation: `config::AppSettings`, `errors::NexaError`,
  `events` (`Msg`, `LogEvent`, `MessageCode`, `RowStatus`, `Language`, `render_en`), `http`
  (`HttpThrottleConfig`, `HeaderProfile`), `api` (`ThrottledApiClient`, `ApiTransport` /
  `DynTransport`, `DriftTracker`), `secrets` (`SecretStore`, `OsKeyringStore`,
  `ProviderSecretVault`, `Credentials`, `OtpCode`, `TokenData`), `storage` (`StateStore`,
  `SqliteStore` WAL), `lock` (`SingleInstanceLock`, `RunLock`), `logging::RotatingRedactingWriter`,
  `ui_settings::UiSettings`, `updater`, `maintenance`, and `support_bundle`.
- `crates/nexa-sdk` — thin tool plugin SDK (`NexaTool`, `ToolDescriptor`, `ToolCategory`,
  `ToolIcon`, `AuthRequirement`, `ToolCapabilities`, `ToolAuthStatus`, `ToolContext`,
  `WorkflowDescriptor`, `GuideSection`). Depends only on `nexa-platform`.
- `crates/nexa-tabular` — portal-agnostic schema & Excel engine (`RecordSchema`, `FieldMeta`,
  `MappingConfig`, `excel::{reader, coerce, template, failed_rows, export_writer, style}`).
- `crates/nexa-batch` — generic batch & export execution (`ExecutionMode`, `LiveConfirmation`,
  `BatchMode`, `BatchOperation`, `NoopTransport`, `BatchRunner`, `ExportJob`, `ExportRunner`,
  `RunLock` re-export, and `ReportSink` implementations: `CsvReportSink`, `XlsxReportSink`,
  `FailedRowsSink`, `EventLogSink`, `RunMetaSink`).
- `crates/nexa-tool-hssk` — self-contained HSSK (`hososuckhoe.com.vn`) tool plugin implementing
  `NexaTool` (`HsskTool`, `id = "hssk"`). Owns `HsskConfig`, `HsskUiSettings`, `auth`
  (`HsskAuthClient`, `ProfileData`), `api` (`HsskApiClient`, adapters), `catalogs`, `patient`
  (search & exact matching), `traits` (`ClinicalModule`, `ExportModule`), `health_checkup`
  (`HealthCheckupModule`, `id = "health-checkup"`, 153-field `RecordSchema` and 107-column 4-row
  official Excel layout), and `services` (`ModuleRegistry`, `HsskSessionService`,
  `HsskMappingService`, `HsskValidationService`, `HsskBatchService`, `HsskAutofillService`,
  `HsskExportPresetService`, `HsskToolRuntime`).
- `crates/nexa-app` — cross-tool application runtime facade shared by `nexa-cli` and `nexa-gui`
  (`ToolRegistry`, `ToolManagementService`, `HistoryService`, `AppRuntime`).
- `crates/nexa-cli` — `clap` CLI driver (`nexa` binary) dispatching `tools`, `history`, and
  per-tool namespaces (`hssk`).
- `crates/nexa-gui` — native desktop app (`nexa-gui` binary, `gpui-kit 0.11`) organized into
  `src/shell/` (portal-agnostic workspace shell — must **never** import `nexa_tool_hssk`),
  `src/shared/` (reusable components, dialogs, theme, assets, keybindings, async bridge),
  `src/i18n/`, and `src/tools/` (object-safe `GuiToolPlugin` / `GuiToolInstance`, shipping
  `src/tools/hssk/`).

### Embedded SQLite WAL (`crates/nexa-platform/src/storage/sqlite.rs`)

`SqliteStore` opens `<data_dir>/nexa.db` (`PRAGMA user_version = 1`) with `PRAGMA journal_mode = WAL`,
`PRAGMA synchronous = FULL`, `PRAGMA foreign_keys = ON`, and `PRAGMA busy_timeout = 5000`:

- `ledger_entries` (`PRIMARY KEY (namespace, dedup_key) WITHOUT ROWID`) — namespaced write-ahead
  dedup ledger (`pending` / `done`) using `ledger_namespace(tool_id, workflow_id)` (e.g.
  `hssk:health-checkup`), storing `entity_id` and `record_id` for offline autofill.
- `runs` — cross-tool batch/export run history (`tool_id`, `workflow_id`, `kind`, `dry_run`,
  timestamps, row counts, `run_dir`, `has_results_xlsx`, `has_failed_rows_xlsx`).
- `export_presets` (`UNIQUE (namespace, name)`) — saved column selections for export jobs.
- `catalog_cache` (`PRIMARY KEY (namespace, catalog_key) WITHOUT ROWID`) — cached reference catalogs
  (cleared on tool cache reset).
- `tool_kv` (`PRIMARY KEY (tool_id, key) WITHOUT ROWID`) — lightweight per-tool non-secret key-value
  storage (cleared on tool preferences reset).
- `tool_preferences` (`PRIMARY KEY (tool_id) WITHOUT ROWID`) — cross-surface CLI/GUI tool curation
  (`enabled`, `pinned`, `sort_order`, `updated_at`); missing rows default to `enabled = true`,
  `pinned = false`, `sort_order = None`.

### Adding a new tool (`NexaTool` / `ToolRegistry`)

Nexa supports adding both offline utilities and external portal tools without modifying
`nexa-platform`, `nexa-batch`, or `crates/nexa-gui/src/shell/`:

1. **Standalone offline tool** (e.g. Excel/PDF/file utilities):
   - Create `crates/nexa-tool-<name>/` depending on `nexa-platform` and `nexa-sdk` (plus
     `nexa-tabular` / `nexa-batch` with `NoopTransport` if batch-driven).
   - Implement `NexaTool` with `AuthRequirement::None` and `ToolCategory::LocalUtilities` (or
     `DataAndReports`).
   - Persist non-secret settings via `UiSettings::get_tool_settings` / `set_tool_settings` or
     `StateStore::get_kv` / `set_kv`.
2. **External portal tool** (e.g. another health/government registry):
   - Create `crates/nexa-tool-<portal>/` depending on `nexa-platform` and `nexa-sdk` (and
     `nexa-tabular` / `nexa-batch` as needed).
   - Store credentials in `ProviderSecretVault::new(&settings, ctx.secrets.clone(), "<portal>")` —
     never in `nexa.db`.
   - Route all API traffic through `ThrottledApiClient` (marking auth headers sensitive).
   - Declare `AuthRequirement::Provider { provider_id: "<portal>", ... }` and implement
     non-network `auth_status(&ToolContext)` and `clear_session(&ToolContext)`.
3. **Wire into Nexa**:
   - Register the tool in `ToolRegistry::with_builtin_tools()` (`crates/nexa-app/src/registry.rs`).
   - Add a subcommand module under `crates/nexa-cli/src/tools/` guarded by `ensure_tool_enabled`.
   - Implement `GuiToolPlugin` + object-safe `GuiToolInstance` under `crates/nexa-gui/src/tools/<id>/`
     and register it in `AppServices::build_gui_tools()` (`crates/nexa-gui/src/shell/root.rs`).

For additional HSSK-only clinical workflows, implement `ClinicalModule` / `ExportModule` inside
`crates/nexa-tool-hssk/src/` and register it in `nexa_tool_hssk::ModuleRegistry::with_builtin_modules()`.

### Per-row pipeline, autofill & reports

`BatchRunner` (`crates/nexa-batch/src/runner.rs`) runs `Create`, `Update`, and `Delete` through a
shared lifecycle while holding a per-tool `RunLock` (`<data_dir>/locks/<tool_id>.lock`), writing
`<run_dir>` artifacts (`results.csv`, `results.xlsx`, `failed_rows.xlsx` when rows fail,
`events.jsonl`, `run_meta.json`, and `payloads/` on dry-run) and recording a `RunRecord` in `nexa.db`.

HSSK Create path (`crates/nexa-tool-hssk/src/health_checkup/ops.rs`):

```
reader::read_rows          # Excel -> raw rows, validates mapped columns exist + Column DC facility check
  -> coerce::coerce_row    # types/dates/VN-decimals -> API values + warnings
  -> StateStore::get_state # skip 'done'; hold/flag 'pending' unless --retry-pending
  -> patient::resolve_patient # search API -> exact patientId + detail/insurances (or create if enabled)
  -> builder + schema      # 9-key checkup DTO + catalogs + ICD-10 + validate_payload
  -> DryRun: write JSON    |   Live: mark_pending -> execute_send -> mark_done
```

- **Delete**: `HealthCheckupDeleteOp` requires a non-blank `medicalRecordId` (`Mã hồ sơ`) and
  deletes only the checkup record (`DELETE_4210_PATH`, keeping the citizen intact; no ledger).
  `HealthCheckupModule` disables `Update` (`supports_update: false`).
- **Autofill (`crates/nexa-tool-hssk/src/services/autofill.rs`)**: `HsskAutofillService` matches
  Update/Delete rows against `ledger_entries` via `StateStore::lookup_record_id` offline (and
  optionally queries `MEDICAL_RECORDS_GET_ALL_PATH` with `--online` for remaining unmatched rows),
  fills only blank `Mã hồ sơ` cells, and writes `<stem>_autofilled.xlsx` without mutating the input.
- **Failed rows (`crates/nexa-tabular/src/excel/failed_rows.rs`, `FailedRowsSink`)**: exports failed
  input rows with original columns/values plus a localized `"Lỗi / Ghi chú"` diagnostic column to
  `<run_dir>/failed_rows.xlsx`.

### Safety invariants (do not weaken)

1. **Never overload servers.** All portal API calls traverse
   `crates/nexa-platform/src/api/client.rs:ThrottledApiClient` via `DynTransport`: strictly
   sequential (`&mut self`), `request_delay` + `jitter`, exponential backoff on `429`/`5xx` and
   transient errors honoring `Retry-After`, circuit breaker after N consecutive failures, and
   `CancellationToken`-aware waits.
2. **Dry-run is the default.** `ExecutionMode::DryRun` is the default in `nexa-batch`.
   `ExecutionMode::Live(LiveConfirmation)` (`crates/nexa-batch/src/mode.rs`) has a private field
   `LiveConfirmation(())`, constructible only after explicit CLI `--commit` confirmation or the
   Cancel-focused GUI `confirm_production` modal.
3. **Write-ahead dedup ledger.** Before any live `create`, `StateStore::mark_pending` commits
   `pending` under `PRAGMA synchronous = FULL`, and `mark_done` runs only on confirmed API success
   (rejecting HSSK business errors like `code = 10000` even on HTTP 200).
4. **Single-instance & per-tool run locks.** `SingleInstanceLock` (`<data_dir>/nexa-gui.lock`)
   prevents concurrent GUI windows; per-tool `RunLock` (`<data_dir>/locks/<tool_id>.lock`) guards
   batch execution and tool disable/reset across CLI & GUI without blocking unrelated tools.
5. **Exact patient matching & Column DC guard.** `crates/nexa-tool-hssk/src/patient.rs:resolve_patient`
   defaults to `allow_create_patient: false` and refuses ambiguous multi-matches unless configured
   via `search.multi_match`. Column DC (`Mã Cơ sở KCB thực hiện khám*`) rejects mismatched facility
   codes before any API call.
6. **Zero-PII validation & exact Vietnamese constants.** `RecordSchema::validate_payload` rejects
   unknown keys without mutating wire bytes or logging cell PII; `DriftTracker` emits one-time
   `MessageCode::LogDrift` warnings on unrecognized non-empty server payloads. Keep Vietnamese
   constants in `health_checkup` and the 33-case `tests/golden/vi_messages_golden.json` intact.
7. **Secret hygiene.** `Credentials` and `OtpCode` implement `Zeroize` on drop/error (preserving
   leading zeros in OTP). `ProviderSecretVault` (`crates/nexa-platform/src/secrets.rs`) stores
   secrets in the OS keychain (`service = "nexa"`, `user = "<provider_id>:<key>"`) with atomic
   `0o600` file fallback under `<secrets_dir>/<provider_id>/` (`0o700` dir) — secrets **never**
   enter `nexa.db`.

### Auth, `ProviderSecretVault` & `UiSettings`

- **HSSK 2-step login (`crates/nexa-tool-hssk/src/auth/login.rs`)**: `HsskAuthClient` calls
  `POST /api/v1/resource/authentication/signin_v2` → SMS OTP (`check-otp`), persists tokens via
  `ProviderSecretVault` (`hssk:token`), and hydrates facility profile (`hssk/profile.json`),
  wrapped by `HsskSessionService`.
- **Header profiles (`crates/nexa-platform/src/http.rs`)**: `HeaderProfile::Native` (default,
  `User-Agent: nexa/<version>`) vs `HeaderProfile::Browser` (`NEXA_HSSK_AUTH_HEADER_PROFILE=browser`).
- **UI settings (`crates/nexa-platform/src/ui_settings.rs`)**: non-secret JSON persisted in
  `<config_dir>/ui-settings.json` (`language`, `terms_accepted`, `last_tool_id`, `last_workflow_id`,
  `batch_defaults`, `check_updates`, `auto_purge`, `window`, `theme`, `sidebar_collapsed`, `ui_zoom`,
  and `tool_settings: BTreeMap<String, Value>` holding per-tool structs such as `HsskUiSettings`).

### Workspace-first GPUI desktop shell (`crates/nexa-gui/src/`)

- **Startup & shell isolation (`shell/root.rs`, `shell/workspace_shell.rs`)**: `AppServices` opens
  `SqliteStore` (`nexa.db`) and registers `GuiToolPlugin`s; `AppRootView` transitions from first-run
  `TermsView` directly into `WorkspaceShellView` (no mandatory startup login screen). `src/shell/`
  must **never** import `nexa_tool_hssk` or reference `hososuckhoe`.
- **Manage Tools (`shell/tool_manager_view.rs`, shortcut `Cmd+Shift+X` / `Ctrl+Shift+X`)**:
  master–detail view backed by `ToolManagementService` (`nexa.db` `tool_preferences`). Supports
  search/category/status filtering, enable/disable (evicting open tabs/history and unmounting
  disabled `GuiToolInstance`s while falling back to `NavTarget::ToolManager`), pinning into the top
  `Pinned` / `Đã ghim` section of `NavRail`, sidebar reordering, live auth inspection, on-demand
  Sign In / Sign Out, Clear Cache, and a Cancel-focused **Reset Preferences…** dialog.
- **Scoped HSSK UI (`tools/hssk/`)**: lazy-mounted `HsskGuiToolPlugin` with modal
  `HsskLoginDialog` (preserving open tabs/workbooks), `AccountSwitcher`, `BatchWorkspace`,
  `ModuleConfigPanel`, `ConfirmProduction`, and `ResultsPanel` (`LOG_MAX_LINES = 5000`, one-click
  `failed_rows.xlsx` open/load, and offline/online *"Tự điền Mã hồ sơ"*).
- **Shell views, menus, theme & i18n**:
  - Shell views: `shell/{terms_view, workspace_shell, tool_manager_view, history_view, settings_view, guide_view}.rs`
    and `shell/controllers/{history, updater}.rs`.
  - Shared UI: `shared/{actions, assets, async_bridge, theme}.rs`, `shared/components/{nav_rail, tab_strip, pill_tabs, stepper, drop_zone, status_badge, error_banner, key_value_grid, empty_state}.rs`,
    `shared/dialogs/{about, legal, sponsor, support}.rs`.
  - Live VI ↔ EN switching (`i18n/{mod, keys, vi, en}.rs`, Vietnamese default), Light/Dark/System
    theme (`#0F766E` light / `#2DD4BF` dark teal primary), UI zoom (`Cmd/Ctrl` `=`/`+`/`-`/`0`),
    and `NexaAssets` embedding `assets/sponsor/momo.png` and `packaging/assets/icon.png`.
- **Updater (`crates/nexa-platform/src/updater.rs`)**: Fail-closed GitHub Releases check
  (`GITHUB_REPO = "haikbvn/hssk-tools"` until repository rename) + HTTPS download restricted to
  GitHub hosts with mandatory SHA-256 verification.

## Packaging & CI

CI and 3-target release packaging are split across two workflows:

- **CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml))**: triggered on code pushes to `main` (path-filtered), pull requests, `workflow_dispatch`, and a weekly Monday schedule (with PR concurrency cancellation):
  - `lint` (`ubuntu-latest`): `cargo fmt --all -- --check`, case-insensitive shell isolation check, `bash -n` on macOS packaging scripts, non-GUI `cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings`, and `cargo nextest` + doc-tests.
  - `security-audit` (`ubuntu-latest`): `cargo-deny` check (`deny.toml`, also runs on the weekly schedule).
  - `test` (`windows-latest`, `macos-15` `macos-arm64`): full `cargo clippy --workspace --locked --all-targets -- -D warnings` and `cargo nextest run --workspace --locked`.
- **Release ([`.github/workflows/release.yml`](.github/workflows/release.yml))**: triggered on `v*` tag pushes and `workflow_dispatch`:
  - `preflight` (`ubuntu-latest`): verifies `Cargo.toml` `[workspace.package].version` matches `v*` tag, runs `cargo fmt`, shell isolation check, `bash -n`, and `cargo-deny`.
  - `build` (gated on `preflight`):
    - **macOS (`macos-15` `macos-arm64` + `macos-intel`)**: `macos-arm64` runs full `clippy` + `cargo nextest`; `macos-intel` cross-compiles natively for `x86_64-apple-darwin` and executes test binaries under Rosetta 2 via `CARGO_TARGET_X86_64_APPLE_DARWIN_RUNNER`. `packaging/macos/make_app.sh` assembles and ad-hoc signs `dist/Nexa.app` (`Info.plist.in` with `CFBundleIdentifier = com.haikbvn.nexa`, `nexa-gui` + `nexa` binaries, `icon.icns`, full `config/` tree, `momo.png`), verifies binary arch via `lipo -archs`, and `packaging/make_dmg.sh` builds `out/Nexa-<ver>-<arch>.dmg` (`apple-silicon` / `intel`, `--volname "Nexa"`).
    - **Windows (`windows-latest`)**: `crates/nexa-gui/build.rs` embeds `packaging/assets/icon.ico` and Nexa version metadata via `winresource`; runs full `clippy` + `cargo nextest`, stages `nexa-gui.exe` + `nexa.exe` into `dist\nexa-gui\`, and compiles `packaging/nexa_gui.iss` (`AppId={{8C4E9A21-5F3B-4D72-A19E-3E6B0C4F8D12}`) into `out/Nexa-Setup-<ver>.exe`.
  - `publish` (gated on `[preflight, build]`, `v*` tags only): creates the GitHub Release and attaches `.dmg` and `.exe` installers.

## Notes

- **Permanent Rust integration fixture**: `tests/golden/vi_messages_golden.json` (33 cases) is a
  permanent test fixture consumed by workspace integration tests.
- Excel files, reports, tokens, `secrets/`, `*.db`, `*.db-wal`, `*.db-shm`, and user
  `config/**/mapping.yaml` / `config/**/mapping.update.yaml` contain PII or secrets and are
  gitignored — never commit them.
- `crates/nexa-platform/src/support_bundle.rs` zips redacted `snapshot.json`, double-redacted logs
  (`logs/*.log*`), tool YAML configs (`config/...`), and (only when opted in) the newest run's
  `events.jsonl`, while strictly excluding `secrets/`, `nexa.db`, `nexa.db-wal`, `nexa.db-shm`,
  `payloads/`, and `search_response_*.json`.
- Keep Vietnamese diacritics and exact constant strings in
  `crates/nexa-tool-hssk/src/health_checkup/{schema.rs, builder.rs, api.rs, mod.rs}` unchanged.
