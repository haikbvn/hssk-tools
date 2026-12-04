# AGENTS.md

Guidance for coding agents working in this repository.

## What this is

A cross-platform (Windows + macOS) native Rust (`v2.0.0`) + GPUI desktop app and CLI that
bulk-pushes health-checkup ("khám sức khoẻ") data from Excel workbooks into the national
health-record system **hososuckhoe.com.vn**, via that site's **internal/undocumented** API using
the operator's own authorized account. Operators are clinic staff, hence the GUI; `hssk-cli` and
`hssk-gui` drive the same `hssk-app` application facade over a 7-crate layered workspace and
embedded SQLite WAL state engine (`hssk.db`).

> The hard safety constraints below (throttling, dry-run default, write-ahead ledger, exact-match)
> are product requirements locked with the project owner — treat them as invariants, not
> implementation details to be optimized away.

## Commands

Rust toolchain is pinned in `rust-toolchain.toml` (`1.100.0`, edition `2024`).

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --workspace

cargo run -p hssk-gui                      # launch the GPUI desktop app
cargo run -p hssk-cli -- --help            # run CLI subcommands
```

CLI subcommands (`crates/hssk-cli/src/main.rs`):

- `hssk login [--username <USER>]` — interactive 2-step `signin_v2` → SMS OTP (`check-otp`) login
- `hssk logout` — clear saved token and cached facility profile
- `hssk modules` — list registered clinical modules and their capabilities
- `hssk template [-o <PATH>] [-m <MAPPING>] [--no-examples] [--no-protect] [--update | --delete] [--module <ID>]`
- `hssk validate -i <INPUT> [-m <MAPPING>] [--delete] [--module <ID>]` — offline mapping & cell validation
- `hssk autofill -i <INPUT> [-o <PATH>] [-m <MAPPING>] [--module <ID>]` — offline fill blank `Mã hồ sơ` cells from `hssk.db` into `<stem>_autofilled.xlsx` (or `-o`)
- `hssk history [--module <ID>] [--limit <N>]` — query batch run history stored in `hssk.db`
- `hssk run -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--reset-ledger] [--retry-pending] [--yes] [--module <ID>]`
- `hssk update -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--yes] [--module <ID>]`
- `hssk delete -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--yes] [--module <ID>]`

Runtime knobs are `Settings` fields (`crates/hssk-platform/src/config.rs`) overridable via
`HSSK_*` env vars or `.env` (e.g. `HSSK_REQUEST_DELAY=2`, `HSSK_DATA_DIR=/tmp/hssk`,
`HSSK_AUTH_HEADER_PROFILE=browser`).

## Architecture

### 7-crate Cargo workspace (`crates/`)

Dependency boundaries are compiler-enforced in Cargo:

- `crates/hssk-platform` — UI-free foundation: `config::Settings` (`db_file()` → `<data_dir>/hssk.db`,
  `module_config_dir(module_id)` → `<config_dir>/modules/<module_id>`), `errors`, `events` (`Msg`,
  `LogEvent`, `MessageCode`, `RowStatus`, `Language`, `render_en`), `http` (`AuthHeaderProfile`),
  `api` (`ApiClient`, `ApiTransport` / `DynTransport`, `DriftTracker`), `auth` (`AuthClient`,
  `TokenStore`, `ProfileData`), `storage` (`StateStore`, `SqliteStore` WAL), `lock::SingleInstanceLock`,
  `ui_settings::UiSettings`, `updater`, `maintenance`, and `support_bundle`.
- `crates/hssk-schema` — module-agnostic schema & Excel engine (`RecordSchema`, `FieldMeta`,
  `MappingConfig`, `excel::{reader, coerce, template, failed_rows, export_writer}`).
- `crates/hssk-jobs` — generic job execution & reporting (`ExecutionMode`, `LiveConfirmation`,
  `BatchOperation`, `BatchRunner`, `ExportJob`, `ExportRunner`, `RunLock`, and `ReportSink`
  implementations: `CsvReportSink`, `XlsxReportSink`, `FailedRowsSink`, `EventLogSink`, `RunMetaSink`).
- `crates/hssk-modules` — pluggable clinical and export modules implementing `ClinicalModule` and
  `ExportModule` (`crates/hssk-modules/src/traits.rs`). Ships `HealthCheckupModule`
  (`id = "health-checkup"`, Create/Delete + Autofill, 153-field `RecordSchema` and 107-column
  4-row official Excel layout in `crates/hssk-modules/src/health_checkup/`, plus shared patient
  search/exact-matching in `crates/hssk-modules/src/patient.rs`).
- `crates/hssk-app` — application facade shared by `hssk-cli` and `hssk-gui` (`ModuleRegistry`,
  `SessionService`, `MappingProfileService`, `ValidationService`, `BatchService`, `AutofillService`,
  `HistoryService`, `ExportPresetService`).
- `crates/hssk-cli` — `clap` CLI driver (`hssk` binary) depending only on `hssk-app` and
  `hssk-platform`.
- `crates/hssk-gui` — native desktop app (`hssk-gui` binary) built with `gpui-kit` (`0.11`),
  depending only on `hssk-app` and `hssk-platform`.

### Embedded SQLite WAL (`crates/hssk-platform/src/storage/`)

`SqliteStore` opens `<data_dir>/hssk.db` with `PRAGMA journal_mode = WAL`,
`PRAGMA synchronous = FULL`, `PRAGMA foreign_keys = ON`, and `PRAGMA busy_timeout = 5000`:

- `ledger_entries` (`PRIMARY KEY (module_id, dedup_key) WITHOUT ROWID`) — module-scoped write-ahead
  dedup ledger (`pending` / `done`) plus `patient_id` / `record_id` index for offline autofill.
- `runs` — queryable batch/export history (`module_id`, `kind`, `dry_run`, timestamps, counts,
  `run_dir`, `has_results_xlsx`, `has_failed_rows_xlsx`).
- `export_presets` — saved column selections (`UNIQUE (module_id, name)`) for `ExportModule`s.

### Module extensibility (`ClinicalModule` / `ExportModule`)

Adding a new clinical module or export module means adding a submodule under
`crates/hssk-modules/src/`, implementing `ClinicalModule` (and/or `ExportModule`) with a
`RecordSchema`, and registering it in `ModuleRegistry::with_builtin_modules()`
(`crates/hssk-app/src/registry.rs`) — without modifying HTTP throttling, SQLite storage,
`BatchRunner`/`ExportRunner`, CLI dispatch, or the GPUI shell.

### Per-row pipeline, autofill & reports

`BatchRunner` (`crates/hssk-jobs/src/runner.rs`) runs `Create`, `Update`, and `Delete` through a
shared lifecycle while holding `RunLock`, writing `<run_dir>` artifacts (`results.csv`,
`results.xlsx`, `failed_rows.xlsx` when rows fail, `events.jsonl`, `run_meta.json`, and
`payloads/` on dry-run) and recording a `RunRecord` in `StateStore`.

Create path (`crates/hssk-modules/src/health_checkup/ops.rs`):

```
reader::read_rows          # Excel -> raw rows, validates mapped columns exist
  -> coerce::coerce_row    # types/dates/VN-decimals -> API values + warnings
  -> StateStore::get_state # skip 'done'; hold/flag 'pending' unless --retry-pending
  -> patient::resolve_patient # search API -> exact patientId + detail/insurances (or create if enabled)
  -> builder + schema      # 9-key checkup DTO + catalogs + ICD-10 + validate_payload
  -> DryRun: write JSON    |   Live: mark_pending -> execute_send -> mark_done
```

- **Delete**: `HealthCheckupDeleteOp` requires a non-blank `medicalRecordId` (`Mã hồ sơ`) and
  deletes only the checkup record (`DELETE_4210_PATH`, keeping the citizen intact; no ledger).
  `HealthCheckupModule` disables `Update` (`supports_update: false`).
- **Offline `Mã hồ sơ` autofill (`crates/hssk-app/src/autofill_service.rs`)**: `AutofillService`
  matches Update/Delete rows against `ledger_entries` via `StateStore::lookup_record_id`, fills only
  blank `Mã hồ sơ` cells, and writes `<stem>_autofilled.xlsx` without mutating the input file.
- **Failed rows (`crates/hssk-schema/src/excel/failed_rows.rs`, `FailedRowsSink`)**: exports failed
  input rows with original columns/values plus a localized `"Lỗi / Ghi chú"` diagnostic column to
  `<run_dir>/failed_rows.xlsx`.

### Safety invariants (do not weaken)

- **Never overload the server.** All API calls traverse `crates/hssk-platform/src/api/client.rs:ApiClient`
  via `DynTransport`: strictly sequential, `request_delay` + `jitter`, exponential backoff on
  429/5xx + transient errors (honoring `Retry-After`), circuit breaker after N consecutive
  failures, and `CancellationToken` awareness during waits.
- **Dry-run is the default.** `ExecutionMode::DryRun` is the default. `ExecutionMode::Live(LiveConfirmation)`
  (`crates/hssk-jobs/src/mode.rs`) has a private constructor field and requires explicit CLI
  `--commit` confirmation or unticking Dry-run **and** confirming `confirm_production` (GUI,
  Cancel-focused by default).
- **Write-ahead dedup ledger.** Before any live `create`, `StateStore::mark_pending` writes
  `pending` under `PRAGMA synchronous = FULL`, and `mark_done` runs only on confirmed API success so
  interrupted sends are flagged rather than silently duplicated.
- **Single-instance & batch locks.** `lock.rs:SingleInstanceLock` prevents concurrent GUI windows;
  `hssk-jobs/src/lock.rs:RunLock` prevents concurrent GUI/CLI batches from racing the ledger.
- **Exact patient matching.** `crates/hssk-modules/src/patient.rs:resolve_patient` refuses ambiguous
  multi-matches unless configured otherwise via `search.multi_match`.

### Payload assembly & response probing

- `crates/hssk-modules/src/health_checkup/{schema.rs, builder.rs}` define the
  153-field `RecordSchema` (`HEALTH_CHECKUP_SCHEMA`, `HEALTH_CHECKUP_OFFICIAL_LAYOUT`), 9-key
  create DTO assembly, and zero-PII `validate_payload` (rejects unknown keys such as typos in
  `mapping.yaml` `defaults` without mutating wire bytes or leaking cell inputs).
- `crates/hssk-platform/src/api/adapters.rs` (`DriftTracker`) contains tolerant response probers
  and emits one-time `MessageCode::LogDrift` warnings on unrecognized non-empty server payloads.

### Auth, TokenStore & `UiSettings`

- **2-step login (`crates/hssk-platform/src/auth/login.rs`)**: `AuthClient::initiate_signin` calls
  `POST /api/v1/resource/authentication/signin_v2` and returns `SigninChallenge` (`masked_phone`);
  `AuthClient::verify_otp` calls `check-otp` with `Credentials` + `OtpCode` (both `Zeroize` on
  drop/error, preserving leading zeros in OTP); `commit_authenticated_session` persists the token
  and hydrates facility profile (`auth/profile.rs`), wrapped by `SessionService` in `hssk-app`.
- **Header profiles**: `AuthHeaderProfile::Native` (default) vs `Browser`
  (`HSSK_AUTH_HEADER_PROFILE=browser`).
- **Token persistence (`crates/hssk-platform/src/auth/token_store.rs`)**: OS keychain
  (`service = "hssk-tools"`, `user = "token"`) with silent fallback to a gitignored `chmod 600`
  file in `secrets_dir()` — secrets never enter SQLite (`hssk.db`).
- **UI settings (`crates/hssk-platform/src/ui_settings.rs`)**: v2 JSON schema persisted in
  `config_dir()/ui-settings.json` (`language`, `last_username`, `terms_accepted`, `last_module_id`,
  `mode`, `last_file`, `recent_files`, `delay`, `limit`, `dry_run`, `check_updates`, `auto_purge`,
  `window`, `splitter_ratio`).

### GPUI desktop shell (`crates/hssk-gui/src/`)

- Entry point (`main.rs`) & app shell (`app/root.rs`): `AppServices` opens `SqliteStore` and
  assembles `hssk-app` services; `AppRootView` manages `TermsView` → `LoginView` /
  `WorkspaceShellView`, app menus (`app/menus.rs`), keyboard shortcuts (`app/actions.rs`), async
  bridge (`app/async_bridge.rs`), and `SingleInstanceLock`.
- **Live language switching**: Vietnamese (`Language::Vi`) is default; switching language in
  `TermsView`, `LoginView`, or `Preferences` updates menus and re-renders active views immediately
  without requiring an app restart (`i18n/{keys.rs, vi.rs, en.rs}`).
- **Theme & assets (`app/theme.rs`, `app/assets.rs`)**: Clinical teal primary palette (`#1F8A86`
  light / `#2CA8A3` dark) layered on GitHub Primer semantic tokens synced live with OS Light/Dark
  appearance; `HsskAssets` embeds `assets/sponsor/momo.png` and `packaging/assets/icon.png` via
  `include_bytes!`.
- **Controllers, Components, Views & Dialogs**:
  - `controllers/{session.rs, updater.rs, batch_job.rs, history.rs}`
  - `components/{nav_rail.rs, stepper.rs, drop_zone.rs, status_badge.rs, error_banner.rs, key_value_grid.rs, empty_state.rs}`
    with grouped `NavRail` (*Hồ sơ lâm sàng* → dynamic `ModuleRegistry` modules; *Công cụ* →
    *Lịch sử chạy* + *Cài đặt*).
  - `views/{terms_view.rs, login_view.rs, workspace_shell.rs, batch_workspace.rs, results_panel.rs, history_view.rs}`:
    Update/Delete toolbar exposes one-click *"Tự điền Mã hồ sơ"* (`AutofillService`); `ResultsPanel`
    caps logs at 5,000 lines (`LOG_MAX_LINES`) and surfaces *"Mở file dòng lỗi"* (`failed_rows.xlsx`)
    when `failed_count > 0`; `HistoryView` (*Lịch sử chạy*) provides filterable SQLite run history
    with instant open buttons (`results.xlsx`, `failed_rows.xlsx`, run folder).
  - `dialogs/{about,confirm_production,guide,legal,preferences,sponsor,support}.rs`.
- **Updater (`crates/hssk-platform/src/updater.rs`)**: Fail-closed GitHub Releases check + HTTPS
  download restricted to GitHub hosts with mandatory SHA-256 verification.

## Packaging & CI

3-target release matrix in [`.github/workflows/build.yml`](.github/workflows/build.yml):

- **Linux lint (`lint`)**: runs `cargo fmt --all -- --check` and
  `cargo clippy --workspace --exclude hssk-gui --locked --all-targets -- -D warnings`.
- **macOS (`macos-arm64`, `macos-intel`)**: runs full `cargo clippy --workspace --locked --all-targets -- -D warnings`,
  `cargo test --workspace --locked`, and release build; `packaging/macos/make_app.sh` assembles and
  ad-hoc signs `dist/HSSK Tools.app` (`Info.plist.in`, `hssk-gui` + `hssk` binaries, `icon.icns`,
  example mappings, `momo.png`), verifies binary arch via `lipo -archs`, and
  `packaging/make_dmg.sh` builds `out/HSSK-Tools-<ver>-<arch>.dmg` (`apple-silicon` / `intel`).
- **Windows (`windows`)**: `crates/hssk-gui/build.rs` embeds `packaging/assets/icon.ico` and
  version metadata via `winresource`; CI runs full `clippy` + `cargo test --workspace --locked`,
  stages `hssk-gui.exe` + `hssk.exe` into `dist\hssk-gui\`, and compiles `packaging/hssk_gui.iss`
  (`AppId={{B9F46FFD-C84B-48CE-B65B-C19E41A88FAD}}`) with `[InstallDelete]` cleaning up legacy
  `v1.x` `_internal\` and `ms-playwright\` directories.

## Notes

- **Permanent Rust integration fixtures**: `tests/golden/vi_messages_golden.json` (33 cases) is a
  permanent test fixture consumed by workspace integration tests.
- Excel files, reports, tokens, `secrets/`, `hssk.db*`, and user `mapping*.yaml` contain PII or
  secrets and are gitignored — never commit them.
- `crates/hssk-platform/src/support_bundle.rs` zips redacted logs (`logs/*.log*`), module
  mappings, and a settings snapshot while excluding `secrets/` (token + profile), `hssk.db`,
  `hssk.db-wal`, `hssk.db-shm`, `payloads/`, and `search_response_*.json`.
- Keep Vietnamese diacritics and exact constant strings in
  `crates/hssk-modules/src/health_checkup/{schema.rs, builder.rs, api.rs, mod.rs}` unchanged.
