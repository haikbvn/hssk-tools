# 017 · Master Architecture: Refactor & Rebrand `hssk-tools` into **Nexa** (Multi-Tool Platform)

> **Baseline inspected:** commit `b04b468` (`v2.0.0`, Rust `1.100.0` edition `2024`), reviewed `2026-12-05`.
> **How to execute:** Do **not** execute this master specification directly as a single PR. Execute the five self-contained sub-plans in order ([017a](017a-foundation-crates.md) → [017b](017b-hssk-tool-and-app-runtime.md) → [017c](017c-cli-and-gui-shell.md) → [017d](017d-tool-management-cli-and-gui.md) → [017e](017e-cutover-packaging-ci-and-docs.md)) and keep [plans/README.md](README.md) updated.

---

## End State

Rebrand and refactor the 7-crate `hssk-tools` workspace (`crates/hssk-*`) into **Nexa** — an 8-crate modular desktop app (`nexa-gui`) and CLI (`nexa`) supporting:

1. **Standalone local / offline tools** (e.g., Excel/PDF/file utilities, converters, data cleaners) requiring **zero** login, portal credentials, or clinical record schemas.
2. **Additional external portal / API integrations** (e.g., BHXH/BHYT, immunization, population registries), each owning its own authentication flow, endpoints, headers, and provider-scoped secret vault while reusing Nexa's throttled HTTP engine, SQLite WAL state store, run history, and locking.
3. **100% behavioral & wire parity for HSSK (`hososuckhoe.com.vn` health checkups)** as the first built-in tool (`nexa-tool-hssk`), keeping all 7 clinical/security safety invariants, the 153-field / 107-column 4-row official Excel schema, exact Vietnamese constants, and the 33-case `tests/golden/vi_messages_golden.json` fixture untouched.
4. **First-class Tool Management across CLI & GUI:** Shared SQLite WAL tool preferences (enable/disable, sidebar pinning, and custom ordering), live non-network provider auth status & safe non-destructive tool reset (preserving dedup ledger and audit history), CLI commands (`nexa tools list|info|enable|disable|pin|reset` + disabled-tool execution guard), and a master–detail Manage Tools desktop workspace view (`Cmd+Shift+X` / `Ctrl+Shift+X`).

---

## Maintainer-Locked Decisions (Do Not Relitigate)

1. **Brand & Clean Cut:** Brand name is **Nexa** (crates `nexa-*`, binaries `nexa` and `nexa-gui`, data/config dir `nexa`, DB `nexa.db`, OS keyring service `nexa`, env vars `NEXA_*` and `NEXA_HSSK_*`). No automatic migration of legacy `hssk-tools` (`hssk.db`, `ui-settings.json`, `mapping.yaml`, or `hssk-tools` keyring entries) is performed.
2. **Workspace-First Startup & Scoped Auth:** Launch directly into `WorkspaceShellView` after first-run Terms acceptance (no mandatory startup `LoginView` screen). HSSK sign-in moves to an on-demand modal (`HsskLoginDialog`) launched from HSSK's tool-scoped controls, preserving open tabs and loaded workbooks.
3. **Unified CLI Namespace:** Top-level commands are `nexa tools [list|info|enable|disable|pin|reset]`, `nexa history`, and per-tool namespaces (`nexa hssk login|logout|modules|template|validate|autofill|run|update|delete`). Flat legacy commands (`run`, `login`, `template`, etc.) are removed from top level. Invoking `nexa <tool> ...` when `<tool>` is disabled exits non-zero with a clear hint to run `nexa tools enable <id>`.
4. **Locked Brand Identifiers & Scope Boundaries:**
   - **GitHub Updater Repo (`nexa-platform::updater`):** Keep `pub const GITHUB_REPO: &str = "haikbvn/hssk-tools";` (deriving `LATEST_RELEASE_URL` and `RELEASES_PAGE_URL` from it) until the GitHub repository itself is renamed so in-app release links never 404; update HTTP `User-Agent` to `format!("nexa/{}", crate::crate_version())`.
   - **OS Identifiers:** macOS `CFBundleIdentifier = "com.haikbvn.nexa"`; Windows Inno Setup `AppId={{8C4E9A21-5F3B-4D72-A19E-3E6B0C4F8D12}` (single closing brace `}` per Inno Setup escaping rules — `{{` escapes `{` while `}` is literal).
   - **Deferred Out of Scope:** `docs/index.html`, `media/`, and `packaging/assets/icon.*` are preserved untouched for a dedicated brand-design follow-up (`017a`–`017e` do not modify them).
5. **Incremental Workspace Cutover (Never Break `cargo check --workspace`):** Sub-plans `017a`–`017d` append new `crates/nexa-*` members alongside `crates/hssk-*` (copying `config/health-checkup/*` to `config/hssk/health-checkup/*` without deleting the original yet), refreshing `Cargo.lock` offline via `cargo check --workspace --offline` before running `--locked` checks. Only `017e` deletes `crates/hssk-*`, `config/health-checkup/`, and `packaging/hssk_gui.iss`.
6. **Tool Management Persistence & Safety:**
   - Cross-surface tool curation (`enabled`, `pinned`, `sort_order`) lives in SQLite WAL `nexa.db` (`tool_preferences` table) so CLI `nexa tools enable/disable` and GUI `Mutex<UiSettings>` writes never race or overwrite each other; missing rows default to `enabled = true, pinned = false, sort_order = None`.
   - Users may disable all tools (including `hssk` when it is the sole built-in tool); GUI unmounts disabled `GuiToolInstance`s, evicts open tabs and back/forward tab history via `WorkspaceTabState::evict_matching`, and falls back cleanly to `NavTarget::ToolManager`.
   - Disabling or resetting a tool is guarded by `nexa_platform::lock::RunLock` (`<data_dir>/locks/<tool_id>.lock`) and GUI `is_busy(cx)`.
   - `reset` (`ToolManagementService::reset_tool`) clears only non-destructive state (`catalog_cache`, `tool_kv`, `UiSettings.tool_settings[id]`, pin/order, and optionally provider session credentials) — **never** `ledger_entries`, `runs`, or user `mapping*.yaml` files.

---

## 8-Crate Workspace Topology & Compile-Time Dependency Matrix

```mermaid
flowchart TD
    GUI["nexa-gui<br/>(GPUI 0.11 shell, shared UI kit, tools/hssk)"]
    CLI["nexa-cli<br/>(clap CLI: nexa tools | history | &lt;tool&gt; &lt;action&gt;)"]
    APP["nexa-app<br/>(ToolRegistry, ToolManagementService,<br/>HistoryService, AppRuntime)"]
    HSSK["nexa-tool-hssk<br/>(HSSK config, auth/profile, HsskApiClient,<br/>catalogs, patient, health-checkup, services)"]
    BATCH["nexa-batch<br/>(BatchRunner, ExportRunner, ExecutionMode,<br/>LiveConfirmation, ReportSinks, RunLock re-export, NoopTransport)"]
    TAB["nexa-tabular<br/>(RecordSchema, FieldMeta, MappingConfig,<br/>Excel Reader/Coerce/Template/FailedRows/Export)"]
    SDK["nexa-sdk<br/>(NexaTool, ToolDescriptor, ToolCategory,<br/>ToolIcon, AuthRequirement, ToolAuthStatus, ToolContext)"]
    PLT["nexa-platform<br/>(AppSettings, SqliteStore WAL + tool_preferences, ProviderSecretVault,<br/>ThrottledApiClient, ApiTransport, DriftTracker,<br/>SingleInstanceLock + RunLock, Logging/Redaction, Events/Errors, UiSettings, Updater)"]

    GUI --> APP
    GUI --> HSSK
    GUI --> SDK
    GUI --> PLT

    CLI --> APP
    CLI --> HSSK
    CLI --> SDK
    CLI --> PLT

    APP --> HSSK
    APP --> SDK
    APP --> PLT

    HSSK --> BATCH
    HSSK --> TAB
    HSSK --> SDK
    HSSK --> PLT

    BATCH --> TAB
    BATCH --> PLT

    TAB --> PLT

    SDK --> PLT
```

### Compile-Time Dependency & Crate Manifest Matrix

| Crate | Workspace Deps | External `[dependencies]` | `[dev-dependencies]` | Explicitly Forbidden |
|---|---|---|---|---|
| `nexa-platform` | *(none)* | `async-trait`, `base64`, `chrono`, `dirs`, `dotenvy`, `fs4`, `httpdate`, `keyring`, `keyring-core`, `rand`, `regex`, `reqwest`, `rusqlite`, `semver`, `serde`, `serde_json`, `sha2`, `thiserror`, `tokio`, `tokio-util`, `tracing`, `tracing-subscriber`, `zeroize`, `zip` | `tempfile`, `wiremock` | `calamine`, `rust_xlsxwriter`, `serde-saphyr`, `gpui-kit`, `clap`, any portal-specific URL/auth/header (`hososuckhoe.com.vn`, `ProfileData`, `PER_DATA`) |
| `nexa-sdk` | `nexa-platform` | `serde`, `serde_json` | *(none)* | `reqwest`, `rusqlite`, `calamine`, `rust_xlsxwriter`, `gpui-kit`, `clap`, concrete tools |
| `nexa-tabular` | `nexa-platform` | `calamine`, `chrono`, `csv`, `indexmap`, `regex`, `rust_xlsxwriter`, `serde`, `serde-saphyr`, `serde_json`, `thiserror`, `yaml-edit` | `tempfile` | `reqwest`, `rusqlite`, `gpui-kit`, `clap`, HTTP endpoints or concrete portal schemas |
| `nexa-batch` | `nexa-platform`, `nexa-tabular` | `async-trait`, `chrono`, `csv`, `indexmap`, `rust_xlsxwriter`, `serde`, `serde_json`, `thiserror`, `tokio`, `tokio-util`, `tracing` | `tempfile` | concrete tools (`nexa-tool-hssk`), `gpui-kit`, `clap`, `reqwest` |
| `nexa-tool-hssk` | `nexa-platform`, `nexa-sdk`, `nexa-tabular`, `nexa-batch` | `async-trait`, `base64`, `calamine`, `chrono`, `indexmap`, `regex`, `reqwest`, `rust_xlsxwriter`, `serde`, `serde_json`, `thiserror`, `tokio`, `tokio-util`, `tracing`, `zeroize` | `tempfile`, `wiremock` | `gpui-kit`, `clap`, unthrottled batch HTTP calls (must route API traffic through `ThrottledApiClient`) |
| `nexa-app` | `nexa-platform`, `nexa-sdk`, `nexa-tool-hssk` | `indexmap`, `serde`, `serde_json`, `thiserror` | `nexa-batch`, `nexa-tabular`, `tempfile`, `tokio`, `tokio-util`, `wiremock`, `zeroize` | `gpui-kit`, `clap`, `reqwest`, `calamine`, `rust_xlsxwriter` in non-test code |
| `nexa-cli` | `nexa-app`, `nexa-sdk`, `nexa-platform`, `nexa-tool-hssk` | `anyhow`, `clap`, `rpassword`, `tokio`, `tracing`, `zeroize` | `tempfile` | `rusqlite`, `calamine`, `rust_xlsxwriter`, `reqwest`, `serde-saphyr` |
| `nexa-gui` | `nexa-app`, `nexa-sdk`, `nexa-platform`, `nexa-tool-hssk` *(confined to `src/tools/hssk/`)* | `anyhow`, `chrono`, `gpui-kit`, `jiff`, `open`, `rfd`, `serde_json`, `tokio`, `tokio-util`, `tracing`, `zeroize` *(+ `winresource` build-dep on Windows)* | `tempfile` | `rusqlite`, `calamine`, `rust_xlsxwriter`, `reqwest`, `serde-saphyr`; `src/shell/` must **never** import `nexa_tool_hssk` |

> Keeping all GPUI code inside one crate (`nexa-gui`, organized by capability under `src/shell/`, `src/shared/`, and `src/tools/<tool>/`) preserves the Linux CI lint command `cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings`.

---

## All 7 Clinical & Security Safety Invariants (Preserved Without Weakening)

| # | Invariant | Enforcement in Nexa |
|---|---|---|
| 1 | **Never overload servers** | All portal API traffic traverses `nexa_platform::api::ThrottledApiClient` via `DynTransport<'_>`: strictly sequential (`&mut self`), `request_delay + jitter`, exponential backoff on 429/5xx + transient errors honoring `Retry-After`, circuit breaker, and `CancellationToken`-aware waits. |
| 2 | **Dry-run is default** | `ExecutionMode::DryRun` remains default in `nexa-batch`. `ExecutionMode::Live(LiveConfirmation)` keeps private `LiveConfirmation(())`, constructible only after explicit CLI `--commit` confirmation or Cancel-focused GUI modal. |
| 3 | **Write-ahead dedup** | Before any live create, `StateStore::mark_pending(namespace, dedup_key, now)` commits under `PRAGMA synchronous = FULL`; `mark_done` runs only on confirmed API success (still rejecting HSSK HTTP 200 with business `code = 10000`). |
| 4 | **Single-instance & run locks** | `SingleInstanceLock` at `<data_dir>/nexa-gui.lock`; per-tool `RunLock` at `<data_dir>/locks/<tool_id>.lock` prevents concurrent GUI/CLI batches of the same tool from racing the ledger without blocking unrelated offline tools. |
| 5 | **Exact patient matching & Column DC guard** | Preserved verbatim in `nexa-tool-hssk::{patient, health_checkup}` (`allow_create_patient: false` default, refuses ambiguous multi-matches, blocks mismatched facility codes before any API call). |
| 6 | **Zero-PII validation & exact VN strings** | `RecordSchema::validate_payload` rejects unknown keys without mutating wire bytes or logging cell PII; all Vietnamese diacritics/constants in `health_checkup` and 33 cases in `tests/golden/vi_messages_golden.json` stay untouched. |
| 7 | **Secret hygiene** | `Credentials` and `OtpCode` `Zeroize` on drop/error. All provider secrets stay in OS Keychain (`service = "nexa"`, `user = "<provider>:<key>"`) / `0o600` files under `<secrets_dir>/<provider>/` — **never** in `nexa.db`. `support_bundle` excludes `secrets/` and `nexa.db*` and redacts logs. |

---

## Locked Cross-Crate Contracts & Schemas

### 1. SQLite WAL Schema (`nexa-platform/src/storage/`, `nexa.db`, `user_version = 1`)

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

CREATE TABLE IF NOT EXISTS ledger_entries (
    namespace   TEXT NOT NULL,  -- e.g. 'hssk:health-checkup' via ledger_namespace(tool_id, workflow_id)
    dedup_key   TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('pending', 'done')),
    entity_id   TEXT,           -- e.g. patient_id for HSSK
    record_id   TEXT,
    updated_at  REAL NOT NULL,
    PRIMARY KEY (namespace, dedup_key)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_ledger_namespace_state
    ON ledger_entries (namespace, state);

CREATE TABLE IF NOT EXISTS runs (
    id                   TEXT PRIMARY KEY,
    tool_id              TEXT NOT NULL,
    workflow_id          TEXT NOT NULL DEFAULT '',
    kind                 TEXT NOT NULL,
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

CREATE INDEX IF NOT EXISTS idx_runs_started_at ON runs (started_at DESC);
CREATE INDEX IF NOT EXISTS idx_runs_tool_kind ON runs (tool_id, workflow_id, kind, started_at DESC);

CREATE TABLE IF NOT EXISTS export_presets (
    id          TEXT PRIMARY KEY,
    namespace   TEXT NOT NULL,
    name        TEXT NOT NULL,
    fields_json TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    UNIQUE (namespace, name)
);

CREATE TABLE IF NOT EXISTS catalog_cache (
    namespace   TEXT NOT NULL,
    catalog_key TEXT NOT NULL,
    items_json  TEXT NOT NULL,
    fetched_at  TEXT NOT NULL,
    PRIMARY KEY (namespace, catalog_key)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS tool_kv (
    tool_id     TEXT NOT NULL,
    key         TEXT NOT NULL,
    value_json  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (tool_id, key)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS tool_preferences (
    tool_id      TEXT PRIMARY KEY,
    enabled      INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    pinned       INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    sort_order   INTEGER,
    updated_at   TEXT NOT NULL
) WITHOUT ROWID;
```

Helper in `nexa_platform::storage`:
```rust
pub const FAILED_ROWS_FILENAME: &str = "failed_rows.xlsx";

pub fn ledger_namespace(tool_id: &str, workflow_id: &str) -> String {
    if workflow_id.is_empty() {
        tool_id.to_string()
    } else {
        format!("{tool_id}:{workflow_id}")
    }
}
```

### 2. Platform Environment Variables & Directory Layout (`nexa-platform/src/config.rs`)

- **App constants:** `APP_NAME = "nexa"`, `APP_DISPLAY_NAME = "Nexa"`, `APP_BUNDLE_ID = "com.haikbvn.nexa"`.
- **Windows `platform_user_data_dir()`:** `dirs::data_local_dir()?.join(APP_NAME)` (`%LOCALAPPDATA%\nexa`, removing the legacy double `.join(APP_NAME).join(APP_NAME)`).
- **Platform env vars (`AppSettings::from_env`):**
  - `NEXA_DATA_DIR`, `NEXA_CONFIG_DIR`, `NEXA_SECRETS_DIR`, `NEXA_OUTPUT_RETENTION_DAYS`
  - `NEXA_HTTP_REQUEST_DELAY`, `NEXA_HTTP_JITTER`, `NEXA_HTTP_MAX_RETRIES`, `NEXA_HTTP_BACKOFF_BASE`, `NEXA_HTTP_BACKOFF_CAP`, `NEXA_HTTP_CIRCUIT_BREAKER_THRESHOLD`, `NEXA_HTTP_CONNECT_TIMEOUT`, `NEXA_HTTP_READ_TIMEOUT`
- **HSSK env vars (`HsskConfig::from_env(&app_settings)`):**
  - `NEXA_HSSK_BASE_URL` (default `https://api.hososuckhoe.com.vn`), `NEXA_HSSK_LOGIN_URL` (default `https://hososuckhoe.com.vn`), `NEXA_HSSK_TOKEN_EXP_SKEW` (default `120`), `NEXA_HSSK_AUTH_HEADER_PROFILE` (default `Native`)
  - `NEXA_HSSK_REQUEST_DELAY`, `NEXA_HSSK_JITTER`, `NEXA_HSSK_MAX_RETRIES`, `NEXA_HSSK_BACKOFF_BASE`, `NEXA_HSSK_BACKOFF_CAP`, `NEXA_HSSK_CIRCUIT_BREAKER_THRESHOLD`, `NEXA_HSSK_CONNECT_TIMEOUT`, `NEXA_HSSK_READ_TIMEOUT` via `HttpThrottleConfig::from_env_with_prefix("NEXA_HSSK", &app_settings.default_http)`.

### 3. `nexa-sdk` Tool Contract (`crates/nexa-sdk/src/lib.rs`)

```rust
use nexa_platform::errors::NexaError;
```

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ToolAuthStatus {
    NotRequired,
    SignedOut,
    Authenticated {
        identity: Option<String>,
        organization: Option<String>,
        expires_in_secs: Option<i64>,
    },
    Expired {
        identity: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCategory {
    PortalIntegrations,
    LocalUtilities,
    DataAndReports,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolIcon {
    Stethoscope,
    FileSpreadsheet,
    FileText,
    FileCheck,
    FolderOpen,
    WandSparkles,
    Download,
    Globe,
    SlidersHorizontal,
    Terminal,
    Table,
    ShieldCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthRequirement {
    None,
    Provider {
        provider_id: &'static str,
        provider_name: &'static str,
        supports_offline_work: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolCapabilities {
    pub runs_offline: bool,
    pub uses_network: bool,
    pub supports_batch_jobs: bool,
    pub records_run_history: bool,
    pub has_cli: bool,
    pub has_gui: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuideSection {
    pub heading: &'static str,
    pub body: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowDescriptor {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub icon: ToolIcon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolDescriptor {
    pub id: &'static str,
    pub cli_command: &'static str,
    pub category: ToolCategory,
    pub icon: ToolIcon,
    pub auth: AuthRequirement,
    pub capabilities: ToolCapabilities,
}

#[derive(Clone)]
pub struct ToolContext {
    pub settings: AppSettings,
    pub store: Arc<dyn StateStore>,
    pub secrets: Arc<dyn SecretStore>,
}

pub trait NexaTool: Send + Sync {
    fn descriptor(&self) -> ToolDescriptor;
    fn display_name(&self, lang: Language) -> &'static str;
    fn description(&self, lang: Language) -> &'static str;
    fn user_guide(&self, _lang: Language) -> &'static [GuideSection] { &[] }
    fn workflows(&self, _lang: Language) -> Vec<WorkflowDescriptor> { Vec::new() }
    fn workflow_guide(&self, _workflow_id: &str, _lang: Language) -> &'static [GuideSection] { &[] }

    fn auth_status(&self, _ctx: &ToolContext) -> ToolAuthStatus {
        match self.descriptor().auth {
            AuthRequirement::None => ToolAuthStatus::NotRequired,
            AuthRequirement::Provider { .. } => ToolAuthStatus::SignedOut,
        }
    }

    fn clear_session(&self, _ctx: &ToolContext) -> Result<(), NexaError> {
        Ok(())
    }
}
```

### 4. Object-Safe GUI Tool Plugin Contract (`crates/nexa-gui/src/tools/mod.rs`)

All methods on `GuiToolInstance` take `&App` or `(&mut Window, &mut App)` (never `&mut Context<Self>`) so `Box<dyn GuiToolInstance>` is object-safe, and emit shell events via a registered `ShellEventSink` callback (`Rc<dyn Fn(ToolShellEvent, &mut Window, &mut App)>`):

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavTarget {
    Tool {
        tool_id: String,
        workflow_id: Option<String>,
    },
    ToolManager,
    History,
    Settings,
    Guide,
}

#[derive(Debug, Clone)]
pub struct ToolNavEntry {
    pub target: NavTarget,
    pub category: ToolCategory,
    pub label: String,
    pub icon: ToolIcon,
    pub disabled: bool,
}

#[derive(Default)]
pub struct ToolStatusSlot {
    pub left_items: Vec<AnyElement>,
    pub right_items: Vec<AnyElement>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCommand {
    OpenFile,
    Validate,
    StartAction,
    StopAction,
    CopySelection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryArtifactRequest {
    pub tool_id: String,
    pub workflow_id: String,
    pub kind: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub enum ToolShellEvent {
    RunCompleted,
    OpenGuide { tool_id: String, workflow_id: Option<String> },
    DiscardAndNavigate(NavTarget),
    ShellNotice { kind: ErrorBannerKind, message: String },
    StateChanged,
}

pub type ShellEventSink = Rc<dyn Fn(ToolShellEvent, &mut Window, &mut App)>;

pub trait GuiToolInstance {
    fn tool_id(&self) -> &'static str;
    fn active_target(&self, cx: &App) -> NavTarget;
    fn activate_target(&mut self, target: &NavTarget, window: &mut Window, cx: &mut App);
    fn render_content(&mut self, window: &mut Window, cx: &mut App) -> AnyElement;
    fn render_sidebar_header(&mut self, _collapsed: bool, _window: &mut Window, _cx: &mut App) -> Option<AnyElement> { None }
    fn render_banners(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<AnyElement> { Vec::new() }
    fn render_status_bar_items(&mut self, _window: &mut Window, _cx: &mut App) -> ToolStatusSlot { ToolStatusSlot::default() }
    fn handle_command(&mut self, _cmd: ToolCommand, _window: &mut Window, _cx: &mut App) -> bool { false }
    fn handle_dropped_paths(&mut self, _paths: &ExternalPaths, _window: &mut Window, _cx: &mut App) -> bool { false }
    fn guard_unsaved_leave(&mut self, _next_target: &NavTarget, _window: &mut Window, _cx: &mut App) -> bool { false }
    fn can_switch_away(&self, _target: &NavTarget, _cx: &App) -> bool { true }
    fn is_busy(&self, _cx: &App) -> bool { false }
    fn stop_all(&mut self, _cx: &mut App) {}
    fn persist_state(&self, _cx: &App) {}
    fn apply_preferences_snapshot(&mut self, _ui: &UiSettings, _window: &mut Window, _cx: &mut App) {}
    fn set_language(&mut self, _lang: Language, _window: &mut Window, _cx: &mut App) {}
    fn snapshot_json(&self, _cx: &App) -> Value { Value::Null }
    fn can_open_history_artifact(&self, _req: &HistoryArtifactRequest) -> bool { false }
    fn open_history_artifact(&mut self, _req: &HistoryArtifactRequest, _window: &mut Window, _cx: &mut App) -> bool { false }
    fn supports_auth_dialog(&self) -> bool { false }
    fn open_auth_dialog(&mut self, _window: &mut Window, _cx: &mut App) -> bool { false }
    fn on_session_cleared(&mut self, _window: &mut Window, _cx: &mut App) {}
    fn on_tool_reset(&mut self, _ui: &UiSettings, _window: &mut Window, _cx: &mut App) {}
}

pub trait GuiToolPlugin: Send + Sync {
    fn tool_id(&self) -> &'static str;
    fn nav_entries(&self, lang: Language) -> Vec<ToolNavEntry>;
    fn mount(
        &self,
        services: &AppServices,
        emit: ShellEventSink,
        window: &mut Window,
        cx: &mut App,
    ) -> Box<dyn GuiToolInstance>;
}
```

### 5. How Future Tools Plug Into Nexa (Zero Shell / Platform Changes)

1. **Standalone offline tool (e.g., `excel-clean`, `pdf-merge`):**
   - Create `crates/nexa-tool-<name>/` depending only on `nexa-platform` + `nexa-sdk` (and optionally `nexa-tabular`/`nexa-batch` with `NoopTransport`).
   - Implement `NexaTool` with `AuthRequirement::None` and `ToolCategory::LocalUtilities`.
   - Persist non-secret preferences via `UiSettings::get_tool_settings` / `StateStore::get_kv`.
   - Register 1 line in `nexa-app::ToolRegistry`, 1 subcommand module in `nexa-cli/src/tools/`, and 1 `GuiToolPlugin` in `nexa-gui/src/tools/`.
2. **Additional external portal tool (e.g., `bhxh`):**
   - Create `crates/nexa-tool-<portal>/` depending on `nexa-platform` + `nexa-sdk` (+ `nexa-tabular`/`nexa-batch` if batch-driven).
   - Store portal secrets via `ProviderSecretVault::new(&settings, ctx.secrets.clone(), "<portal>")`.
   - Issue throttled requests via `ThrottledApiClient` (with `.set_sensitive(true)` on auth headers).
   - Declare `AuthRequirement::Provider { provider_id: "<portal>", ... }` and provide its own modal login dialog + tool-scoped chrome in `nexa-gui/src/tools/<portal>/`.

---

## Sub-Plan Execution Index

| Plan | Phase & Focus | Effort | Depends on |
|---|---|---|---|
| [017a](017a-foundation-crates.md) | Foundation crates: `nexa-platform` (SQLite WAL `nexa.db` + `tool_preferences`, `RunLock`, `ProviderSecretVault`, `ThrottledApiClient`, `AppSettings`, `UiSettings`), `nexa-sdk` (`NexaTool`, `ToolAuthStatus`), `nexa-tabular`, `nexa-batch` (`NoopTransport`) + migrated & new tests | L | 016 (`b04b468`) |
| [017b](017b-hssk-tool-and-app-runtime.md) | `config/hssk/health-checkup/*` copy, `nexa-tool-hssk` (auth/profile, `HsskApiClient`, `health-checkup`, services + `HsskTool`), `nexa-app` (`ToolRegistry`, `ToolManagementService`, `HistoryService`, `AppRuntime`), HSSK tests + multi-tool isolation E2E tests | L | 017a |
| [017c](017c-cli-and-gui-shell.md) | `nexa-cli` (`nexa tools`, `nexa history`, `nexa hssk <action>`) & `nexa-gui` (`shell/`, `shared/`, `tools/hssk/`, `GuiToolPlugin` lifecycle hooks, lazy mounting, workspace-first launch, modal `HsskLoginDialog`, shell isolation check & i18n/golden tests) | L | 017b |
| [017d](017d-tool-management-cli-and-gui.md) | Cross-surface Tool Management: CLI `nexa tools list\|info\|enable\|disable\|pin\|reset` + disabled-tool execution guard, and GUI `ToolManagerView` (`Cmd+Shift+X` / `Ctrl+Shift+X`), `NavRail` Pinned/Order curation, safe reset dialog, and tests | M | 017c |
| [017e](017e-cutover-packaging-ci-and-docs.md) | Delete legacy `crates/hssk-*`, `config/health-checkup/`, `packaging/hssk_gui.iss`; finalize root `Cargo.toml`/`Cargo.lock`, `.gitignore`, CI `.github/workflows/build.yml`, macOS/Windows packaging, `AGENTS.md`, `README.md`, `CONTRIBUTING.md`, `SECURITY.md`; full verification gate | M | 017d |

---

## Release & Verification Gate (Executed in `017e`)

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --workspace

cargo run -p nexa-cli -- --help
cargo run -p nexa-cli -- tools
cargo run -p nexa-cli -- tools info hssk
cargo run -p nexa-cli -- history
cargo run -p nexa-cli -- hssk --help
cargo run -p nexa-cli -- hssk modules

! grep -rn "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/
! grep -rn "hssk_platform\|hssk_app\|hssk_modules\|hssk_schema\|hssk_jobs" crates/
bash packaging/macos/make_app.sh
```
