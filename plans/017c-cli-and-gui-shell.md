# Plan 017c: Build Unified `nexa` CLI and Workspace-First Multi-Tool `nexa-gui`

> **Executor instructions**: Follow this plan step by step. Run every verification command and confirm the expected result before moving to the next step. If anything in the "STOP conditions" section occurs, stop and report — do not improvise. When done, update the status row for `017c` in `plans/README.md` — unless a reviewer dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat b04b468..HEAD -- Cargo.toml crates/hssk-cli crates/hssk-gui`
> Confirm Plan `017b` has landed cleanly (`crates/nexa-tool-hssk` and `crates/nexa-app` passing) and compare the "Current state" excerpts below against disk; on mismatch, treat it as a STOP condition.
>
> **Master architecture**: see [017-nexa-multi-tool-platform.md](017-nexa-multi-tool-platform.md).

## Status

- **Priority**: P1 (blocks `017d`, `017e`)
- **Effort**: L
- **Risk**: HIGH (introduces workspace-first GPUI shell, object-safe `GuiToolPlugin` / `GuiToolInstance` seam, modal `HsskLoginDialog`, and unified `nexa <tool> <action>` CLI)
- **Depends on**: `plans/017b-hssk-tool-and-app-runtime.md`
- **Category**: migration / ui / dx
- **Planned at**: commit `b04b468`, 2026-12-05

## Why this matters

Currently `hssk-cli` exposes flat top-level health-checkup commands (`hssk run`, `hssk template`, etc.), and `hssk-gui` gates startup behind HSSK login while hardcoding `BatchWorkspaceView`, `IconName::Stethoscope`, and `hososuckhoe.com.vn` chrome directly into `WorkspaceShellView`. Moving HSSK commands under `nexa hssk <action>` and building a tool-agnostic `nexa-gui` shell (`src/shell/` + `src/tools/hssk/`) lets Nexa launch straight into the workspace and host future offline or portal tools without shell rewrites.

## Decisions already made (do not relitigate)

1. **Workspace-first startup:** `AppRootView<TermsView, WorkspaceShellView>` has only two root screens (`Terms` → `Workspace`). Once `terms_accepted == true`, `nexa-gui` opens directly into `WorkspaceShellView` on `last_tool_id` / first registered tool entry — **never** a mandatory startup login wall.
2. **On-demand modal `HsskLoginDialog`:** HSSK sign-in / account-switch opens `window.open_dialog(...)` wrapping a pre-created `Entity<HsskLoginView>` (constructed *outside* the `open_dialog` closure so dialog rebuilds do not reset `InputState`s):
   - Strip full-window `TitlebarTabStrip`, `.size_full().bg(theme.background)`, and duplicate theme/lang toggles from `HsskLoginView::render`.
   - Guard initial input focus with `Rc<Cell<bool>>`.
   - Compute `.keyboard(!busy).overlay_closable(!busy)` inside the dialog builder closure.
   - On cancel/close, zeroize `HsskLoginView` inputs and call `HsskSessionController::clear_ephemeral_secrets()` while keeping any existing `SessionState::Authenticated` intact during account switch.
3. **Strict shell isolation:** `crates/nexa-gui/src/shell/` must **never** import `nexa_tool_hssk` or contain `hososuckhoe` strings; all HSSK UI lives under `crates/nexa-gui/src/tools/hssk/`.
4. **Tool-agnostic shared dialogs:**
   - `shared/dialogs/about.rs` replaces `DEFAULT_LOGIN_URL` / `AboutOpenPortal` with `nexa_platform::updater::RELEASES_PAGE_URL` / `TextKey::AboutOpenReleases`, shows `"Nexa v{version}"` and `nexa_platform::config::APP_BUNDLE_ID`.
   - `shared/dialogs/support.rs` updates filename prefix from `"hssk-support-{}.zip"` to `"nexa-support-{}.zip"`.
   - `shared/dialogs/legal.rs` describes **Nexa** (multi-tool desktop software, per-provider Keychain/`0o600` vault, `nexa.db`, SHA-256 verified updates) while still passing no-Polar/no-refund/no-Chromium/no-`ledger.jsonl` assertions.
5. **CLI command layout:** `nexa` exposes `nexa tools`, `nexa history [--tool <ID>] [--workflow <ID>] [--limit <N>]`, and `nexa hssk <login|logout|modules|template|validate|autofill|run|update|delete>`. `nexa hssk autofill` uses `AppRuntime::open(&settings)?.hssk().autofill_service()` (no direct `SqliteStore` in `nexa-cli`).

## Current state

- `crates/hssk-cli/src/main.rs` (`lines 37–203, 741–745`): flat `Commands::{Login, Logout, Modules, Template, Validate, Autofill, History, Run, Update, Delete}` and opens `SqliteStore::open(&db_path)` directly in `cmd_autofill`.
- `crates/hssk-gui/Cargo.toml` (`lines 8–31`) & `build.rs` (`lines 1–19`): `[[bin]] name = "hssk-gui"`; `build.rs` references `../../packaging/assets/icon.ico` and sets Windows `ProductName = "HSSK Tools"`.
- `crates/hssk-gui/src/app/assets.rs` (`lines 5–15`): `MOMO_PNG` uses `include_bytes!("../../../../assets/sponsor/momo.png")`, `APP_ICON_PNG` uses `include_bytes!("../../../../packaging/assets/icon.png")` (note: `shared/assets.rs` keeps the exact same 4-level `../../../../` depth!).
- `crates/hssk-gui/src/app/actions.rs` (`lines 3–56`): `actions!(hssk, [...])`, `key_context("HsskWorkspace")`.
- `crates/hssk-gui/src/app/menus.rs` (`lines 32–43`): app menu `"HSSK Tools"`.
- `crates/hssk-gui/src/app/root.rs` (`lines 46–51, 195–199, 305–344`): `NavTarget::ClinicalModule(String)`, 3-screen `ActiveScreen<Terms, Login, Workspace>`, window title `"HSSK Tools v{version}"`.
- `crates/hssk-gui/src/components/nav_rail.rs` (`lines 303–365`): hardcodes `IconName::Stethoscope` for every module.
- `crates/hssk-gui/src/views/workspace_shell.rs` (`lines 121–1837`): owns `BatchWorkspaceView`, HSSK switcher, HSSK `StatusBar` pills (`hososuckhoe.com.vn`), and profile-missing banner directly.
- `crates/hssk-gui/src/views/login_view.rs` (`lines 1080–1139`): renders full-screen `TitlebarTabStrip` + theme/lang toggles + background wrapper.
- `crates/hssk-gui/src/dialogs/{about.rs, legal.rs, support.rs}`: `about.rs:12` imports `DEFAULT_LOGIN_URL`; `support.rs:48` writes `"hssk-support-{}.zip"`.
- `crates/hssk-gui/src/i18n/mod.rs` (`lines 674–715`): golden test loads `PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/vi_messages_golden.json")`.

## Suggested executor toolkit

Read both GPUI Kit guides before modifying or creating `crates/nexa-gui/src/**`:
- `/Users/hainguyen/.gemini/config/skills/gpui-kit/SKILL.md` (and `references/coding-guides.md` for capability layout, object safety, `Entity<T>` vs `RenderOnce`, `FocusHandle`, `ElementId`)
- `/Users/hainguyen/.agents/skills/gpui-kit-design-guides/SKILL.md` (and `references/design-guides.md` for `Button` vs `Link`, semantic tokens, modal Escape/focus return, copy naming object + verb)

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Refresh lockfile offline | `cargo check --workspace --offline` | exit 0 |
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Lint CLI & GUI | `cargo clippy -p nexa-cli -p nexa-gui --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Test CLI & GUI | `cargo test -p nexa-cli -p nexa-gui --locked` | exit 0, all tests pass |
| Shell isolation guard | `! grep -rn "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope** (create or modify only these paths):
- `Cargo.toml` (append `crates/nexa-cli`, `crates/nexa-gui` alongside existing members) and `Cargo.lock`
- `crates/nexa-cli/**` (create)
- `crates/nexa-gui/**` (create)
- `plans/README.md` (status update on completion)

**Out of scope** (do NOT modify or delete):
- Any file under `crates/hssk-*`, `crates/nexa-platform`, `crates/nexa-sdk`, `crates/nexa-tabular`, `crates/nexa-batch`, `crates/nexa-tool-hssk`, `crates/nexa-app`
- `config/`, `packaging/`, `.github/`, `tests/golden/`, `.gitignore`

## Git workflow

- Branch: `advisor/017c-cli-and-gui-shell`
- Conventional commits (e.g. `feat(nexa-cli,nexa-gui): add unified nexa CLI and workspace-first multi-tool GUI shell`).
- Do **not** push or open a PR unless instructed.

## Steps

### Step 1: Append frontends to `Cargo.toml` and implement `crates/nexa-cli`
1. Append `"crates/nexa-cli"` and `"crates/nexa-gui"` to `[workspace].members` in `Cargo.toml`.
2. Create `crates/nexa-cli/Cargo.toml` (`[[bin]] name = "nexa"`, deps: `nexa-app`, `nexa-sdk`, `nexa-platform`, `nexa-tool-hssk`, `anyhow`, `clap`, `rpassword`, `tokio`, `tracing`, `zeroize`; dev-deps: `tempfile`).
3. Implement `crates/nexa-cli/src/main.rs` and `crates/nexa-cli/src/tools/{mod.rs, hssk.rs}`:
   - Top-level `Commands`: `Tools`, `History { --tool, --workflow, --limit }`, `Hssk { command: HsskCommand }`.
   - `HsskCommand`: `Login`, `Logout`, `Modules`, `Template`, `Validate`, `Autofill`, `Run`, `Update`, `Delete` — using `AppRuntime::open(&settings)` so CLI never touches `SqliteStore` directly.
   - Add unit tests in `crates/nexa-cli/src/main.rs` verifying `Cli::try_parse_from` accepts `nexa tools`, `nexa history --tool hssk`, `nexa hssk modules`, `nexa hssk run -i f.xlsx` and rejects removed flat `nexa run -i f.xlsx` and `nexa login`.

**Verify**: `cargo check -p nexa-cli --offline && cargo clippy -p nexa-cli --all-targets -- -D warnings && cargo test -p nexa-cli` → exit 0, all CLI tests pass.

### Step 2: Implement `crates/nexa-gui` shared primitives, i18n, and tool plugin contracts
1. Create `crates/nexa-gui/Cargo.toml` (`[[bin]] name = "nexa-gui"`, deps: `nexa-app`, `nexa-sdk`, `nexa-platform`, `nexa-tool-hssk`, `anyhow`, `chrono`, `gpui-kit`, `jiff`, `open`, `rfd`, `serde_json`, `tokio`, `tokio-util`, `tracing`, `zeroize`; dev-deps: `tempfile`; Windows `winresource` build-dep) and `crates/nexa-gui/build.rs` (`../../packaging/assets/icon.ico`, `ProductName = "Nexa"`, `FileDescription = "Nexa — Modular Desktop Toolkit"`, `CompanyName = "Nexa"`).
2. Create `crates/nexa-gui/src/i18n/{mod.rs, keys.rs, vi.rs, en.rs}`:
   - Rebrand app strings (`HSSK Tools` → `Nexa`, `hssk.db` → `nexa.db`), replace `AboutOpenPortal` with `AboutOpenReleases` (for `AboutDialog`), add category titles for `ToolCategory` and `HsskSignInCta` / modal titles, and preserve all 33 golden message keys (`golden_vi_messages_and_typed_events_match_fixture` pointing at `../../tests/golden/vi_messages_golden.json`).
3. Create `crates/nexa-gui/src/shared/`:
   - `actions.rs`: `actions!(nexa, [...])` (rename `ChooseExcel` → `OpenFile`, `ValidateFile` → `ValidateAction`, `StartRun` → `StartAction`, `StopRun` → `StopAction`), `key_context("NexaWorkspace")`.
   - `assets.rs`: `NexaAssets` with `ASSET_SPONSOR_MOMO = "nexa/sponsor/momo.png"` (`include_bytes!("../../../../assets/sponsor/momo.png")`) and `ASSET_APP_ICON = "nexa/icon.png"` (`include_bytes!("../../../../packaging/assets/icon.png")`).
   - `async_bridge.rs`, `theme.rs`, `components/*` (`components/tab_strip.rs` migrates `WorkspaceTabState` and adds `evict_matching(&mut self, pred: impl FnMut(&T) -> bool, fallback: T) -> bool` to evict matching open tabs even when `open_tabs.len() == 1` and scrub back/forward history; `nav_rail.rs` renders dynamic `ToolCategory` sections using `ToolIcon` → verified `IconName` mapping, hiding empty categories).
   - `dialogs/{about.rs, legal.rs, sponsor.rs, support.rs}` (Nexa-branded; `about.rs` uses `RELEASES_PAGE_URL`; `support.rs` writes `"nexa-support-{}.zip"`).
4. Create `crates/nexa-gui/src/tools/mod.rs` implementing the exact `NavTarget` (including `NavTarget::ToolManager`), `ToolNavEntry`, `ToolStatusSlot`, `ToolCommand`, `HistoryArtifactRequest`, `ToolShellEvent`, `ShellEventSink`, `GuiToolInstance` (including default `supports_auth_dialog`, `open_auth_dialog`, `on_session_cleared`, and `on_tool_reset` lifecycle hooks), `GuiToolPlugin`, and `GuiToolRegistry` contracts from [017-nexa-multi-tool-platform.md](017-nexa-multi-tool-platform.md).

**Verify**: `cargo check -p nexa-gui --offline` (temporary stub `shell/`/`tools/hssk/` or proceed straight to Steps 3–4 before checking).

### Step 3: Implement tool-agnostic `crates/nexa-gui/src/shell/`
Implement `shell/{mod.rs, menus.rs, root.rs, terms_view.rs, workspace_shell.rs, history_view.rs, settings_view.rs, guide_view.rs, controllers/{history.rs, updater.rs}}` and `main.rs` with **zero** imports from `nexa_tool_hssk`:
- `root.rs`: `AppServices` opens `AppRuntime` (`nexa.db`), assembles `GuiToolRegistry` (registering `HsskGuiToolPlugin`), and manages `AppRootView<TermsView, WorkspaceShellView>` (`Nexa v{version}` window title, min size `960x660`).
- `menus.rs`: `"Nexa"` top-level menu (`MenuFile` dispatches `OpenFile`, `OpenReportsRoot`, `PurgeOldReports`).
- `terms_view.rs`: Nexa-branded Terms screen entering `WorkspaceShellView` directly on Accept.
- `workspace_shell.rs`:
  - Store `mounted_tools: BTreeMap<&'static str, Box<dyn GuiToolInstance>>` lazily (mount enabled tools on activation/auth request rather than mounting every plugin unconditionally at startup). Note: `017d` wires the full `ToolManagerView` and `NavRail` curation UX onto `NavTarget::ToolManager` (provide a minimal placeholder arm for `NavTarget::ToolManager` in `017c`).
  - Renders `TitlebarTabStrip` (+ tab picker listing all `GuiToolRegistry` entries + History/Settings/Guide), `NavRail` (sidebar header from active `GuiToolInstance` or quiet Nexa badge fallback), inset rounded main sheet (shell banners + active tool `render_banners` + active view), and `StatusBar` (active tool `left_items` + Sponsor | Theme + Language + active tool `right_items`).
  - Routes `OpenFile`, `ValidateAction`, `StartAction`, `StopAction`, `CopySelection`, and `on_drop::<ExternalPaths>` to active `GuiToolInstance`.
  - Guards unsaved leave via `guard_unsaved_leave`, tab/tool switches via `can_switch_away`, and window close by checking `is_busy(cx)` across **all** mounted `GuiToolInstance`s + `UpdaterController`.
- `history_view.rs`: cross-tool SQLite `RunHistory` with `Tool` filter dropdown + search, routing `LoadFailedRows` through `HistoryArtifactRequest` to the owning `GuiToolInstance`.
- `settings_view.rs`: General + Batch Defaults + Legal & Support (`AppSettings` / `UiSettings`).
- `guide_view.rs`: Nexa Core Guide + dynamic tabs per registered `NexaTool` and its `WorkflowDescriptor`s.

### Step 4: Implement `crates/nexa-gui/src/tools/hssk/` and verify workspace
Migrate and adapt HSSK's GUI capability under `crates/nexa-gui/src/tools/hssk/`:
- `mod.rs`: `HsskGuiToolPlugin` + `HsskGuiToolInstance` wiring `HsskSessionController`, `BatchWorkspaceView`, `account_switcher.rs`, `login_dialog.rs`, `supports_auth_dialog() -> true`, `open_auth_dialog`, `on_session_cleared` (marks `HsskSessionController` signed out), `on_tool_reset` (reloads `BatchWorkspaceView` from updated `UiSettings`), banners (profile-unavailable retry), status-bar slots (session TTL pill, Dry-run/Live safety pill, `hososuckhoe.com.vn` external `Link`), and `HistoryArtifactRequest` handler for `"hssk"`.
- `account_switcher.rs` & `login_dialog.rs`: modal `open_hssk_login_dialog` hosting pre-created `Entity<HsskLoginView>` inside `window.open_dialog(...)` with `Rc<Cell<bool>>` focus guard, dynamic `.keyboard(!busy).overlay_closable(!busy)`, and secret zeroization on cancel without clobbering an existing authenticated session on account switch.
- `login_view.rs` (modal-adapted — no `TitlebarTabStrip` or `.size_full()`), `batch_workspace.rs`, `module_config_panel.rs`, `results_panel.rs`, `confirm_production.rs`, `controllers/{session.rs, batch_job.rs}`.
- Run `cargo check --workspace --offline`, `cargo fmt --all -- --check`, `cargo clippy -p nexa-cli -p nexa-gui --locked --all-targets -- -D warnings`, `cargo test -p nexa-cli -p nexa-gui --locked`, and the shell isolation grep check.

**Verify**: `cargo check --workspace --offline && cargo fmt --all -- --check && cargo clippy -p nexa-cli -p nexa-gui --locked --all-targets -- -D warnings && cargo test -p nexa-cli -p nexa-gui --locked && ! grep -rn "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` → exit 0 on every command.

## Test plan

- `crates/nexa-cli/src/main.rs` (`#[cfg(test)]`): `cli_parses_namespaced_nexa_commands_and_rejects_flat_legacy_commands`, `format_tools_list`, `format_history_table`.
- `crates/nexa-gui/src/i18n/mod.rs` (`#[cfg(test)]`): `ALL_TEXT_KEYS` VI/EN exhaustiveness + 33-case `golden_vi_messages_and_typed_events_match_fixture`.
- `crates/nexa-gui/src/shared/assets.rs`: `NexaAssets` PNG & Lucide icon checks.
- `crates/nexa-gui/src/shared/dialogs/legal.rs`: Nexa legal tabs VI/EN checks (no Polar/refund/Chromium/`ledger.jsonl`).
- `crates/nexa-gui/src/tools/hssk/{confirm_production, batch_workspace, module_config_panel, login_view}.rs`: Cancel-default `ConfirmProductionPolicy`, `evaluate_start_readiness`, `coerce_record_values`, `validate_credentials_input` / `normalize_otp_input`.
- `crates/nexa-gui/src/shell/{menus, root, history_view, settings_view, workspace_shell}.rs` & `shared/components/tab_strip.rs`: macOS/non-macOS menus (`"Nexa"`), `build_main_window_options` (`"Nexa v2.0.0"`), `filter_history_entries` across multiple `tool_id`s, `PreferencesDirtyTracker`, `nav_target_element_id` + `NavTarget::Tool` tests, `evict_matching_closes_last_tab_and_scrubs_back_forward_history`, and a **unit test with a mock non-HSSK `GuiToolPlugin`** verifying `GuiToolRegistry` nav-entry grouping & `NavTarget` routing.
- **Verification command**: `cargo test -p nexa-cli -p nexa-gui --locked` → exit 0, all tests pass.

## Done criteria

- [ ] `Cargo.toml` and `Cargo.lock` include `nexa-cli` and `nexa-gui`.
- [ ] `cargo fmt --all -- --check` exits 0.
- [ ] `cargo clippy -p nexa-cli -p nexa-gui --locked --all-targets -- -D warnings` exits 0.
- [ ] `cargo test -p nexa-cli -p nexa-gui --locked` exits 0 (including all 33 golden VI/EN cases and `ALL_TEXT_KEYS`).
- [ ] `! grep -rn "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` exits 0 (shell is 100% tool-agnostic).
- [ ] `cargo run -p nexa-cli -- --help`, `cargo run -p nexa-cli -- tools`, and `cargo run -p nexa-cli -- hssk modules` exit 0.
- [ ] `plans/README.md` status row for `017c` updated to `DONE`.

## STOP conditions

Stop and report back (do not improvise) if:
- `gpui-kit 0.11` `window.open_dialog(...)` conflicts with `Entity<HsskLoginView>`'s `InputState` focus or `Tab` traversal (report exact compiler/runtime detail rather than hacking around focus traps).
- Any `IconName` mapped from `ToolIcon` does not exist in `gpui-kit 0.11`.
- Any file in `crates/nexa-gui/src/shell/` requires importing `nexa_tool_hssk`.
- Any verification command fails twice.

## Maintenance notes

- Post-build interactive desktop verification (Terms → Workspace without startup login, modal `HsskLoginDialog` preserving open tabs/files, Light/Dark theme, VI ↔ EN live toggle) is documented in `017e`'s Maintenance notes for human/GUI smoke testing after cutover.
- When adding a second GUI tool under `crates/nexa-gui/src/tools/<tool_id>/`, implement `GuiToolPlugin` + `GuiToolInstance` and register one line in `AppServices::build_gui_tools()` (`shell/root.rs`).
