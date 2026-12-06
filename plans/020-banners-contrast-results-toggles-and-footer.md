# Plan 020: Fix Banner Button Contrast, Deduplicate Banners, Remove Broken Validation CTA, Fix Results Toggles & Footer Overflow

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `020`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 97801d2..HEAD -- crates/nexa-gui`
> Execute **after Plan 019** has landed (`019` modifies `batch_workspace.rs`). Verify every "Current state" excerpt below matches disk before editing; on a mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1
- **Effort**: S–M
- **Risk**: LOW
- **Depends on**: `plans/019-unified-page-headers-tabs-and-inline-tool-guide.md` (can run in parallel with `plans/021`)
- **Category**: bug / ui / ux
- **Planned at**: commit `97801d2` (+ uncommitted 26-file `nexa-gui` baseline), `2026-12-06`

## Why this matters

Five interrelated UX/contrast defects currently degrade the HSSK validation and batch execution workflow:

1. **Faint buttons inside alert banners (`ErrorBanner`)**: `BannerActionStyle::Secondary` renders `.secondary()` (`#F1F2F4` light / `#1E1F24` dark with no border — `gpui-component` `border_color` only applies when `variant.is_default() || self.outline`), which blends softly into tinted Info/Warning banner backgrounds (`surface_tint(...)`), making `"Sign in…"` inside the offline blocker banner look disabled/faint. Meanwhile, `theme.rs` never overrides `theme.colors.button` tokens.
2. **Redundant buttons in warning/error/success banners**: `render_unified_contextual_banner` adds `Open failed rows` (`.danger().outline()` on amber background!), `Load failed rows to retry`, and `Open results spreadsheet` into the warning banner even though those exact artifact buttons sit right below in the Results footer. Similarly, the post-validation error banner duplicates `Open Excel file`, `Re-validate`, and `Autofill Record IDs` already shown directly above in Band 3.
3. **Broken, un-disabled duplicate CTA in Clean Validation**: `results_panel.rs:2296-2305` renders an always-enabled `results-ready-start-dry-run` button below the clean-validation message even when logged out (clicking it silently no-ops because `actual_start_readiness != Ready`), duplicating Band 4's authoritative `ws-start-run` button.
4. **Misleading Row Inspector & Split View toggle state**: `ResultsChromeState::new` sets `inspector_open: true`, so `results-toggle-inspector` renders visually checked even when `0` rows or no selection exist. Likewise, `results-toggle-split-view` remains enabled on the clean-validation empty state where toggling has no visual effect.
5. **Results footer crowds at `960 px` minimum window width**: `Export CSV…` plus up to 4 trailing artifact buttons compete with progress status text in a `34 px` footer. Promoting 1–2 primary artifact actions and moving secondary artifacts into a compact trailing `IconName::Ellipsis` `DropdownMenu` matches `HistoryView` and keeps status text readable at `960 px`.

## Decisions already made (do not relitigate)

1. **Remove `results-ready-start-dry-run` completely**: Band 4's `ws-start-run` CTA is the single authoritative trigger with readiness gating, tooltip, row-count badge, and `⌘R`/`Ctrl+R` shortcut.
2. **Keep banner text informational; remove duplicated action buttons from post-run and post-validation banners**: Band 3 owns file/validate/autofill actions; the Results footer owns results/failed-rows/report-folder/CSV actions. Keep ONLY non-duplicated contextual banner CTAs (`bw-offline-signin`, `bw-retry-profile` + `bw-open-config`, `bw-switch-to-live`, `ws-notice-*`, `hssk-banner-retry-profile`, `upd-*`).
3. **High-contrast banner actions**: Give `bw-offline-signin` in the offline blocker `.primary_action(...)` (Band 4's Start button is disabled while signed out, so there is only 1 active primary CTA on screen), and render ordinary `BannerActionStyle::Secondary` actions as **default bordered `Button`** (`Button::new(act.id)`) backed by crisp `theme.colors.button` tokens.
4. **Apply the bonus Results toggle & footer fixes**: Disable/uncheck inspector & split toggles when inapplicable, and collapse secondary footer artifacts into an `IconName::Ellipsis` overflow menu.

## Current state

- `crates/nexa-gui/src/shared/theme.rs`:
  - `apply_light_palette` (`L120-126`): sets `button_secondary*` tokens (`0xF1F2F4`), does **not** set `theme.colors.button`, `button_hover`, `button_active`, or `button_foreground`.
  - `apply_dark_palette` (`L225-231`): sets `button_secondary*` tokens (`0x1E1F24`), does **not** set `theme.colors.button`, `button_hover`, `button_active`, or `button_foreground`.
  - In `gpui-component 0.11.0/src/button/button.rs:739-744, 1114-1116`, default `ButtonVariant::Default` draws a `border_1` using `theme.input` (`#D1D5DB` / `#2E2F36`), whereas `ButtonVariant::Secondary` has no border unless `.outline()` is also set.
- `crates/nexa-gui/src/shared/components/error_banner.rs:194-200`:
  ```rust
  let mut btn = match styled.style {
      BannerActionStyle::Secondary => Button::new(act.id).secondary(),
      BannerActionStyle::Primary => Button::new(act.id).primary(),
      BannerActionStyle::DangerOutline => {
          Button::new(act.id).danger().outline()
      }
  }
  ```
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`:
  - `L318-321`: handles `ResultsPanelEvent::StartDryRunRequested`.
  - `L2256-2274`: offline blocker uses `.action(...)` on `bw-offline-signin`.
  - `L2365-2424`: failed/aborted post-run banner attaches `bw-open-failed-rows` (`.danger_action`), `bw-load-failed-retry`, and `bw-open-results`.
  - `L2426-2456`: live-success banner attaches `bw-open-results-live`.
  - `L2462-2520`: validation-error banner attaches `bw-val-open-excel`, `bw-val-revalidate`, and `bw-val-autofill`.
- `crates/nexa-gui/src/tools/hssk/results_panel.rs`:
  - `L66-69`: `ResultsPanelEvent::StartDryRunRequested`.
  - `L92-125`: `ResultsChromeState::new` initializes `inspector_open: true`; `toggle_inspector(&mut self, first_visible_row_id: Option<usize>)` toggles raw `inspector_open` blindly even if nothing is visible.
  - `L2186-2219`: `split_toggle_btn` and `inspector_toggle_btn` have no `.disabled(...)` guards and `inspector_toggle_btn` binds `.checked(self.chrome.inspector_open)`.
  - `L2294-2306`: clean-validation `EmptyState` attaches `.action(Button::new("results-ready-start-dry-run")...)`.
  - `L2460-2538`: footer places `results-export-csv` on the left plus up to 4 buttons (`results-open-failed-rows`, `results-load-failed-rows`, `results-open-xlsx`, `results-open-dir`) on the right.

## Suggested executor toolkit

Read before editing:
- `/Users/hainguyen/.gemini/config/skills/gpui-kit/SKILL.md`
- `/Users/hainguyen/.agents/skills/gpui-kit-design-guides/SKILL.md`

Verified `IconName` variants: `Ellipsis`, `RotateCcw`, `FileSpreadsheet`, `TriangleAlert`, `FolderOpen`, `Download`, `PanelBottom`, `PanelRight`, `CircleCheck`, `User`, `RefreshCw`, `SlidersHorizontal`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Lint GUI | `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Full lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| GUI tests | `cargo test -p nexa-gui --locked` | exit 0, all tests pass |
| Token hygiene guard | `! grep -rnE "\brgb\(\|\bhsla\(" crates/nexa-gui/src/ --exclude=theme.rs` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-gui/src/shared/theme.rs`
- `crates/nexa-gui/src/shared/components/error_banner.rs`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
- `crates/nexa-gui/src/tools/hssk/results_panel.rs`
- `plans/README.md` (status update on completion)

**Out of scope** (do NOT modify):
- `crates/nexa-gui/src/shell/*`
- `crates/nexa-gui/src/tools/hssk/{account_switcher,confirm_production,login_dialog,login_view,module_config_panel,mod}.rs`
- All non-GUI crates

## Git workflow

- Work on current branch or `advisor/020-banners-contrast-results-toggles-and-footer`.
- Commit only after all verification gates pass, unless instructed otherwise.

## Steps

### Step 1: Tune default bordered button tokens & upgrade `ErrorBanner` action contrast

1. In `crates/nexa-gui/src/shared/theme.rs`:
   - In `apply_light_palette`: explicitly set default button tokens so bordered buttons sit sharply on both neutral surfaces and tinted banners:
     ```rust
     theme.colors.button = white;
     theme.colors.button_hover = Hsla::from(rgb(0xF4F4F5));
     theme.colors.button_active = Hsla::from(rgb(0xE6E6E9));
     theme.colors.button_foreground = fg;
     ```
   - In `apply_dark_palette`:
     ```rust
     theme.colors.button = Hsla::from(rgb(0x1E1F24));
     theme.colors.button_hover = Hsla::from(rgb(0x27282E));
     theme.colors.button_active = Hsla::from(rgb(0x303138));
     theme.colors.button_foreground = fg;
     ```
   - Extend `linear_palettes_and_helpers_match_design_tokens` test (`L389+`) with assertions for `button`, `button_hover`, `button_active`, and `button_foreground` in both `dark` and `light`.
2. In `crates/nexa-gui/src/shared/components/error_banner.rs`:
   - Replace `BannerActionStyle::Secondary => Button::new(act.id).secondary()` with `BannerActionStyle::Secondary => Button::new(act.id)` (default bordered button using `theme.colors.button` + `theme.colors.input` border).
   - Keep `BannerActionStyle::Primary => Button::new(act.id).primary()`.
   - Remove `BannerActionStyle::DangerOutline` and `pub fn danger_action(...)` (`L38, L91-98, L197-199`) once Step 2 removes the only caller in `batch_workspace.rs`.

**Verify**: `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked -- theme` → exit 0.

### Step 2: Deduplicate banners and promote offline Sign-in CTA (`batch_workspace.rs`)

In `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`:
1. In `render_unified_contextual_banner` **Offline blocker** (`L2256-2274`): switch `.action(BannerAction { id: "bw-offline-signin" ... })` to `.primary_action(...)` so the `"Sign in…"` CTA stands out with high contrast (`#0F766E` / `#2DD4BF` teal primary fill) while Start is disabled.
2. In **Post-run failed/aborted banner** (`L2365-2424`): keep the informative message + `.on_dismiss(...)`, and **remove** `bw-open-failed-rows`, `bw-load-failed-retry`, and `bw-open-results` (reword slightly if needed, e.g. `"Edit failed_rows.xlsx or use the actions below to load failed rows."` or keep concise `"Có {failed_count} dòng gặp lỗi ({ok_count} thành công, {skipped_count} bỏ qua)."` — check existing text stays accurate without promising removed banner buttons; keeping `Edit failed_rows.xlsx...` or existing `Sửa file dòng lỗi rồi nạp lại để chạy lại.` stays 100% accurate because those buttons are right in the Results footer!).
3. In **Post-run live success banner** (`L2426-2456`): keep message + `.on_dismiss(...)` and **remove** `bw-open-results-live`.
4. In **Post-validation invalid banner** (`L2462-2520`): keep message + `.on_dismiss(...)` and **remove** `bw-val-open-excel`, `bw-val-revalidate`, and `bw-val-autofill`. Clean up unused `has_results`, `has_failed`, `results_path`, `failed_path`, `caps`, `mode` bindings if clippy flags them in `render_unified_contextual_banner` (keep `mode` if needed by `show_facility_prompt`).
5. Remove the `ResultsPanelEvent::StartDryRunRequested` match arm (`L318-321`) after Step 3 removes the event variant.

**Verify**: `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` → exit 0.

### Step 3: Remove broken Clean-Validation CTA, fix Results toggles & compact footer (`results_panel.rs`)

In `crates/nexa-gui/src/tools/hssk/results_panel.rs`:
1. **Remove redundant Clean-Validation CTA**:
   - Remove `StartDryRunRequested` from `pub enum ResultsPanelEvent` (`L66-69`), leaving `LoadFailedRowsRequested(PathBuf)`.
   - In `ResultsPanel::render` (`L2294-2306`), render `EmptyState::new(IconName::CircleCheck, ready_title).description(tr(lang, TextKey::ReadyValidationDesc))` without `.action(...)`.
2. **Fix Inspector & Split View toggle state machine**:
   - Add pure methods to `ResultsChromeState`:
     ```rust
     /// Whether the row detail inspector is actually displayed right now.
     pub fn is_inspector_visible(&self, has_selected_detail: bool, is_clean_ready: bool) -> bool {
         self.results_tab == ResultsTab::Table
             && !is_clean_ready
             && self.inspector_open
             && has_selected_detail
     }

     /// Whether toggling the row detail inspector can change visible state right now.
     pub fn can_toggle_inspector(&self, visible_row_count: usize, is_clean_ready: bool) -> bool {
         self.results_tab == ResultsTab::Table && !is_clean_ready && visible_row_count > 0
     }

     /// Whether split logs+table view is actively displayed right now.
     pub fn is_split_view_active(&self, is_clean_ready: bool) -> bool {
         self.split_view && !is_clean_ready
     }
     ```
   - Update `ResultsChromeState::toggle_inspector`:
     ```rust
     pub fn toggle_inspector(&mut self, currently_visible: bool, first_visible_row_id: Option<usize>) {
         if currently_visible {
             self.inspector_open = false;
             self.inspector_user_hidden = true;
         } else {
             if self.selected_row_id.is_none() {
                 self.selected_row_id = first_visible_row_id;
             }
             if self.selected_row_id.is_some() {
                 self.inspector_open = true;
                 self.inspector_user_hidden = false;
             }
         }
     }
     ```
   - Notice why `currently_visible` fixes a subtle 2-click bug: previously, on a fresh validation/run where `inspector_open` started `true` but `selected_row_id` was `None`, clicking the inspector toggle set `inspector_open = false`! Passing `currently_visible = self.chrome.is_inspector_visible(selected_detail.is_some(), is_clean_ready)` guarantees 1 click opens row `0` cleanly when un-checked, and 0 rows renders both `.checked(false)` and `.disabled(true)`!
   - Also keep `has_selected_detail = selected_detail.is_some()`, `can_toggle_inspector = self.chrome.can_toggle_inspector(visible_count, is_clean_ready)`, and `split_active = self.chrome.is_split_view_active(is_clean_ready)`:
     - `split_toggle_btn`: `.checked(split_active).disabled(is_clean_ready)` (or disabled during `Logs`-only? Keeping `Logs` able to exit back or enabling only on non-clean-ready `Table` — actually if `!is_clean_ready && results_tab == ResultsTab::Logs`, clicking split exits to split view cleanly, which works! Only `is_clean_ready` is a true no-op).
     - `inspector_toggle_btn`: `.checked(inspector_visible).disabled(!can_toggle_inspector)`, and pass `inspector_visible` into `this.chrome.toggle_inspector(inspector_visible, first_row_id)`.
3. **Compact Results footer overflow menu at `960 px` (`L2427-2538`)**:
   - Left cluster: `Progress::new("results-progress")` + `footer_status` only (remove `results-export-csv` from the left cluster!).
   - Right cluster (`h_flex().items_center().gap_1p5().flex_shrink_0()`):
     - Up to **2 inline actions**:
       - When `open_failed_path.is_some()`: render `results-load-failed-rows` (`.secondary().compact().xsmall().icon(IconName::RotateCcw).label(tr(lang, TextKey::HistoryLoadFailedRows))`). Also render `results-open-xlsx` if `open_results_path.is_some()`.
       - Else if `open_results_path.is_some()`: render `results-open-xlsx` (`.secondary().compact().xsmall().icon(IconName::FileSpreadsheet).label(tr(lang, TextKey::BtnOpenResults))`).
     - Trailing overflow trigger: `Button::new("results-more-actions").ghost().compact().xsmall().icon(IconName::Ellipsis).tooltip(tr(lang, TextKey::HistoryMoreActionsTip)).accessibility_label(tr(lang, TextKey::HistoryMoreActionsTip)).disabled(!has_any_menu_action).dropdown_menu(...)`:
       - Where `has_any_menu_action = open_failed_path.is_some() || open_report_path.is_some() || has_rows`.
       - Menu items (only add each available/relevant item cleanly):
         1. If `let Some(failed_path) = open_failed_path`: `PopupMenuItem::new(format!("{} ({failed_count})", tr(lang, TextKey::BtnOpenFailedRows))).icon(Icon::new(IconName::TriangleAlert)).on_click(...)` opening `failed_path`.
         2. If `let Some(report_dir) = open_report_path`: `PopupMenuItem::new(tr(lang, TextKey::BtnOpenReport)).icon(Icon::new(IconName::FolderOpen)).on_click(...)` opening `report_dir`.
         3. `.separator()` when either artifact item above is present.
         4. `PopupMenuItem::new(tr(lang, TextKey::BtnExportCsv)).icon(Icon::new(IconName::Download)).disabled(!has_rows).on_click(...)` calling `export_csv(window, cx)` via weak `Entity<ResultsPanel>`.

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked` → exit 0.

## Test plan

1. In `crates/nexa-gui/src/shared/theme.rs`: update `linear_palettes_and_helpers_match_design_tokens` to assert `button`, `button_hover`, `button_active`, `button_foreground` in both Dark and Light palettes.
2. In `crates/nexa-gui/src/tools/hssk/results_panel.rs`: update and expand `results_tab_split_view_and_inspector_chrome_transitions`:
   - Verify `is_inspector_visible(false, false) == false` and `can_toggle_inspector(0, false) == false` on fresh state (`0` rows / no selection).
   - Verify with rows present (`visible_row_count = 3`) and `selected_row_id = None`, `is_inspector_visible(false, false) == false`, `can_toggle_inspector(3, false) == true`, and `toggle_inspector(false, Some(4))` selects row `4` and keeps `inspector_open == true` in one click.
   - Verify `is_split_view_active(true) == false` and `can_toggle_inspector(3, true) == false` when `is_clean_ready == true`.

## Done criteria

All must hold:
- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0 with 0 warnings
- [ ] `cargo test -p nexa-gui --locked` exits 0
- [ ] `! grep -rnE "\brgb\(\|\bhsla\(" crates/nexa-gui/src/ --exclude=theme.rs` exits 0
- [ ] `grep -rn "results-ready-start-dry-run\|StartDryRunRequested\|danger_action" crates/nexa-gui/src/` exits 1 (0 matches)
- [ ] `plans/README.md` status row for `020` updated to `DONE`

## STOP conditions

Stop and report back if:
- Any "Current state" excerpt differs from disk.
- `export_csv` from `PopupMenuItem::on_click` hits GPUI window/context borrow constraints that cannot be resolved cleanly via `weak_panel.update(cx, |p, cx| p.export_csv(window, cx))`.
- Verification fails twice after a reasonable fix attempt.

## Maintenance notes

- `ErrorBanner::action(...)` now maps to bordered `ButtonVariant::Default` across all callers (`WorkspaceShellView`, `HistoryView`, `ModuleConfigPanel`, `BatchWorkspaceView`, `HsskGuiToolInstance`), giving consistent crisp borders on tinted surfaces without per-banner overrides.
- If a future clean-validation screen should show logs in split view, revisit `is_split_view_active(is_clean_ready)`.
