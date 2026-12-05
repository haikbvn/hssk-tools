# Plan 017d: Implement Cross-Surface Tool Management (`nexa tools` CLI & `ToolManagerView` GUI)

> **Executor instructions**: Follow this plan step by step. Run every verification command and confirm the expected result before moving to the next step. If anything in the "STOP conditions" section occurs, stop and report — do not improvise. When done, update the status row for `017d` in `plans/README.md` — unless a reviewer dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat b04b468..HEAD -- Cargo.toml crates/nexa-cli crates/nexa-gui`
> Confirm Plans `017a`, `017b`, and `017c` have all landed cleanly (`nexa-platform::storage::tool_preferences`, `nexa_platform::lock::RunLock`, `NexaTool::auth_status`/`clear_session`, `nexa-app::ToolManagementService`, lazy `mounted_tools`, `WorkspaceTabState::evict_matching`, and `GuiToolInstance` auth/reset hooks are all present and passing) and compare "Current state" below against disk; on mismatch, treat it as a STOP condition.
>
> **Master architecture**: see [017-nexa-multi-tool-platform.md](017-nexa-multi-tool-platform.md).

## Status

- **Priority**: P1 (blocks `017e`)
- **Effort**: M
- **Risk**: MED (wires CLI `nexa tools` mutations + execution guards, `NavRail` Pinned/Order curation, and master–detail `ToolManagerView` while keeping `crates/nexa-gui/src/shell/` 100% tool-agnostic)
- **Depends on**: `plans/017c-cli-and-gui-shell.md`
- **Category**: direction / ui / dx
- **Planned at**: commit `b04b468`, 2026-12-05

## Why this matters

Adding `nexa-sdk` and lazy GUI mounting only solves compile-time modularity; users and operators also need a coherent way to discover, enable/disable, pin/reorder, inspect auth/capabilities of, and safely reset tools across both `nexa` CLI and `nexa-gui`. Without a unified curation surface backed by `ToolManagementService`, disabling a tool cannot protect CLI execution, stale `NavTarget` back/forward history entries can resurrect disabled tabs, and reset actions risk conflicting with `UiSettings` or touching audit/dedup SQLite tables.

## Decisions already made (do not relitigate)

1. **Dedicated `Manage Tools` workspace view (`NavTarget::ToolManager`):** Tool curation lives in a dedicated master–detail view (`crates/nexa-gui/src/shell/tool_manager_view.rs`), accessible from the `NavRail` **Workspace** group, the `+` titlebar tab menu, `Workspace → Manage Tools` app menu, and `Cmd+Shift+X` (macOS) / `Ctrl+Shift+X` (Windows/Linux) — never crammed into a `SettingsView` tab.
2. **Shared CLI + GUI enforcement:** `nexa tools [list|info|enable|disable|pin|reset]` and `ToolManagerView` mutate the same `nexa.db` `tool_preferences` table via `ToolManagementService`. Invoking `nexa <tool> ...` when disabled fails cleanly (`NexaError::ToolDisabled`) with a `nexa tools enable <id>` hint.
3. **Zero-enabled-tools allowed + full history scrubbing:** Users may disable every tool (including `hssk`). Disabling removes the tool from `NavRail` and `+`, closes its open tabs via `WorkspaceTabState::evict_matching` (scrubbing back/forward history so `<` Back never reopens it), and activates `NavTarget::ToolManager`.
4. **Reset syncs disk + in-memory `UiSettings`:** Calling `Reset Preferences` in `ToolManagerView` clears both SQLite `tool_kv` / `tool_preferences` / `catalog_cache` + `ui-settings.json` via `ToolManagementService::reset_tool` **and** updates `services.ui_settings` mutex (`u.tool_settings.remove(tool_id)`) + calls `instance.on_tool_reset(&updated_ui, window, cx)` so window-close saves never resurrect stale settings.
5. **Preserve all clinical/audit data:** Neither CLI `nexa tools reset` nor GUI **Reset Preferences…** ever modifies `ledger_entries`, `runs`, or user `mapping*.yaml` files.
6. **Strict shell isolation:** `crates/nexa-gui/src/shell/` (including `tool_manager_view.rs`) must **never** import `nexa_tool_hssk` or reference `hososuckhoe`; auth dialogs and reset reloads traverse `GuiToolInstance`.

## Current state

Expected state after `017a`–`017c` land:
- `crates/nexa-app/src/tool_management.rs`: `ToolManagementService`, `ManagedToolSnapshot`, `ToolResetScope`, `ToolResetSummary`, `MoveDirection` exposed on `AppRuntime::tool_manager()`.
- `crates/nexa-cli/src/main.rs`: `Commands::Tools` (list only) and `Commands::Hssk { command }`.
- `crates/nexa-gui/src/tools/mod.rs`: `NavTarget::ToolManager` variant exists; `GuiToolInstance` exposes `supports_auth_dialog`, `open_auth_dialog`, `on_session_cleared`, `on_tool_reset`.
- `crates/nexa-gui/src/shared/components/tab_strip.rs`: `WorkspaceTabState::evict_matching` exists.
- `crates/nexa-gui/src/shared/components/nav_rail.rs`: renders `ToolCategory` sections for all registered tools; no `Pinned` section or `tool_preferences` filtering/ordering yet.
- `crates/nexa-gui/src/shell/workspace_shell.rs`: holds lazy `mounted_tools` with a placeholder arm for `NavTarget::ToolManager`.

## Suggested executor toolkit

Read both normative GPUI Kit guides before authoring `tool_manager_view.rs` and updating `nav_rail.rs` / `workspace_shell.rs`:
- `/Users/hainguyen/.gemini/config/skills/gpui-kit/SKILL.md` (and `references/coding-guides.md` for `Entity<T>` vs `RenderOnce`, domain `ElementId`, `Switch` / `InputState` / `TabBar` / `DropdownMenu` / `Dialog` signatures)
- `/Users/hainguyen/.agents/skills/gpui-kit-design-guides/SKILL.md` (and `references/design-guides.md` for `cx.theme()` semantic tokens, no raw hex/non-hairline `px`, `Button` vs `Link`, surface selection vs left-edge bar, Cancel-focused destructive `Dialog`, keyboard focus & Escape)

Verified Lucide `IconName` variants already confirmed in the codebase (do not invent unverified icon names):
`SlidersHorizontal`, `Search`, `Lock`, `KeyRound`, `ShieldCheck`, `Settings`, `FolderOpen`, `BookOpen`, `RotateCcw`, `Trash`, `Copy`, `ArrowLeft`, `ArrowRight`, `Check`, `Close`, `ExternalLink`, `RefreshCw`, `Plus`, `Clock`, `Stethoscope`, `FileSpreadsheet`, `FileText`, `FileCheck`, `WandSparkles`, `Globe`, `Terminal`, `Table2`, `Download`, `Monitor`, `Sun`, `Moon`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Lint CLI & GUI | `cargo clippy -p nexa-cli -p nexa-gui --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Test CLI & GUI | `cargo test -p nexa-cli -p nexa-gui --locked` | exit 0, all tests pass |
| Shell isolation guard | `! grep -rn "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope** (create or modify only these paths):
- `crates/nexa-cli/src/**`
- `crates/nexa-gui/src/**`
- `plans/README.md` (status update on completion)

**Out of scope** (do NOT modify or delete):
- `crates/hssk-*`, `crates/nexa-platform`, `crates/nexa-sdk`, `crates/nexa-tabular`, `crates/nexa-batch`, `crates/nexa-tool-hssk`, `crates/nexa-app`
- `Cargo.toml`, `Cargo.lock`, `config/`, `packaging/`, `.github/`, `.gitignore`, `tests/golden/`

## Git workflow

- Branch: `advisor/017d-tool-management-cli-and-gui`
- Conventional commits (e.g. `feat(nexa-cli,nexa-gui): add cross-surface Tool Management CLI and GUI view`).
- Do **not** push or open a PR unless instructed.

## Steps

### Step 1: Expand `nexa tools` CLI and enforce disabled-tool guards (`crates/nexa-cli`)
1. Create `crates/nexa-cli/src/tools/manager.rs` and update `crates/nexa-cli/src/main.rs`:
   - Update `Commands::Tools { #[command(subcommand)] action: Option<ToolsAction> }` where `None` runs `ToolsAction::List { enabled: false, disabled: false }` so bare `nexa tools` continues to work.
   - Define `ToolsAction`:
     - `List { #[arg(long, conflicts_with = "disabled")] enabled: bool, #[arg(long, conflicts_with = "enabled")] disabled: bool }` — renders table (`ID`, `STATUS`, `PINNED`, `CATEGORY`, `AUTH`, `CLI`, `NAME`).
     - `Info { id: String }` — prints full details (`ToolDescriptor` fields, `AuthRequirement`, live `ToolAuthStatus`, `workflows`, `cached_catalog_count`, `kv_entry_count`, `config_dir`, `output_dir`).
     - `Enable { id: String }` & `Disable { id: String }` — call `runtime.tool_manager().set_enabled(&id, ...)`; surface clear message if `NexaError::AlreadyRunning` or `NexaError::UnknownTool`.
     - `Pin { id: String, #[arg(long)] unpin: bool }` — call `runtime.tool_manager().set_pinned(&id, !unpin)`.
     - `Reset { id: String, #[arg(long)] cache: bool, #[arg(long)] preferences: bool, #[arg(long)] session: bool, #[arg(long)] all: bool, #[arg(long)] yes: bool }`:
       - If `--all` is passed: set `cache = true, preferences = true, session = true`.
       - Else if none of `--cache`/`--preferences`/`--session` are passed: default to `ToolResetScope::default_safe()` (`cache: true, preferences: true, session: false`).
       - If `scope.session && !yes`: prompt interactively `[y/N]` on TTY, or refuse cleanly with non-zero exit if stdin is non-TTY without `--yes`.
       - Print deleted counts (`catalogs`, `kv entries`, `preferences_reset`, `session_cleared`) and explicitly note that `ledger_entries` and `runs` history were preserved.
   - At the dispatch entry for `Commands::Hssk` (and any future `Commands::<Tool>`), call `runtime.tool_manager().ensure_enabled("hssk")?`. When disabled, print `Error: tool 'hssk' is disabled; run 'nexa tools enable hssk' to enable it` to `stderr` and return `ExitCode::FAILURE`.

**Verify**: `cargo clippy -p nexa-cli --locked --all-targets -- -D warnings && cargo test -p nexa-cli --locked` → exit 0.

### Step 2: Wire `OpenToolManager` actions, menus, i18n, and `NavRail` curation (`crates/nexa-gui`)
1. `crates/nexa-gui/src/shared/actions.rs`:
   - Add `OpenToolManager` to `gpui_kit::actions!(nexa, [...])`.
   - Bind `"cmd-shift-x"` (macOS) / `"ctrl-shift-x"` (Windows/Linux) to `OpenToolManager` in `Some("NexaWorkspace")` (updating the `app_key_bindings` count assertion in unit tests). Never use `"secondary-*"`.
2. `crates/nexa-gui/src/i18n/{keys.rs, vi.rs, en.rs}`:
   - Add bilingual VI/EN keys for Manage Tools (`NavToolManager`, filter tabs `ToolMgrTabAll`/`Enabled`/`Disabled`/`Pinned`, search placeholder, category dropdown, inspector sections `Capabilities & Workflows`, `Authentication`, `Maintenance & Reset`, buttons `Open`, `Pin`/`Unpin`, `Move Up in Sidebar`, `Move Down in Sidebar`, `Clear Cache`, `Reset Preferences…`, `Sign Out`, confirmation dialog copy naming tool + preserving ledger/history, busy-tool tooltip, empty-tools state, and `HistNoticeToolDisabled` + `HistBtnEnableAndLoad`). Preserve all 33 `vi_messages_golden.json` keys.
3. `crates/nexa-gui/src/shared/components/nav_rail.rs`:
   - Update `build_workspace_nav_sections` to accept `&[ManagedToolSnapshot]` (or `&ToolManagementService` + `&GuiToolRegistry` + busy tool set):
     - Build optional top **`Pinned` (`Đã ghim`)** `NavRailSection` when ≥1 **enabled** tool has `pinned == true`.
     - Build non-empty `ToolCategory` sections containing remaining **enabled** & **unpinned** tools ordered by `(sort_order, registration_idx)` (ensuring every `NavTarget` appears at most once in `NavRail`, keeping `ElementId` and `aria_selected` unique).
     - Append **Manage Tools** (`ElementId::Name("nav-tool-manager".into())`, `IconName::SlidersHorizontal`) alongside **History** (`nav-history`) and **Settings** (`nav-settings`) in the Workspace/Tools utility section.
4. `crates/nexa-gui/src/shell/menus.rs`:
   - Add `OpenToolManager` item (`Manage Tools` / `Quản lý công cụ`) under the Workspace/View menu.

**Verify**: `cargo fmt --all -- --check` (or proceed straight after Step 3 if `nav_rail` signature changes alongside `workspace_shell.rs`).

### Step 3: Implement master–detail `ToolManagerView` and `WorkspaceShellView` coordination (`crates/nexa-gui/src/shell/`)
1. Create `crates/nexa-gui/src/shell/tool_manager_view.rs` (`Entity<ToolManagerView>` emitting `ToolManagerEvent`, zero imports from `nexa_tool_hssk`):
   - **Pure filter/selection helpers** (unit-tested independently): `ToolFilterTab::{All, Enabled, Disabled, Pinned}` and `filter_managed_tools(snapshots, tab, category_filter, query)` matching case-insensitively across `tool_id`, `cli_command`, `display_name`, `description`, and workflow names/IDs.
   - **`ToolManagerEvent`**: `OpenTool { tool_id, workflow_id }`, `ToggleEnabled { tool_id, enabled }`, `TogglePinned { tool_id, pinned }`, `MoveInSidebar { tool_id, dir: MoveDirection }`, `OpenAuthDialog(String)`, `SignOutTool(String)`, `ClearCache(String)`, `ResetPreferences { tool_id, clear_session: bool }`, `OpenGuide(String)`, `OpenConfigFolder(PathBuf)`.
   - **Layout & `gpui-kit` adherence**:
     - Header bar with page title, enabled/total summary (`· {enabled} enabled of {total}`), `Input::new(&search_input)` (`IconName::Search`, `.clean_on_escape()`), segmented `TabBar` (`All` | `Enabled` | `Disabled` | `Pinned`), and Category filter `Button::new(...).secondary().compact().small().dropdown_caret(true).dropdown_menu(...)`.
     - Left master list (scroll container, domain `ElementId::Name(format!("tool-row-{id}").into())`, keyboard Up/Down/Enter navigation): selected surface fill (`theme.sidebar_accent`, no left-edge border), fixed icon slot (`ToolIcon` → verified `IconName`), tool title, neutral `Pinned` marker if pinned, muted 1-line description, and immediate `Switch::new(ElementId::Name(format!("tool-switch-{id}").into())).checked(tool.enabled)` (`.disabled(is_busy)` with tooltip explaining an active job is running).
     - Right detail inspector (`EmptyState` if filter matches 0 items):
       - Identity + action row: `Open` `Button` (default variant, disabled when `!tool.enabled`), `Pin` / `Unpin` `Button` (outline/secondary), overflow `DropdownMenu` containing `Move Up in Sidebar` / `Move Down in Sidebar` (disabled per `can_move_in_sidebar`), `Open User Guide`, `Open Config Folder`.
       - **Capabilities & Workflows** block: `Category`, `Offline/Network`, `CLI: nexa <cli>` with `Copy` icon button, and workflow rows with `Open` button when enabled.
       - **Authentication** block (only rendered for `AuthRequirement::Provider`): provider name, live `ToolAuthStatus` status badge + masked identity/org/TTL, and **Sign In… / Switch Account…** (`Sign Out` secondary button when `Authenticated`/`Expired`).
       - **Maintenance & Reset** block: cached catalog & KV counts + **Clear Cache** `Button` + **Reset Preferences…** `Button` opening a Cancel-focused confirmation `Dialog` (`"Reset {Tool} preferences?"`, optional Checkbox `"Also sign out saved account"` when `AuthRequirement::Provider`, explicit note that ledger & run history are preserved, Cancel default/primary-safe or Escape dismissible, Reset button `.danger()`).
2. Wire `ToolManagerView` into `crates/nexa-gui/src/shell/workspace_shell.rs`:
   - Startup target selection: pick first **enabled** tool by sidebar order, or `NavTarget::ToolManager` when 0 tools are enabled (`WorkspaceTabState::new`).
   - `+` titlebar dropdown lists only **enabled** tools ordered by snapshot order plus `Manage Tools`, `History`, `Settings`, `Guide`.
   - Add `Manage Tools` (`tool-manager`) routing in `nav_target_element_id`, `tab_meta`, `render_active_page`, and `OpenToolManager` action handler.
   - Handle every `ToolManagerEvent`:
     - `ToggleEnabled(false)`: check `!is_tool_busy(id, cx)`, persist `set_enabled(id, false)`, if mounted call `persist_state(cx)` + `stop_all(cx)` and remove from `mounted_tools`, call `tab_state.evict_matching(|t| matches!(t, NavTarget::Tool { tool_id, .. } if tool_id == id), NavTarget::ToolManager)`, refresh `tool_manager_view`, call `cx.notify()`.
     - `TogglePinned` / `MoveInSidebar`: persist via `tool_manager()` and call `tool_manager_view.update(cx, |v, cx| v.refresh(cx))`.
     - `OpenAuthDialog(tool_id)`: ensure enabled + lazily mount tool if needed, then call `instance.open_auth_dialog(window, cx)`. Refresh `tool_manager_view` when `ToolShellEvent::StateChanged` fires!
     - `SignOutTool(tool_id)`: call `tool_manager().reset_tool(tool_id, ToolResetScope { cache: false, preferences: false, session: true })`, invoke `instance.on_session_cleared(window, cx)` if mounted, refresh `tool_manager_view`.
     - `ResetPreferences { tool_id, clear_session }`: guard `!is_tool_busy`, call `tool_manager().reset_tool(tool_id, ...)`, update `services.ui_settings` mutex (`u.tool_settings.remove(tool_id)`), clone updated `UiSettings`, invoke `instance.on_tool_reset(&updated_ui, window, cx)` if mounted, refresh `tool_manager_view`.
     - `HistoryArtifactRequest` for a disabled tool: surface an `ErrorBannerKind::Info` shell banner with an **Enable & Load** `BannerAction` button instead of silently ignoring or crashing.

**Verify**: `cargo fmt --all -- --check && cargo clippy -p nexa-cli -p nexa-gui --locked --all-targets -- -D warnings` → exit 0, 0 warnings.

### Step 4: Add CLI & GUI Tool Management tests and verify shell isolation
1. Add tests listed in **Test plan** across `crates/nexa-cli` and `crates/nexa-gui`.
2. Run formatting, lints, full CLI & GUI tests, and the shell isolation grep guard.

**Verify**: `cargo fmt --all -- --check && cargo clippy -p nexa-cli -p nexa-gui --locked --all-targets -- -D warnings && cargo test -p nexa-cli -p nexa-gui --locked && ! grep -rn "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` → exit 0 on every command.

## Test plan

- `crates/nexa-cli/src/main.rs` (`#[cfg(test)]`):
  - Extend `cli_parses_namespaced_nexa_commands_and_rejects_flat_legacy_commands` to cover `nexa tools` (bare `None` = list), `nexa tools list --disabled`, `nexa tools info hssk`, `nexa tools enable hssk`, `nexa tools disable hssk`, `nexa tools pin hssk --unpin`, and `nexa tools reset hssk --cache --session --yes`.
  - Add temp-dir `AppRuntime` test verifying `ensure_enabled("hssk")` returns `Err(NexaError::ToolDisabled { .. })` after `set_enabled("hssk", false)` and succeeds again after `set_enabled("hssk", true)`.
- `crates/nexa-gui/src/shared/actions.rs`: update `app_key_bindings_parse_for_mac_and_non_mac` for `OpenToolManager` (`14` bindings).
- `crates/nexa-gui/src/shared/components/nav_rail.rs` (`#[cfg(test)]`): verify `build_workspace_nav_sections` places pinned enabled tools in top **`Pinned`** section (deduplicated from category sections), hides disabled tools, preserves `sort_order`, and always keeps **Manage Tools**, **History**, and **Settings** accessible.
- `crates/nexa-gui/src/shell/tool_manager_view.rs` (`#[cfg(test)]`): unit-test `filter_managed_tools` across search queries (ID/name/CLI/workflow), `ToolFilterTab::{All, Enabled, Disabled, Pinned}`, and `ToolCategory` filters.
- `crates/nexa-gui/src/i18n/mod.rs`: `ALL_TEXT_KEYS` VI/EN exhaustiveness + 33-case `golden_vi_messages_and_typed_events_match_fixture`.
- **Verification command**: `cargo test -p nexa-cli -p nexa-gui --locked` → exit 0, all tests pass.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0.
- [ ] `cargo clippy -p nexa-cli -p nexa-gui --locked --all-targets -- -D warnings` exits 0.
- [ ] `cargo test -p nexa-cli -p nexa-gui --locked` exits 0 (including `nexa tools` CLI tests, `NavRail` curation tests, `ToolManagerView` filter tests, `ALL_TEXT_KEYS`, and 33 golden cases).
- [ ] `! grep -rn "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` exits 0 (`shell/` remains 100% tool-agnostic).
- [ ] `cargo run -p nexa-cli -- tools --help` and `cargo run -p nexa-cli -- tools info hssk` exit 0.
- [ ] `plans/README.md` status row for `017d` updated to `DONE`.

## STOP conditions

Stop and report back (do not improvise) if:
- Any `nexa_platform` / `nexa_sdk` / `nexa_app` Tool Management API assumed in Current state is missing or differs in signature from `017a`–`017c`.
- `gpui-kit 0.11` `Switch` or `Dialog` inside `ToolManagerView` lacks a builder used here (verify against `crates/nexa-gui` existing uses instead of inventing APIs).
- Any file in `crates/nexa-gui/src/shell/` requires importing `nexa_tool_hssk`.
- Any verification command fails twice.

## Maintenance notes

- When registering additional built-in tools in future updates, newly discovered tools require no seed migration in `nexa.db` because missing `tool_preferences` rows default to `enabled = true, pinned = false`.
- Scrutinize `WorkspaceShellView::apply_tool_reset` in review to confirm in-memory `services.ui_settings` stays synchronized with `ToolManagementService::reset_tool`'s disk mutation.
