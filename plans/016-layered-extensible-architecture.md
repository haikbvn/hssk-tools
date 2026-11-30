# Plan 016: Option 2 — Full Greenfield v2.0 Blueprint (`hssk-tools` v2.0.0)

- **Date:** 2026-11-28
- **Base commit:** `020a73a` (`2.0.0-alpha.1`, Rust `1.100.0` edition `2024`)
- **Target version:** `2.0.0`
- **Status:** `DONE (pending final verification gate)`
- **Supersedes / Folds In:** Early 3-crate `016` draft, `015e` Step 5 (Python retirement), `009` (offline `Mã hồ sơ` auto-fill), `010` (`failed_rows.xlsx`), and Direction B (Run History browser).

## Maintainer Decisions Locked In

1. **No v1.x backward compatibility required in v2.0.** Retires all legacy Python/PySide6/Playwright source files, PyInstaller specs, `QSettings` migration (`plist`/`winreg`), `PythonCompactFormatter`, and legacy CLI aliases (`login_waiting`/`login_captured`). External `hososuckhoe.com.vn` HTTP wire contracts and all clinical safety invariants remain unchanged.
2. **Option 2 (Full Greenfield 7-Crate + SQLite WAL Architecture) approved.** Replaces monolithic `hssk-core` with compiler-enforced crates (`hssk-platform`, `hssk-schema`, `hssk-jobs`, `hssk-modules`, `hssk-app`, `hssk-cli`, `hssk-gui`) and embedded SQLite WAL (`hssk.db`).
3. **New workspace dependencies approved:** `rusqlite = { version = "0.32", features = ["bundled"] }` (compiles SQLite from bundled C source across macOS arm64/x86_64 and Windows MSVC with zero system library dependencies) and `async-trait = "0.1"`. Adding these requires updating `Cargo.lock` with crates.io access outside the sandbox.

---

## 1. Goals & Non-Negotiable Safety Invariants

1. **Compiler-Enforced Layered Workspace (7 Crates):** Cargo enforces dependency boundaries at compile time. Frontends (`hssk-cli`, `hssk-gui`) cannot touch `reqwest`, `rusqlite`, `calamine`, `rust_xlsxwriter`, or `serde-saphyr`; modules (`hssk-modules`) cannot construct HTTP clients or bypass throttling.
2. **True Multi-Feature Extensibility (`ClinicalModule`):** Ships ***"Lịch sử khám bệnh"*** (`medical-history`, Create/Update/Delete) at 100% wire parity on Day 1, while providing clean seams (`RecordSchema`, `BatchOperation`, `ExportJob`/`ExportRunner`, `ModuleRegistry`, grouped `NavRail`) so adding ***"Kết quả khám sức khoẻ"*** (`health-checkup`) or ***"Xuất danh sách hồ sơ sức khoẻ"*** (`record-export`) requires **zero changes** to HTTP throttling, SQLite storage, job runners, CLI dispatch, or the GPUI shell.
3. **Embedded SQLite WAL State Engine (`hssk.db`):** Replaces flat `ledger.jsonl` and filesystem-scanned run history with a single ACID SQLite WAL database (`PRAGMA synchronous = FULL`), enabling:
   - Module-scoped dedup ledger (`PRIMARY KEY (module_id, dedup_key) WITHOUT ROWID`) with zero cross-module collisions.
   - Instant **offline `Mã hồ sơ` autofill** enriching Update/Delete workbooks from past Create runs.
   - Sub-millisecond **Run History** queries across modules, modes, dry/live flags, and dates.
   - Saved **Export Field Presets** for customizable record exports.
4. **Zero-Rework Clinical UX:** Auto-exports `failed_rows.xlsx` alongside every batch report (containing only failed input rows + localized diagnostic error column) and enforces compile-time `ExecutionMode::Live(LiveConfirmation)` live-push gating.

### All 7 Clinical & Security Safety Invariants (Non-Negotiable)

| # | Invariant | Enforcement Mechanism |
|---|---|---|
| 1 | **Never overload server** | All API calls traverse `hssk-platform::api::ApiClient` via `&mut (dyn ApiTransport + Send)`: strictly sequential, `request_delay` + jitter, exponential backoff on 429/5xx + transient errors honoring `Retry-After`, circuit breaker after N consecutive failures, and `CancellationToken` checks during sleeps. |
| 2 | **Dry-run is default** | `ExecutionMode::DryRun` is the default. `ExecutionMode::Live(LiveConfirmation)` has a private constructor field (`LiveConfirmation(())`), constructible only after explicit CLI `--commit` confirmation or GUI Cancel-focused modal confirmation. |
| 3 | **Write-ahead dedup** | Before any live `create`, `StateStore::mark_pending(module_id, dedup_key)` writes `pending` inside a `PRAGMA synchronous = FULL` transaction; `mark_done` runs only on confirmed API success. Interrupted rows remain `pending` and are flagged unless `--retry-pending` is set. |
| 4 | **Single-instance & batch locks** | `hssk-platform::lock::SingleInstanceLock` prevents concurrent GUI windows; `hssk-jobs::lock::RunLock` prevents concurrent GUI/CLI batches from racing the ledger. |
| 5 | **Exact patient matching** | `medical_history::api` patient resolution refuses ambiguous multi-matches unless explicitly overridden via `search.multi_match`. |
| 6 | **Zero-PII payload validation & VN strings** | `RecordSchema::validate_payload` rejects unknown keys (e.g. YAML typos) without mutating wire bytes or logging cell PII. All Vietnamese diacritics and constants in `medical_history::templates` remain exact. |
| 7 | **Secret hygiene** | Credentials & OTP codes `Zeroize` on drop/error. Tokens and facility profiles stay in OS Keychain / `0o600` files in `secrets_dir()` — **never in SQLite**. `support_bundle` redacts logs and excludes both `secrets/` and `hssk.db` (since `ledger_entries.dedup_key` may contain `CCCD`/`BHYT`). |

---

## 2. 7-Crate Workspace Topology & Compile-Time Dependency Matrix

```mermaid
flowchart TD
    GUI["hssk-gui<br/>(GPUI 0.11 desktop shell)"]
    CLI["hssk-cli<br/>(clap CLI binary)"]
    APP["hssk-app<br/>(ModuleRegistry, Services, Facade)"]
    MOD["hssk-modules<br/>(ClinicalModule: medical-history,<br/>seams for health-checkup & export)"]
    JOBS["hssk-jobs<br/>(BatchRunner, ExportRunner,<br/>ReportSinks, ExecutionMode, RunLock)"]
    SCH["hssk-schema<br/>(RecordSchema, FieldMeta,<br/>Mapping, Excel Reader/Writer/Coerce)"]
    PLT["hssk-platform<br/>(Settings, SQLite WAL, HTTP/ApiClient,<br/>Auth, Keychain, Events, Errors, Updater)"]

    GUI --> APP
    GUI --> PLT
    CLI --> APP
    CLI --> PLT

    APP --> MOD
    APP --> JOBS
    APP --> SCH
    APP --> PLT

    MOD --> JOBS
    MOD --> SCH
    MOD --> PLT

    JOBS --> SCH
    JOBS --> PLT

    SCH --> PLT
```

### Compile-Time Dependency Rules

| Crate | Allowed Internal Workspace Deps | Explicitly Forbidden Crates / Modules |
|---|---|---|
| `hssk-platform` | *(none)* | `calamine`, `rust_xlsxwriter`, `serde-saphyr`, `gpui`, `clap`, domain payload models |
| `hssk-schema` | `hssk-platform` | `reqwest`, `rusqlite`, `gpui`, `clap`, HTTP endpoint paths |
| `hssk-jobs` | `hssk-platform`, `hssk-schema` | concrete modules (`medical-history`), `gpui`, `clap` |
| `hssk-modules` | `hssk-platform`, `hssk-schema`, `hssk-jobs` | `gpui`, `clap`, direct `reqwest::Client` construction |
| `hssk-app` | `hssk-platform`, `hssk-schema`, `hssk-jobs`, `hssk-modules` | `gpui`, `clap` |
| `hssk-cli` | `hssk-app`, `hssk-platform` (types/errors/renderers) | `hssk-modules` internals, `rusqlite`, `calamine`, `rust_xlsxwriter`, `reqwest` |
| `hssk-gui` | `hssk-app`, `hssk-platform` (types/settings/events) | `chrono`, `csv`, `indexmap`, `serde-saphyr`, `rusqlite`, `calamine`, `rust_xlsxwriter`, `reqwest` |

> Putting `events` (`Msg`, `LogEvent`, `MessageCode`, `RowStatus`, `Language`) and `errors` (`HsskError`, `AuthError`, `StorageError`, `MappingResolveError`) in `hssk-platform` prevents circular dependencies across `hssk-schema`, `hssk-jobs`, `hssk-modules`, and `hssk-app`.

---

## 3. Embedded SQLite WAL Schema (`hssk-platform::storage`)

Database location: `<data_dir>/hssk.db` (configurable via `Settings::db_file()`). Unit and integration tests use `SqliteStore::open_in_memory()`.

```sql
-- Applied unconditionally on every connection open:
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;   -- Matches fsync write-ahead durability of v1 ledger.jsonl
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

-- Schema versioning tracked via PRAGMA user_version (v1 on initial release)

-- 1. Module-scoped write-ahead dedup ledger + offline autofill index
CREATE TABLE IF NOT EXISTS ledger_entries (
    module_id   TEXT NOT NULL,
    dedup_key   TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('pending', 'done')),
    patient_id  TEXT,
    record_id   TEXT,
    updated_at  REAL NOT NULL,
    PRIMARY KEY (module_id, dedup_key)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_ledger_module_state
    ON ledger_entries (module_id, state);

-- 2. Sub-millisecond queryable run history across all modules & exports
CREATE TABLE IF NOT EXISTS runs (
    id                   TEXT PRIMARY KEY,
    module_id            TEXT NOT NULL,
    kind                 TEXT NOT NULL, -- 'create' | 'update' | 'delete' | 'export'
    dry_run              INTEGER NOT NULL CHECK (dry_run IN (0, 1)),
    started_at           TEXT NOT NULL,
    finished_at          TEXT,
    duration_ms          INTEGER NOT NULL DEFAULT 0,
    total_rows           INTEGER NOT NULL DEFAULT 0,
    ok_count             INTEGER NOT NULL DEFAULT 0,
    failed_count         INTEGER NOT NULL DEFAULT 0,
    skipped_count        INTEGER NOT NULL DEFAULT 0,
    aborted              INTEGER NOT NULL DEFAULT 0,
    abort_reason         TEXT NOT NULL DEFAULT '',
    run_dir              TEXT NOT NULL,
    has_results_xlsx     INTEGER NOT NULL DEFAULT 0,
    has_failed_rows_xlsx INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_runs_started_at
    ON runs (started_at DESC);
CREATE INDEX IF NOT EXISTS idx_runs_module_kind
    ON runs (module_id, kind, started_at DESC);

-- 3. Saved column presets for Record Export modules
CREATE TABLE IF NOT EXISTS export_presets (
    id          TEXT PRIMARY KEY,
    module_id   TEXT NOT NULL,
    name        TEXT NOT NULL,
    fields_json TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    UNIQUE (module_id, name)
);
```

### `StateStore` Trait Contract (`hssk-platform::storage::mod`)
- **Ledger ops:** `get_state(module_id, dedup_key)`, `has_pending(module_id)`, `mark_pending(module_id, dedup_key, now_secs)`, `mark_done(module_id, dedup_key, patient_id, record_id, now_secs)`, `lookup_record_id(module_id, dedup_key)`, `reset_module(module_id)`.
- **History ops:** `record_run(&RunRecord)`, `list_runs(&RunFilter)` (filter by `module_id`, `kind`, `dry_run`, `limit`, `offset`).
- **Export preset ops:** `list_presets(module_id)`, `save_preset(&ExportPreset)`, `delete_preset(id)`.
- **Privacy rule:** Secrets (`token`, `profile`) NEVER enter SQLite; `support_bundle.rs` excludes `secrets/` and `hssk.db`.

---

## 4. Exact Rust Trait & Type Contracts

### 4.1 Transport & HTTP Wire Parity (`hssk-platform::api::transport`, `hssk-platform::http`)

Explicitly avoids Rust's `&mut dyn Trait` non-`Send` pitfall across `.await` points:

```rust
pub type DynTransport<'a> = &'a mut (dyn ApiTransport + Send);

#[async_trait::async_trait]
pub trait ApiTransport: Send {
    async fn get_json(&mut self, path: &str, query: &[(&str, String)]) -> Result<Value, HsskError>;
    async fn post_json(&mut self, path: &str, body: &Value) -> Result<Value, HsskError>;
    async fn put_json(&mut self, path: &str, body: &Value) -> Result<Value, HsskError>;
    async fn delete_json(&mut self, path: &str) -> Result<Value, HsskError>;
    fn is_cancelled(&self) -> bool;
}
```

Wire parity details in `hssk-platform::http` (must match v2-alpha behavior byte-for-byte):
- `AuthClient` sends `Origin` + `Referer` headers in **both** `AuthHeaderProfile::Native` and `AuthHeaderProfile::Browser`.
- `ApiClient` sends `Origin` + `Referer` headers **only** in `AuthHeaderProfile::Browser`.
- `ApiClient::new` validates `HeaderValue::from_str(&format!("Bearer {token}"))` upfront before opening any batch.
- `parse_retry_after_secs(headers)` converts to whole seconds via `.map(|s| s.ceil() as u64)` for `AuthError::RateLimited`.

### 4.2 Unified Field Metadata (`hssk-schema::schema`)

Single source of truth shared by Create/Update payload validation, Excel template generation, soft-range coercion, and future Export field selection:

```rust
pub enum FieldSection { RecordInfo, PatientDetail, Identifier }
pub enum FieldGroup { PatientId, VisitInfo, Vitals, OrganSystems, Diagnosis, Costs }
pub enum FieldKind { String, Integer, Float, Date, Money, Boolean }
pub enum ExportSource { ListSummary, RequiresDetailFetch }

pub enum FieldDefault {
    None,
    ZeroInt,
    ZeroFloat,
    NormalText, // "Bình thường"
    Fixed(&'static str),
}

pub struct FieldMeta {
    pub id: &'static str,           // e.g. "patientDetail.pulse"
    pub api_path: &'static str,     // wire JSON key inside its section
    pub section: FieldSection,
    pub group: FieldGroup,
    pub kind: FieldKind,
    pub default_value: FieldDefault,
    pub is_desc: bool,              // true for the 20 *Desc organ-system fields
    pub is_money: bool,
    pub soft_range: Option<(f64, f64)>,
    pub export_source: ExportSource,
    pub label_vi: &'static str,
    pub label_en: &'static str,
    pub hint_vi: &'static str,
    pub range_label_vi: &'static str,
    pub examples: [ExampleVal; 2],
}

pub trait RecordSchema: Send + Sync {
    fn module_id(&self) -> &'static str;
    fn fields(&self) -> &'static [FieldMeta];
    fn record_info_targets(&self) -> HashSet<&'static str>;
    fn patient_detail_targets(&self) -> HashSet<&'static str>;
    fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta>;
    fn validate_payload(&self, payload: &Value) -> Result<(), HsskError>;
}
```

> [!WARNING]
> **Critical schema detail (`treatmentDirection`):** `patientDetail.treatmentDirection` has `is_desc == false` (it is NOT one of the 20 `*Desc` fields), yet it **must** use `default_value: FieldDefault::NormalText` (`"Bình thường"`) and `NORMAL` template examples. Preserve this explicitly in `medical_history::schema`.

### 4.3 Type-Safe Execution Gate & Generic Job Runner (`hssk-jobs`)

```rust
/// Private-field proof that the user explicitly confirmed live writes
/// (via CLI `--commit` + confirmation prompt, or GUI Cancel-focused modal).
#[derive(Debug, Clone)]
pub struct LiveConfirmation(());

impl LiveConfirmation {
    pub fn from_cli_commit_confirmed() -> Self { Self(()) }
    pub fn from_gui_modal_confirmed() -> Self { Self(()) }
}

#[derive(Debug, Clone)]
pub enum ExecutionMode {
    DryRun,
    Live(LiveConfirmation),
}
```

- **`BatchOperation` trait (`hssk-jobs::operation`)**: `module_id() -> &'static str`, `mode() -> BatchMode`, `uses_ledger() -> bool`, `dedup_key(&self, row: &RawRow) -> String`, `async fn prepare_row(&mut self, row: &CoercedRow, transport: DynTransport<'_>) -> Result<PreparedRow, HsskError>`, `async fn execute_send(&mut self, prepared: &PreparedRow, transport: DynTransport<'_>) -> Result<SendOutcome, HsskError>`.
- **`BatchRunner` (`hssk-jobs::runner`)**: acquires `RunLock`, enforces `limit`, checks cancellation, runs `StateStore` write-ahead (`pending` → `execute_send` → `done`) for ledger-backed ops, writes `<run_dir>/payloads/*.json` on `ExecutionMode::DryRun`, fans out to `ReportSink` implementations (`CsvReportSink`, `XlsxReportSink`, `FailedRowsSink`, `EventLogSink`, `RunMetaSink`), and inserts a `RunRecord` into `StateStore`.
- **`ReportContext<'a>` (`hssk-jobs::report`)**: carries `module_id`, `mode`, `dry_run`, `run_id`, `run_dir`, `started_at`, `duration_ms`, `summary`, `results`, `raw_rows` (needed by `FailedRowsSink` to emit `failed_rows.xlsx`), and `mapping`.
- **`ExportJob`, `ExportRunner`, `ExportEta` (`hssk-jobs::export_runner`)**: generic throttled paginated reader + optional detail fetcher (guided by `ExportSource::RequiresDetailFetch`) + ETA estimator + streaming `.xlsx`/`.csv` writer via `hssk-schema::excel::export_writer`. Zero API calls are issued unless a concrete `ExportModule` is invoked.

### 4.4 Clinical Module Contract (`hssk-modules`)

```rust
pub enum NavGroup {
    ClinicalWorkflow,
    Tools,
}

pub struct ModuleCapabilities {
    pub supports_create: bool,
    pub supports_update: bool,
    pub supports_delete: bool,
    pub supports_export: bool,
    pub supports_autofill: bool,
}

pub trait ClinicalModule: Send + Sync {
    fn id(&self) -> &'static str;                 // e.g. "medical-history"
    fn nav_group(&self) -> NavGroup;
    fn display_name(&self, lang: Language) -> &'static str;
    fn description(&self, lang: Language) -> &'static str;
    fn capabilities(&self) -> ModuleCapabilities;
    fn schema(&self) -> &dyn RecordSchema;
    fn default_mapping_yaml(&self) -> &'static str;
    fn default_update_overlay_yaml(&self) -> &'static str;
    fn make_batch_op(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
    ) -> Result<Box<dyn BatchOperation>, HsskError>;
}
```

- **`MedicalHistoryModule`** (`id = "medical-history"`): full Create, Update, Delete parity over `hososuckhoe.com.vn` endpoints, 75-field `RecordSchema`, exact Vietnamese templates, and `config/mapping.example.yaml` / `config/mapping.update.example.yaml`.
- **Future plug-in recipe (e.g. `health-checkup` or `record-export`):** create `crates/hssk-modules/src/<module>/`, implement `ClinicalModule` (and/or `ExportModule`), register 1 line in `ModuleRegistry::with_builtin_modules()`.

### 4.5 Application Facade (`hssk-app`)

Services consumed by both `hssk-cli` and `hssk-gui`:
- `ModuleRegistry`: holds registered `Arc<dyn ClinicalModule>` instances + lookup by ID.
- `SessionService`: 2-step `signin_v2` → `check-otp` login, profile hydration, logout, session restore, live-push facility readiness check.
- `MappingProfileService`: per-module active mapping YAML resolution (`module_config_dir(id)` + fallback to workspace `config/` + module default `include_str!`), localized `MappingResolveError` (mapped via `i18n` in GUI and English renderer in CLI).
- `ValidationService`: offline mapping + cell validation + coercion summary.
- `BatchService`: coordinates `MappingProfileService`, `BatchRunner`, `StateStore`, and `ApiClient`.
- `AutofillService`: offline matches Update/Delete Excel rows against SQLite `ledger_entries` by `dedup_key`, fills empty `Mã hồ sơ` (`medicalRecordId`) cells, and outputs an enriched copy `<stem>_autofilled.xlsx` (never mutating the user's input workbook in place).
- `HistoryService`: queries `StateStore::list_runs`, resolves output artifacts (`results.xlsx`, `failed_rows.xlsx`, `run_dir`).
- `ExportPresetService`: CRUD wrapper over `StateStore` `export_presets`.

---

## 5. Component-by-Component Change Map

### A. Legacy Python Retirement, Workspace `Cargo.toml` & CI
- **[DELETE] Transitional v1 Python & PyInstaller tree:**
  - `src/` (`src/hssk/`, `src/hssk_gui/`)
  - `tests/test_*.py`, `tests/conftest.py`, `scripts/gui_smoke.py`
  - `pyproject.toml`, `constraints.txt`
  - `packaging/hssk_gui.spec`, `packaging/launch.py`, `packaging/runtime_hook_playwright.py`
- **[KEEP permanently]:**
  - `tests/golden/vi_messages_golden.json` — prune the 2 retired Playwright messages (`login_waiting`, `login_captured`), reducing `35` → `33` cases.
  - `tests/fixtures/parity/` — payload/template/mapping parity fixtures.
  - `packaging/macos/make_app.sh` and `packaging/hssk_gui.iss` — **no changes needed** (they consume only `hssk-gui` and `hssk` binaries + `config/` + `assets/`).
- **[MODIFY] `Cargo.toml`:**
  - `workspace.members = ["crates/hssk-platform", "crates/hssk-schema", "crates/hssk-jobs", "crates/hssk-modules", "crates/hssk-app", "crates/hssk-cli", "crates/hssk-gui"]`
  - Bump workspace version to `2.0.0`.
  - Add `rusqlite = { version = "0.32", features = ["bundled"] }`, `async-trait = "0.1"`.
  - Drop `plist` and `winreg` (no longer needed without `QSettings` migration).
- **[MODIFY] `.github/workflows/build.yml`:**
  - Remove `lint-python` job and Python `pull_request.paths` (`src/**`, `pyproject.toml`, `constraints.txt`).
  - Update Ubuntu `lint` job clippy command to `cargo clippy --workspace --exclude hssk-gui --all-targets -- -D warnings` (macOS & Windows runners keep full `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace --locked`).

### B. `crates/hssk-platform` (Foundation — `[NEW]`, replaces core infra from `hssk-core`)
- `Cargo.toml`, `src/lib.rs`
- `src/config.rs`: module-agnostic `Settings` (`data_dir`, `config_dir`, `secrets_dir`, `token_file`, `profile_file`, `db_file`, `output_dir`, `logs_dir`, `ui_settings_file`, `gui_lock_file`, `run_lock_file`, parameterized `module_config_dir(module_id)`). Removes embedded medical-history YAML and singleton `ledger_file()` / `mapping_file()`.
- `src/errors.rs`: `AuthError`, `StorageError`, `MappingResolveError`, `HsskError`.
- `src/events.rs`: `Msg`, `LogEvent`, `MessageCode`, `RowStatus`, `Language`, `render_en` (prunes `LoginWaiting` and `LoginTokenCaptured`).
- `src/http.rs`: shared HTTP client builder, header profiles (`Native` vs `Browser`), and `parse_retry_after_secs`.
- `src/api/{client.rs, transport.rs, adapters.rs}`: sequential throttled `ApiClient`, `DynTransport<'a>`, tolerant response probing + one-time `LOG_DRIFT`.
- `src/auth/{login.rs, profile.rs, token_store.rs}`: `signin_v2` → `check-otp`, `Zeroize`, Keychain / `0o600` secret file.
- `src/storage/{mod.rs, sqlite.rs}`: `StateStore` trait + `SqliteStore` WAL implementation (`open`, `open_in_memory`, schema migration `user_version = 1`).
- `src/lock.rs`: `SingleInstanceLock`.
- `src/ui_settings.rs`: clean v2 `UiSettings` JSON schema (drops `QSettings` `plist`/`winreg` migration, adds `last_module_id`).
- `src/updater.rs`, `src/maintenance.rs`, `src/support_bundle.rs` (excluding `secrets/` and `hssk.db`).

### C. `crates/hssk-schema` (`[NEW]`)
- `Cargo.toml`, `src/lib.rs`
- `src/schema.rs`: `RecordSchema`, `FieldMeta`, `FieldSection`, `FieldGroup`, `FieldKind`, `FieldDefault`, `ExportSource`, `ExampleVal`.
- `src/mapping.rs`: `MappingConfig`, overlay filtering, YAML loading & validation parameterized by `&dyn RecordSchema` + module default YAML.
- `src/excel/{reader.rs, coerce.rs, template.rs, failed_rows.rs, export_writer.rs}`:
  - `template.rs` builds Excel templates dynamically from `&dyn RecordSchema`.
  - `failed_rows.rs` builds `<run_dir>/failed_rows.xlsx` preserving original columns + values + styled `"Lỗi / Ghi chú"` diagnostic column.
  - `export_writer.rs` streams selected fields into `.xlsx` / `.csv`.

### D. `crates/hssk-jobs` (`[NEW]`)
- `Cargo.toml`, `src/lib.rs`
- `src/mode.rs`: `ExecutionMode`, `LiveConfirmation`.
- `src/operation.rs`: `BatchOperation`, `BatchMode`, `PreparedRow`, `SendOutcome`.
- `src/runner.rs`: `BatchRunner`, `RunOptions`, `Callbacks`.
- `src/export_runner.rs`: `ExportJob`, `ExportRunner`, `ExportEta`.
- `src/report.rs`: `ReportContext<'a>`, `ReportSink`, `CsvReportSink`, `XlsxReportSink`, `FailedRowsSink`, `EventLogSink`, `RunMetaSink` (drops `PythonCompactFormatter`).
- `src/lock.rs`: `RunLock`.

### E. `crates/hssk-modules` (`[NEW]`)
- `Cargo.toml`, `src/lib.rs`, `src/traits.rs` (`ClinicalModule`, `ExportModule`, `ModuleCapabilities`, `NavGroup`).
- `src/medical_history/{mod.rs, schema.rs, templates.rs, builder.rs, update_builder.rs, api.rs, ops.rs}` — migrates the 75-field schema, exact constants, patient search/record detail/create/update/delete calls, and payload builders cleanly from legacy `hssk-core`.

### F. `crates/hssk-app` (`[NEW]`)
- `Cargo.toml`, `src/lib.rs`
- `src/registry.rs`, `src/session.rs`, `src/mapping_service.rs`, `src/validation_service.rs`, `src/batch_service.rs`, `src/autofill_service.rs`, `src/history_service.rs`, `src/export_preset_service.rs`.

### G. Remove Legacy `crates/hssk-core` (`[DELETE]`)
- Delete `crates/hssk-core/` once all unit/integration/parity tests (`core_contracts_tests`, `offline_parity_tests`, `pipeline_and_ops_tests`) are cleanly migrated and passing in `hssk-platform`, `hssk-schema`, `hssk-jobs`, `hssk-modules`, and `hssk-app`.

### H. `crates/hssk-cli` (`[MODIFY]`)
- `Cargo.toml`: depend only on `hssk-app` + `hssk-platform` + `clap` + `tokio` + `rpassword` + `ctrlc`.
- `src/main.rs`:
  - Add `--module <id>` (default `medical-history`).
  - Keep `login`, `logout`, `template`, `validate`, `run`, `update`, `delete` (using `ExecutionMode::Live(LiveConfirmation::from_cli_commit_confirmed())` when confirmed).
  - Add `modules` (list registered modules & capabilities), `autofill -i <INPUT> [-o <OUT>] [-m <MAPPING>]`, and `history [--module <id>] [--limit <N>]`.

### I. `crates/hssk-gui` (`[MODIFY]`)
- `Cargo.toml`: depend on `hssk-app` + `hssk-platform`; remove `chrono`, `csv`, `indexmap`, `serde-saphyr`.
- Modular directory refactor under `crates/hssk-gui/src/`:
  - `app/{root.rs, menus.rs, actions.rs, async_bridge.rs, theme.rs, assets.rs}` — implement both `spawn_tokio_once` (`Context<V>`) and `spawn_tokio_once_in` (`Window` + `Context<V>`).
  - `controllers/{session.rs, updater.rs, batch_job.rs, history.rs}` — GPUI `Entity<T>` controllers; `WorkspaceShellView` observes `batch_view` via `cx.observe(&batch_view, |_, _, cx| cx.notify())` for live header badge & stepper updates.
  - `components/{nav_rail.rs, stepper.rs, drop_zone.rs, status_badge.rs, error_banner.rs, key_value_grid.rs, empty_state.rs}` — grouped `NavRail` (**Hồ sơ lâm sàng** → *Lịch sử khám bệnh* + dynamic module list; **Công cụ** → *Lịch sử chạy* + *Cài đặt*). Use **only** verified `gpui-kit 0.11` `IconName` variants already proven in this repo (`FileSpreadsheet`, `FileText`, `FolderOpen`, `Settings`, `RefreshCw`, `Trash`, `Download`, `Play`, `Square`, `TriangleAlert`, `Check`, `Copy`, `ExternalLink`, `Globe`, `Heart`, `Info`, `BookOpen`, `Building2`, `User`, `CircleAlert`, `CircleCheck`, `Close`, `ArrowLeft`, `ArrowRight`, `RotateCcw`).
  - `views/{terms_view.rs, login_view.rs, workspace_shell.rs, batch_workspace.rs, results_panel.rs, history_view.rs}`:
    - Update/Delete toolbar adds one-click ***"Tự điền Mã hồ sơ"*** calling `AutofillService`.
    - Results summary shows ***"Mở file dòng lỗi"*** (`failed_rows.xlsx`) whenever `failed_count > 0`.
    - *Lịch sử chạy* (`history_view.rs`) renders filterable SQLite run history with instant open links (`results.xlsx`, `failed_rows.xlsx`, run folder).
    - Live push uses `ExecutionMode::Live(LiveConfirmation::from_gui_modal_confirmed())` strictly inside the Cancel-focused confirmation dialog handler.
  - `dialogs/{about.rs, confirm_production.rs, guide.rs, legal.rs, preferences.rs, sponsor.rs, support.rs}`.
  - `i18n/{mod.rs, keys.rs, vi.rs, en.rs}`:
    - Remove `#![allow(dead_code)]`.
    - Prune the 9 dead `TextKey` variants (`StepperPickFile`, `StepperValidate`, `StepperRun`, `GroupResults`, `DropOverlayHint`, `MsgPurgeNone`, `MsgPurgeDone`, `MsgAutoPurgeDone`, `DlgTemplateCreated`).
    - Wire the 4 translated keys (`TipDelay`, `TipLimit`, `GrpRecordDefaults`, `TipFacilityLocked`) into their respective UI components/dialogs.
    - Add `ALL_TEXT_KEYS` exhaustiveness test verifying every key compiles and returns non-empty strings in both `Language::Vi` and `Language::En`.

### J. Docs & Plans (`[MODIFY]`)
- Update `AGENTS.md` to document the 7-crate workspace, SQLite WAL `hssk.db`, CLI subcommands (`modules`, `autofill`, `history`), and removal of the transitional Python layout.
- Keep `plans/016-layered-extensible-architecture.md` and `plans/README.md` status current as waves complete.

---

## 6. `/swarm` 3-Wave Parallel Execution Plan (Zero File Collisions)

Workers use `workspace:"share"` (isolated working copies per author) and verifiers use `workspace:"inherit"`, coordinated via `swarm_pane` + `monitor`:

```mermaid
flowchart LR
    subgraph W1["Wave 1: Foundation (Parallel)"]
        A1["repo-cleanup<br/>(Retire Python, CI, Cargo.toml)"]
        A2["crate-platform<br/>(hssk-platform + SQLite WAL)"]
        A3["crate-schema<br/>(hssk-schema + failed_rows)"]
    end
    V1["wave1-verifier<br/>(fmt + clippy + unit tests)"]

    subgraph W2["Wave 2: Engine & Domain"]
        B1["crate-jobs<br/>(hssk-jobs + ExportRunner)"]
        B2["crate-modules<br/>(hssk-modules: medical-history)"]
        B3["crate-app<br/>(hssk-app facade + services)"]
    end
    V2["wave2-verifier<br/>(parity + wiremock + SQLite tests)"]

    subgraph W3["Wave 3: Frontends & Docs"]
        C1["crate-cli<br/>(hssk-cli)"]
        C2["crate-gui-core<br/>(app/, controllers/, components/, i18n/)"]
        C3["crate-gui-views<br/>(views/, dialogs/, AGENTS.md, plans/)"]
    end
    V3["final-verifier<br/>(full workspace build, tests, .app smoke)"]

    A1 & A2 & A3 --> V1
    V1 --> B1 & B2
    B1 & B2 --> B3 --> V2
    V2 --> C1 & C2
    C2 --> C3
    C1 & C3 --> V3
```

| Wave | Worker | Owned Paths (Disjoint) | Dependencies |
|---|---|---|---|
| 1 | `repo-cleanup` | Delete Python tree, trim `tests/golden/vi_messages_golden.json`, update root `Cargo.toml` + `Cargo.lock` + `.github/workflows/build.yml` | — |
| 1 | `crate-platform` | `crates/hssk-platform/**` | — (merges into Wave 1 Cargo workspace) |
| 1 | `crate-schema` | `crates/hssk-schema/**` | `hssk-platform` public traits |
| 1 Gate | `wave1-verifier` | *(read-only verification + integration)* | After Wave 1 merges |
| 2 | `crate-jobs` | `crates/hssk-jobs/**` | Wave 1 |
| 2 | `crate-modules` | `crates/hssk-modules/**` | Wave 1 |
| 2 | `crate-app` | `crates/hssk-app/**` (+ remove `crates/hssk-core/` once all tests migrate cleanly) | `crate-jobs`, `crate-modules` |
| 2 Gate | `wave2-verifier` | *(read-only verification + parity/SQLite/wiremock checks)* | After Wave 2 merges |
| 3 | `crate-cli` | `crates/hssk-cli/**` | Wave 2 |
| 3 | `crate-gui-core` | `crates/hssk-gui/{Cargo.toml,src/app,src/controllers,src/components,src/i18n}/**` | Wave 2 |
| 3 | `crate-gui-views` | `crates/hssk-gui/src/{main.rs,views,dialogs}/**`, `AGENTS.md`, `plans/README.md` | `crate-gui-core` |
| 3 Gate | `final-verifier` | *(full workspace fmt, clippy, locked tests, release build, `.app`/CLI smoke)* | After Wave 3 merges |

---

## 7. Verification Plan & STOP Conditions

### Automated Checks (All Mandatory After Final Edit)
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --workspace
cargo run -p hssk-cli -- --help
cargo run -p hssk-cli -- modules
```

### Required Test Coverage by Crate
1. **`hssk-platform`**:
   - SQLite WAL durability (`pending` → `done`, `PRIMARY KEY (module_id, dedup_key)` module isolation, `lookup_record_id`, `runs` insert + multi-filter queries, `export_presets` CRUD, `busy_timeout`).
   - `http` header-profile wire parity (`Native` vs `Browser`) + `Retry-After` ceiling parsing.
   - `ApiClient` throttling, exponential backoff, circuit breaker, cancellation (`wiremock`).
   - `AuthClient` 2-step OTP flow, `Zeroize`, `TokenStore`, `UiSettings` JSON round-trip, `support_bundle` redaction + `secrets/` & `hssk.db` exclusion.
   - Golden message verification against `tests/golden/vi_messages_golden.json` (33 cases).
2. **`hssk-schema`**:
   - 75-field `RecordSchema` invariants (including `treatmentDirection` `is_desc == false` with `FieldDefault::NormalText`).
   - VN decimal / date / money coercion & soft-range warnings; mapping YAML overlay validation.
   - Template generation round-trip & `failed_rows.xlsx` generation preserving raw columns + localized diagnostic column.
3. **`hssk-jobs`**:
   - `ExecutionMode::DryRun` vs `ExecutionMode::Live(LiveConfirmation)` behavior.
   - Write-ahead `pending` crash recovery (flags `pending` rows unless `--retry-pending`).
   - `BatchRunner` dry-run payload files + `RunRecord` SQLite insert.
   - `ExportRunner` paginated traversal, detail-fetch gating, cancellation, ETA progress.
   - `RunLock` mutual exclusion.
4. **`hssk-modules`**:
   - `MedicalHistoryModule` Create/Update/Delete byte-for-byte payload parity against `tests/fixtures/parity/`.
   - `validate_payload` unknown-key rejection with zero PII leakage in error messages.
5. **`hssk-app`**:
   - `ModuleRegistry`, `MappingProfileService` fallback order, `AutofillService` offline `Mã hồ sơ` matching against in-memory SQLite (`ledger_entries`), `HistoryService` query & filtering.
6. **`hssk-gui`**:
   - Zero `#![allow(dead_code)]`, `ALL_TEXT_KEYS` VI/EN exhaustiveness test, `cargo clippy -p hssk-gui --all-targets -- -D warnings` clean.

### Manual Desktop Verification Checklist (Post-Build)
1. Launch `cargo run -p hssk-gui` and verify live VI ↔ EN switching across Terms, Login, Workspace, Run History, and Preferences.
2. Verify grouped `NavRail` (*Lịch sử khám bệnh*, *Lịch sử chạy*, *Cài đặt*), drag-and-drop workbook validation, and **Dry-run** execution producing `results.xlsx` + `failed_rows.xlsx` (plus **"Mở file dòng lỗi"** button).
3. Verify the new run immediately appears in ***Lịch sử chạy*** with filter chips and direct file-open buttons.
4. Switch to Update/Delete mode and verify ***"Tự điền Mã hồ sơ"*** enriches blank `Mã hồ sơ` cells offline from `hssk.db`.
5. Verify live push requires **both** unticking Dry-run **and** confirming the Cancel-focused `confirm_production` modal.
6. On macOS, run `bash packaging/macos/make_app.sh` smoke check verifying both `hssk-gui` and `hssk` bundle cleanly.

### STOP / Re-Plan Triggers During Execution
- Any wire payload parity diff vs `tests/fixtures/parity/`.
- Any missing/un-resolvable crates (`rusqlite` / `async-trait`) when updating `Cargo.lock` offline.
- Any `gpui-kit 0.11` API mismatch in `NavRail`, table, or modal components.
- Two consecutive failures of a wave verification gate.
