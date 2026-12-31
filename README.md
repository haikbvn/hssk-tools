# Nexa

**Nexa** (`v2.0.0`) is a cross-platform (Windows + macOS) native Rust + GPUI multi-tool desktop
application (`nexa-gui`) and CLI (`nexa`). It provides a unified workspace for both **offline local
utilities** and **external portal integrations**, backed by an embedded SQLite WAL state engine
(`nexa.db`), per-provider secret storage, cross-tool run history, and first-class tool management.

Nexa ships with **HSSK (*Hồ sơ sức khỏe / Health Records*)** as its first built-in tool to
bulk-push periodic health-checkup ("khám sức khỏe") data from Excel workbooks into Vietnam's
national health-record portal **hososuckhoe.com.vn**.

- **Workspace-first & offline-capable**: opens directly into the Nexa workspace after first-run
  Terms acceptance — no mandatory startup login. Generate Excel templates, validate spreadsheets,
  inspect run history, and autofill `Mã hồ sơ` from `nexa.db` completely offline.
- **Built-in Tool Management**: enable, disable, pin, reorder, inspect, and safely reset tools from
  **Manage Tools** (`Cmd+Shift+X` / `Ctrl+Shift+X`) or `nexa tools`.
- **Bilingual UI (VI ↔ EN)**: live language switching, Light/Dark/System themes, and UI zoom.
- **Safety by default**: **Dry-run is enabled by default**, all portal API traffic is strictly
  sequential and throttled, and live writes are guarded by a write-ahead SQLite dedup ledger.

> ⚠️ **HSSK Tool Notice**: The built-in HSSK tool interacts with **hososuckhoe.com.vn** via its
> **internal/undocumented** API using **your own authorized clinic account**. Use only with
> permission. Requests are strictly sequential, throttled, and backed off to avoid overloading the
> server.

## Download

Pre-built native installers for Windows and macOS are attached to each
[GitHub Release](../../releases/latest). No Python, browser, or license key is required.

**macOS** — pick the DMG for your chip (Apple menu → About This Mac):
`Nexa-*-apple-silicon.dmg` for Apple Silicon (M1/M2/M3/…) or
`Nexa-*-intel.dmg` for an Intel Mac. Open it and drag **Nexa** to Applications.
The app is ad-hoc signed rather than Apple Developer notarized; if Gatekeeper blocks first launch,
right-click → Open, then click Open, or run in Terminal:

```sh
xattr -dr com.apple.quarantine "/Applications/Nexa.app"
```

**Windows** — download `Nexa-Setup-*.exe` and run it (no admin privileges required).
The installer is not code-signed; if SmartScreen appears, click **More info** → **Run anyway**.

## Build & Run from Source

Requires the Rust toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (`1.100.0`,
edition `2024`):

```bash
cargo run -p nexa-gui                 # launch the native GPUI desktop app
cargo run -p nexa-cli -- --help       # run the Nexa CLI
```

## Desktop Usage

1. **Launch directly into the workspace** — accept the first-run Terms of Use to enter
   **Nexa** immediately. Offline workflows require no sign-in.
2. **Manage Tools (`Cmd+Shift+X` / `Ctrl+Shift+X`)** — open **Manage Tools (*Quản lý công cụ*)**
   from the sidebar or View menu to filter tools, toggle tools on/off, pin favorites to the top
   **Pinned (*Đã ghim*)** sidebar section, reorder tools, inspect live session status, or run a
   non-destructive reset (preserving your dedup ledger and run history).
3. **Use the HSSK tool (*Hồ sơ sức khỏe → Kết quả khám sức khỏe*)**:
   - Click **Template… (*Mẫu Excel…*)** to export the 107-column, 4-row official Excel workbook
     with catalog sheets and 1–5 grade dropdowns.
   - Pick or drag-and-drop your `.xlsx` file and click **Validate** to verify column mappings and
     cell formats offline (no network calls).
   - Sign in on demand via **Sign In (*Đăng nhập*)** inside HSSK (or from Manage Tools) using your
     **hososuckhoe.com.vn** username, password, and **SMS OTP** (`signin_v2` → `check-otp`). The
     modal sign-in dialog preserves your open tabs and loaded files.
   - Run **Dry-run** (default) to build and inspect payloads without sending.
   - Untick **Dry-run**, confirm the **PRODUCTION** dialog, and start with a small **Limit** (e.g.
     `1`) to verify a record on the portal before scaling up.
   - For **Delete** runs, use **Autofill Record ID (*Tự điền Mã hồ sơ*)** to fill blank `Mã hồ sơ`
     cells from local `nexa.db` (or online via the portal) into `<stem>_autofilled.xlsx`.
   - Open **History (*Lịch sử chạy*)** to browse past runs, open `results.xlsx`, or open/reload
     `failed_rows.xlsx`.

A full bilingual operator walkthrough is built into the app under
**Help → User Guide / Hướng dẫn sử dụng**.

### Configuring the HSSK column mapping

Per-workflow mapping profiles live under your Nexa config directory:

- **macOS**: `~/Library/Application Support/nexa/tools/hssk/health-checkup/mapping.yaml`
- **Windows**: `%LOCALAPPDATA%\nexa\tools\hssk\health-checkup\mapping.yaml`

They are seeded automatically on first run from
[`config/hssk/health-checkup/mapping.example.yaml`](config/hssk/health-checkup/mapping.example.yaml).
Edit Excel column names on the left to match your spreadsheet while keeping API `target` names on
the right unchanged. Constant values (exam type, exam hour, exam reason, facility defaults) live
under `defaults`. Delete and Autofill modes use `mapping.update.yaml` (seeded from
[`config/hssk/health-checkup/mapping.update.example.yaml`](config/hssk/health-checkup/mapping.update.example.yaml))
for the `Mã hồ sơ` (`medicalRecordId`) column.

## CLI Reference

All tool actions are namespaced under `nexa <tool> <action>`. Running a disabled tool exits
non-zero with a hint to re-enable it via `nexa tools enable <id>`.

```bash
# Tool discovery & curation (synced with GUI via nexa.db)
nexa tools                                     # list all registered tools
nexa tools list --enabled                      # filter by --enabled or --disabled
nexa tools info hssk                           # inspect capabilities, auth status, workflows & paths
nexa tools enable hssk                         # enable a tool
nexa tools disable hssk                        # disable a tool (blocks `nexa hssk ...` and hides in GUI)
nexa tools pin hssk                            # pin in GUI sidebar (add --unpin to unpin)
nexa tools reset hssk                          # safe reset: clears cache + preferences (preserves ledger & history)
nexa tools reset hssk --all --yes              # also clears saved session credentials

# Cross-tool run history
nexa history [--tool hssk] [--workflow health-checkup] [--limit 20]

# HSSK tool commands
nexa hssk login [--username <USER>]            # interactive 2-step password + SMS OTP sign-in
nexa hssk logout                               # clear saved token and cached facility profile
nexa hssk modules                              # list HSSK clinical modules and capabilities
nexa hssk template -o my_template.xlsx         # blank template (--delete / --no-examples / --no-protect / --refresh-catalogs / --offline; --update reserved for future modules with supports_update: true, rejected by health-checkup)
nexa hssk validate -i data/input.xlsx          # offline mapping & cell validation (add --delete for delete files)
nexa hssk autofill -i data/del.xlsx            # offline fill blank Mã hồ sơ from nexa.db (add --online for portal fallback)
nexa hssk run -i data/input.xlsx               # dry-run create push (--commit, --limit, --delay, --reset-ledger, --retry-pending, --yes)
nexa hssk update -i data/input.xlsx            # dry-run update push (--commit, --limit, --delay, --yes; reserved for future modules with supports_update: true, rejected by health-checkup)
nexa hssk delete -i data/del.xlsx              # dry-run record-only delete (--commit, --limit, --delay, --yes)
```

Runtime behavior can be overridden via `NEXA_*` and `NEXA_HSSK_*` environment variables (or `.env`),
such as `NEXA_DATA_DIR`, `NEXA_CONFIG_DIR`, `NEXA_HTTP_REQUEST_DELAY`, `NEXA_HSSK_REQUEST_DELAY`,
and `NEXA_HSSK_AUTH_HEADER_PROFILE=browser`. See [`.env.example`](.env.example) for all supported
`NEXA_*` / `NEXA_HSSK_*` variables and defaults.

## Safety Invariants

- **Strictly throttled HTTP**: All portal requests go through `ThrottledApiClient` sequentially with
  configurable delay + jitter, `Retry-After`-aware exponential backoff, circuit breaker, and
  cancellation support.
- **Dry-run by default**: Live writes require explicit `--commit` confirmation (CLI) or unticking
  Dry-run and confirming the Cancel-focused **PRODUCTION** modal (GUI).
- **Write-ahead dedup ledger**: `nexa.db` (SQLite WAL, `PRAGMA synchronous = FULL`) writes `pending`
  before each live create and marks `done` only on confirmed API success (including rejecting
  business errors like `code = 10000` on HTTP 200), preventing silent duplicates across interruptions.
- **Exact patient matching & facility guard**: Never guesses between multiple patient matches, and
  rejects rows whose facility code (Column DC) mismatches the signed-in account before calling the API.
- **Process locking**: `nexa-gui.lock` enforces single-instance GUI; per-tool locks
  (`locks/<tool_id>.lock`) prevent concurrent CLI/GUI batches of the same tool from racing.
- **Secret & PII hygiene**: Credentials are stored via `ProviderSecretVault` in the OS keychain
  (`service = "nexa"`) with atomic `0o600` fallback files — never in `nexa.db` or logs. Excel files,
  reports, databases, secrets, and `config/**/mapping*.yaml` are gitignored.

## Architecture & Extending Nexa

Nexa is organized as an **8-crate Rust workspace** (`crates/`):

| Crate | Responsibility |
|---|---|
| `nexa-platform` | Portal-agnostic foundation: `AppSettings`, SQLite WAL `nexa.db`, `ProviderSecretVault`, `ThrottledApiClient`, locks, redacted logging, `UiSettings`, fail-closed updater, support bundles |
| `nexa-sdk` | Tool plugin contract (`NexaTool`, `ToolDescriptor`, `ToolCategory`, `AuthRequirement`, `ToolAuthStatus`, `ToolContext`) |
| `nexa-tabular` | Reusable schema, YAML mapping, Excel reader/coercion/template/failed-rows/export engine |
| `nexa-batch` | Generic `BatchRunner`, `ExportRunner`, `ExecutionMode`/`LiveConfirmation`, report sinks, `NoopTransport` |
| `nexa-tool-hssk` | Self-contained HSSK (`hososuckhoe.com.vn`) tool plugin, auth/profile, 153-field `health-checkup` schema, services |
| `nexa-app` | Cross-tool application runtime (`ToolRegistry`, `ToolManagementService`, `HistoryService`, `AppRuntime`) |
| `nexa-cli` | `clap` CLI (`nexa` binary) with `tools`, `history`, and per-tool namespaces |
| `nexa-gui` | Native GPUI (`gpui-kit 0.11`) workspace-first shell (`src/shell/`), shared UI kit (`src/shared/`), and `GuiToolPlugin` implementations (`src/tools/`) |

To add a new **offline utility** or **external portal tool**:

1. Create `crates/nexa-tool-<name>/` implementing `nexa_sdk::NexaTool` (using
   `AuthRequirement::None` for offline tools or `AuthRequirement::Provider` + `ProviderSecretVault`
   + `ThrottledApiClient` for portal tools).
2. Register the tool in `ToolRegistry::with_builtin_tools()` (`crates/nexa-app/src/registry.rs`).
3. Add a CLI subcommand under `crates/nexa-cli/src/tools/` guarded by `ensure_tool_enabled`.
4. Implement `GuiToolPlugin` + `GuiToolInstance` under `crates/nexa-gui/src/tools/<name>/` and
   register it in `AppServices::build_gui_tools()` (`crates/nexa-gui/src/shell/root.rs`).

See the [engineering reference](AGENT_REFERENCE.md) and [contributing guide](CONTRIBUTING.md) for detailed dependency
boundaries and contributor workflows.

## Packaging (macOS DMG + Windows Installer)

Native 3-target builds run in GitHub Actions ([`.github/workflows/release.yml`](.github/workflows/release.yml)),
with PR/`main` lint, security audit, and cross-platform tests in
[`.github/workflows/ci.yml`](.github/workflows/ci.yml):
Windows (`x86_64-pc-windows-msvc`), macOS Apple Silicon (`aarch64-apple-darwin`), and macOS Intel
(`x86_64-apple-darwin`). Installers are attached to tagged releases.

To build installers locally:

**macOS:**

```bash
cargo build --release --locked --workspace
brew install create-dmg
bash packaging/macos/make_app.sh      # assembles & ad-hoc signs dist/Nexa.app
bash packaging/make_dmg.sh            # reads version from Cargo.toml -> out/Nexa-<version>-<arch>.dmg
```

**Windows:**

```powershell
cargo build --release --locked --workspace
New-Item -ItemType Directory -Force -Path dist\nexa-gui | Out-Null
Copy-Item target\release\nexa-gui.exe, target\release\nexa.exe dist\nexa-gui\ -Force
# Install Inno Setup 6 from https://jrsoftware.org/isinfo.php, then:
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" /DMyAppVersion=<version> packaging\nexa_gui.iss
# -> out\Nexa-Setup-<version>.exe
```
