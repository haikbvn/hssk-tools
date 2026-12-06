# Plan 019: Standardize Page Headers, Unify Tab Grammar, Hide Unsupported Modes & Embed Inline Tool Guide

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `019`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 97801d2..HEAD -- crates/nexa-gui`
> Execute **after Plan 018** has landed (`018` modifies `BatchWorkspaceView::render_band1_header` and `nav_rail.rs`). Verify every "Current state" excerpt below matches disk before editing; on a mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1 (blocks `020`, `021`)
- **Effort**: M
- **Risk**: MED (touches headers & tab bars across all 5 main views + `BatchWorkspaceTab` state/config discard guard)
- **Depends on**: `plans/018-shell-chrome-brand-tabs-and-alignment.md`
- **Category**: ui / ux
- **Planned at**: commit `97801d2` (+ uncommitted 26-file `nexa-gui` baseline), `2026-12-06`

## Why this matters

Across the five main workspace views (*HSSK Batch Workspace*, *Run History*, *Settings*, *Tool Manager*, and *User Guide*), top chrome currently follows three incompatible conventions:

1. **Inconsistent Header Row 1**: *Tool Manager* (`L1410-1413`) and *Guide* (`L304-307`) render a bright `theme.primary` icon; *History* (`L871-884`), *Settings* (`L1104-1110`), and *HSSK* (`L1347-1355`) render no leading icon. *Guide* prefixes `"Nexa — "` (`GuideTitle`), while *Settings* repeats `"Settings › General"` even though `"General"` is highlighted immediately below.
2. **Three competing tab components**: *HSSK Band 2* uses custom `PillTabBar` (`batch_workspace.rs:1463-1486`), *History* and *Tool Manager* use `TabBar::segmented()`, and *Settings* / *Guide* use `TabBar::underline()`. Under GPUI Kit Design Guides, mode/section navigation belongs in `TabBar::underline()`, while `TabBar::segmented()` belongs strictly to list/collection filter bars.
3. **Disabled dead-end "Update" tab**: `HealthCheckupModule::capabilities()` sets `supports_update: false`, yet Band 2 renders a permanently disabled `Update` tab with no explanation.
4. **Redundant "Choose Excel…" button**: Once a workbook is loaded (`has_file`), Band 1 shows `ws-choose-excel` even though Band 3's `DropZone` right below is already click-to-browse + drop-enabled (alongside `Recent` and `⌘O`/`Ctrl+O`).
5. **Tool Guide kicks users out of the workspace**: Clicking `Guide` in Band 1 opens a separate top-level `NavTarget::Guide` tab instead of showing tool instructions directly on the tool's page.

## Decisions already made (do not relitigate)

1. **Inline `Guide` tab inside the tool's own tab bar (`Create` | `Delete` | `Config` | `Guide`)**: Locked with project owner (`2026-12-06`). Remove the separate `Guide` button from Band 1 while keeping the global *User Guide* in the sidebar *Help & Legal* section.
2. **Hide unsupported module modes cleanly**: Only render mode tabs whose `ModuleCapabilities` flag (`supports_create`, `supports_update`, `supports_delete`) is `true`. Future modules enabling `supports_update: true` automatically surface the `Update` tab.
3. **Keep `Choose Excel…` on the empty hero card; remove Band 1's duplicate `Choose Excel…` once a file is loaded**: Add a clear tooltip on `DropZone` explaining click-or-drop switching so keyboard/pointer discoverability stays intact.
4. **Two clear tab grammars**: `TabBar::underline()` for primary view/mode switching (`BatchWorkspace`, `SettingsView`, `GuideView`); `TabBar::segmented()` strictly for filter controls (`HistoryView`, `ToolManagerView`). Keep `PillTabBar` (`shared/components/pill_tabs.rs`) for `ResultsPanel`'s compact sub-bar tabs (`Results table` / `Engine logs`) and `TermsView`.
5. **Restrained neutral Header Row 1 icons**: Use `theme.muted_foreground` for page-header leading icons (reserving `theme.primary` for the primary CTA).

## Current state

- `crates/nexa-gui/src/shell/history_view.rs:858-897`: custom Header Row 1 (`h_10`, no icon, title + `count_summary`, trailing `hist-refresh` button); Row 2 (`hist-scope-tabs` `TabBar::segmented()`).
- `crates/nexa-gui/src/shell/tool_manager_view.rs:1400-1427`: custom Header Row 1 (`h_10`, `IconName::SlidersHorizontal` in `theme.primary`, title + `summary_text`); Row 2 (`tool-mgr-filter-tabs` `TabBar::segmented()`).
- `crates/nexa-gui/src/shell/settings_view.rs:1078-1126`: custom Header Row 1 (`h_10`, no icon, `"Settings › <active_tab>"` breadcrumb, trailing `settings-restore-defaults`); Row 2 (`TabBar::underline()`).
- `crates/nexa-gui/src/shell/guide_view.rs:245-326`: custom Header Row 1 (`h_10`, `IconName::BookOpen` in `theme.primary`, `GuideTitle` = `"Nexa — User Guide"`, `GuideSubtitle`); Row 2 (`TabBar::underline()`); body renders `GuideSection` cards inline (`L257-286`).
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`:
  - `L52-56`: `pub enum WorkspaceTab { Mode(BatchMode), Config }`.
  - `L1327-1407` (updated by Plan 018 to hold the trailing `account_pill`): renders `module_title`, `ws-choose-excel` + `ws-template` (when `show_file_actions`), `ws-module-guide`, and trailing `account_pill`.
  - `L1409-1514` (`render_band2_mode_and_stepper`): renders all 3 `BatchMode` `PillTabItem`s regardless of `caps.supports_*`, plus `Config`, alongside `SafetyStepper`.
  - `L1750-1767`: constructs `DropZone::new(...)` without a tooltip.
  - `L2551-2627`: renders `ConfigPanel` vs `HeroEmptyState` vs loaded workbench (`Band 3` + `Band 4` + `ResultsPanel`).
- `crates/nexa-gui/src/tools/hssk/module_config_panel.rs:41-53`:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum PendingConfigDiscard {
      Mode(BatchMode),
      Nav(NavTarget),
  }
  ```
- `crates/nexa-tool-hssk/src/tool.rs` & `health_checkup/mod.rs`: `HsskTool::new().user_guide(lang)` (`&'static [GuideSection]`) and `HealthCheckupModule.user_guide(lang)` (`&'static [GuideSection]`) are already implemented and public via `nexa_sdk::NexaTool` / `nexa_tool_hssk::ClinicalModule`.
- `gpui-component 0.11.0` `TabBar::underline()`: renders its own bottom `border_b_1().border_color(cx.theme().border)` and places `.suffix(...)` at the trailing edge of the tab strip (`tab_bar.rs:666-679, 760`).

## Suggested executor toolkit

Read before editing:
- `/Users/hainguyen/.gemini/config/skills/gpui-kit/SKILL.md`
- `/Users/hainguyen/.agents/skills/gpui-kit-design-guides/SKILL.md`

Verified `IconName` variants: `Stethoscope`, `Clock`, `Settings`, `BookOpen`, `SlidersHorizontal`, `FilePlus`, `Pencil`, `Trash`, `FileSpreadsheet`, `RotateCcw`, `FolderOpen`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Lint GUI | `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Full lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| GUI tests | `cargo test -p nexa-gui --locked` | exit 0, all tests pass (including i18n parity) |
| Shell isolation guard | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |
| Token hygiene guard | `! grep -rnE "\brgb\(\|\bhsla\(" crates/nexa-gui/src/ --exclude=theme.rs` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-gui/src/shared/components/page_header.rs` (create)
- `crates/nexa-gui/src/shared/components/guide_sections.rs` (create)
- `crates/nexa-gui/src/shared/components/mod.rs`
- `crates/nexa-gui/src/shared/components/drop_zone.rs`
- `crates/nexa-gui/src/shell/history_view.rs`
- `crates/nexa-gui/src/shell/settings_view.rs`
- `crates/nexa-gui/src/shell/guide_view.rs`
- `crates/nexa-gui/src/shell/tool_manager_view.rs`
- `crates/nexa-gui/src/tools/hssk/module_config_panel.rs`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
- `crates/nexa-gui/src/i18n/{keys.rs,en.rs,vi.rs}`
- `plans/README.md` (status update on completion)

**Out of scope** (do NOT modify):
- `crates/nexa-tool-hssk/*`, `crates/nexa-sdk/*`, `crates/nexa-platform/*`, `crates/nexa-app/*`, `crates/nexa-cli/*`
- `crates/nexa-gui/src/shared/theme.rs`, `crates/nexa-gui/src/shared/components/error_banner.rs`
- `crates/nexa-gui/src/tools/hssk/results_panel.rs`
- `tool_manager_view.rs` Pin/More-Actions/Directory rows (handled separately in Plan 021)

## Git workflow

- Work on current branch or `advisor/019-unified-page-headers-tabs-and-inline-tool-guide`.
- Commit only after all verification gates pass, unless instructed otherwise.

## Steps

### Step 1: Add `PageHeader`, `render_guide_sections`, `DropZone::tooltip`, and i18n keys

1. Create `crates/nexa-gui/src/shared/components/page_header.rs`:
   - `#[derive(IntoElement)] pub struct PageHeader`:
     - Fields: `icon: IconName`, `title: SharedString`, `meta: Option<SharedString>`, `trailing: Option<AnyElement>`.
     - Render (`h_10`, `flex_shrink_0`, `px_4`, `items_center`, `justify_between`, `gap_3`, `border_b_1`, `border_color(theme.border)`):
       - Left cluster (`h_flex().flex_1().min_w_0().items_center().gap_2()`):
         - `Icon::new(self.icon).with_size(Size::Small).text_color(theme.muted_foreground).flex_shrink_0()`
         - `div().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child(self.title)`
         - Optional `.when_some(self.meta, |row, meta| row.child(div().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(meta)))`
       - Optional trailing (`self.trailing`): rendered directly in `h_flex().items_center().gap_1p5().flex_shrink_0()`.
2. Create `crates/nexa-gui/src/shared/components/guide_sections.rs`:
   - Define `pub fn render_guide_sections(sections: &[GuideSection], empty_title: &'static str, cx: &App) -> AnyElement`:
     - Uses `v_flex().w_full().max_w(rems(47.5)).mx_auto().gap_3()`.
     - When `sections.is_empty()`, returns `EmptyState::new(IconName::BookOpen, empty_title)` inside `.min_h_64()`.
     - Otherwise renders the card list (`p_4`, `gap_2`, `rounded(radius_lg)`, `border_1`, `border_color(theme.border)`, `bg(recessed_bg(theme))`, `theme.primary` semibold heading, `theme.foreground` body `line_height(relative(1.65))`) matching existing `guide_view.rs:257-285`.
   - Export both in `crates/nexa-gui/src/shared/components/mod.rs`.
3. Update `crates/nexa-gui/src/shared/components/drop_zone.rs`:
   - Add `tooltip: Option<SharedString>` field + `pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self`.
   - In `DropZone::render`, attach `.when_some(tooltip, |this, tip| this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))` (import `Tooltip`).
4. Add i18n key `TipDropZoneSwitch` to `crates/nexa-gui/src/i18n/{keys.rs,en.rs,vi.rs}` (and register it in `ALL_TEXT_KEYS` in `keys.rs`!):
   - EN: `"Click or drop an Excel file to switch workbook"`
   - VI: `"Nhấp hoặc kéo thả file Excel để đổi tệp"`

**Verify**: `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` → exit 0.

### Step 2: Standardize Header Row 1 across the 4 shell views

1. `crates/nexa-gui/src/shell/history_view.rs`:
   - Replace the manual Header Row 1 (`L857-897`) with:
     ```rust
     PageHeader::new(IconName::Clock, tr(lang, TextKey::HistoryTitle))
         .meta(self.count_summary(visible_count))
         .trailing(refresh_btn)
     ```
2. `crates/nexa-gui/src/shell/tool_manager_view.rs`:
   - Replace Header Row 1 (`L1400-1427`) with:
     ```rust
     PageHeader::new(IconName::SlidersHorizontal, tr(lang, TextKey::NavToolManager))
         .meta(self.summary_text())
     ```
   - (Keep Row 2 `TabBar::segmented()` + Search + Category dropdown intact.)
3. `crates/nexa-gui/src/shell/settings_view.rs`:
   - Replace `header_title = format!("{} › {}", ...)` + manual Header Row 1 (`L1078-1124`) with:
     ```rust
     PageHeader::new(IconName::Settings, tr(lang, TextKey::SettingsTitle))
         .when(show_restore, |h| h.trailing(restore_btn))
     ```
4. `crates/nexa-gui/src/shell/guide_view.rs`:
   - Replace Header Row 1 (`L294-324`) with:
     ```rust
     PageHeader::new(IconName::BookOpen, tr(lang, TextKey::MenuUserGuide))
         .meta(tr(lang, TextKey::GuideSubtitle))
     ```
   - Replace the duplicated inline `body_inner` builder (`L246-286`) with `render_guide_sections(sections, tr(lang, TextKey::GuideEmptyTool), cx)`.

**Verify**: `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` → exit 0.

### Step 3: Unify `BatchWorkspaceView` Header, `TabBar::underline()` modes, hidden unsupported Update, and inline `Guide` tab

1. In `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`:
   - Update `WorkspaceTab`:
     ```rust
     #[derive(Debug, Clone, Copy, PartialEq, Eq)]
     pub enum WorkspaceTab {
         Mode(BatchMode),
         Config,
         Guide,
     }
     ```
   - Add pure helper `pub fn visible_workspace_tabs(caps: &ModuleCapabilities) -> Vec<WorkspaceTab>`:
     - Push `WorkspaceTab::Mode(BatchMode::Create)` if `caps.supports_create`.
     - Push `WorkspaceTab::Mode(BatchMode::Update)` if `caps.supports_update`.
     - Push `WorkspaceTab::Mode(BatchMode::Delete)` if `caps.supports_delete`.
     - Push `WorkspaceTab::Config` and `WorkspaceTab::Guide`.
   - Also check `BatchJobController::batch_mode()` fallback: ensure if an old `HsskUiSettings.mode` had `RunMode::Update` on a module where `!caps.supports_update`, `BatchWorkspaceView` clamps/switches safely to the first supported mode or does not get stuck out-of-bounds (`selected_index`).
2. In `crates/nexa-gui/src/tools/hssk/module_config_panel.rs` + `batch_workspace.rs`:
   - Add `Guide` variant (or `Tab(WorkspaceTab)` / `PendingConfigDiscard::Guide`) to `PendingConfigDiscard` so leaving a dirty `Config` tab for `Guide` triggers the same Discard/Save prompt as switching modes.
   - Update `BatchWorkspaceView` `sub_config` handler (`L349-360`) to switch to `WorkspaceTab::Guide` when `DiscardConfirmed(PendingConfigDiscard::Guide)` arrives.
3. Update `render_band1_header` in `batch_workspace.rs`:
   - Use `PageHeader::new(IconName::Stethoscope, module_title).trailing(...)`.
   - **Remove** `ws-choose-excel` button and **remove** `ws-module-guide` button (also remove `BatchWorkspaceEvent::OpenModuleGuide` if no other caller remains — verify via `grep -rn "OpenModuleGuide" crates/`!).
   - Keep `ws-template` (`Template…`, `.when(show_file_actions, ...)`) followed by `Separator::vertical().h_4()` (only when `show_file_actions` is true so there is never a dangling separator!) and the top-right `account_pill` added by Plan 018.
4. Update `render_band2_mode_and_stepper` in `batch_workspace.rs`:
   - Build `tabs = visible_workspace_tabs(&caps)`.
   - Compute `selected_ix = tabs.iter().position(|t| *t == active_tab).unwrap_or(0)`.
   - Build `TabBar::new("ws-mode-tabs").underline().with_size(Size::Small).w_full().px_4().selected_index(selected_ix)`:
     - Each `WorkspaceTab` maps to `(label, icon)`:
       - `Mode(Create)` → `(TextKey::ModeCreate, IconName::FilePlus)`
       - `Mode(Update)` → `(TextKey::ModeUpdate, IconName::Pencil)`
       - `Mode(Delete)` → `(TextKey::ModeDelete, IconName::Trash)`
       - `Config` → `(TextKey::TabModuleConfig, IconName::SlidersHorizontal)`
       - `Guide` → `(TextKey::NavGuide, IconName::BookOpen)`
     - Add each child as `Tab::new().prefix(Icon::new(icon).with_size(Size::XSmall)).label(tr(lang, label_key)).disabled(busy)`.
     - Wire `.on_click(...)` resolving `tabs.get(*ix)`:
       - If dirty `Config` and target is `Mode(m)` or `Guide`, call `prompt_discard_for(...)`.
       - If `Mode(m)`, call `switch_to_mode(m, cx)`.
       - If `Config`, open config panel and call `on_opened(window, cx)`.
       - If `Guide`, set `self.active_tab = WorkspaceTab::Guide; cx.notify()`.
     - Chain `.when(show_stepper, |tb| tb.suffix(div().flex_shrink_0().pr_2().child(stepper)))` so the safety stepper aligns cleanly on the right of the underline tab strip just as before, while `TabBar::underline()` owns the single bottom hairline border.
5. Update `BatchWorkspaceView::render` and command/drop guards (`L2551-2627`, `L734-807`):
   - Handle `WorkspaceTab::Guide`:
     - Render scrollable container `div().id("ws-inline-guide-scroll").flex_1().min_h_0().overflow_y_scrollbar().child(div().px_6().py_5().child(render_guide_sections(&combined_sections, tr(lang, TextKey::GuideEmptyTool), cx)))` combining `HsskTool::new().user_guide(lang)` + `active_module.user_guide(lang)`. (Import `nexa_sdk::NexaTool` + `HsskTool` from `nexa_tool_hssk` — safe inside `tools/hssk/`, NEVER in `shell/`!).
     - Ensure `choose_excel`, `make_excel_template`, `start_validate`, `request_start_run` guard `matches!(self.active_tab, WorkspaceTab::Mode(_))` instead of only `!= WorkspaceTab::Config` (so `Guide` behaves just like `Config`: read-only docs view, and dropping an `.xlsx` onto `Guide` switches back to the active `BatchMode` tab and loads the workbook).
   - Pass `.tooltip(tr(lang, TextKey::TipDropZoneSwitch))` onto `DropZone` inside `render_band3_workbook_strip`.

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked` → exit 0.

## Test plan

1. Add unit test `visible_workspace_tabs_hides_unsupported_modes_and_appends_config_guide` in `batch_workspace.rs` verifying `ModuleCapabilities { supports_create: true, supports_update: false, supports_delete: true, .. }` produces `[Mode(Create), Mode(Delete), Config, Guide]`, while `supports_update: true` includes `Mode(Update)` in order.
2. Add helper/unit test `hssk_inline_guide_combines_tool_and_module_sections` verifying non-empty bilingual `GuideSection` output.
3. Run existing i18n completeness tests (`ALL_TEXT_KEYS`) + `guide_view`, `settings_view`, `history_view`, `tool_manager_view` unit tests via `cargo test -p nexa-gui --locked`.

## Done criteria

All must hold:
- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0 with 0 warnings
- [ ] `cargo test -p nexa-gui --locked` exits 0
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] `! grep -rnE "\brgb\(\|\bhsla\(" crates/nexa-gui/src/ --exclude=theme.rs` exits 0
- [ ] `grep -rn "ws-choose-excel\|ws-module-guide" crates/nexa-gui/src/` exits 1 (0 matches)
- [ ] `plans/README.md` status row for `019` updated to `DONE`

## STOP conditions

Stop and report back if:
- Any "Current state" excerpt differs from live files (drift check mismatch).
- `TabBar::underline().suffix(stepper)` overflows or hides tabs at `960px` width — report exact measurement constraint instead of truncating safety labels silently.
- Verification fails twice after a reasonable fix attempt.

## Maintenance notes

- Global `User Guide` (`shell/guide_view.rs`) continues to render Nexa's Core Guide plus dynamic `NexaTool` tabs for cross-tool discovery; HSSK's inline `Guide` tab uses the exact same `GuideSection` sources via `render_guide_sections` so docs never drift between surfaces.
- Note that `PillTabBar` in `shared/components/pill_tabs.rs` remains in use by `ResultsPanel` (`Results table` / `Engine logs`) and `TermsView`.
