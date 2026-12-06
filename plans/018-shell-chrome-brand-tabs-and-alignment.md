# Plan 018: Stabilize Sidebar Branding, Single-Tab Launch, Titlebar Alignment & Tool-Scoped Header Account Pill

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `018`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 97801d2..HEAD -- crates/nexa-gui`
> Note: This plan targets commit `97801d2` **plus the uncommitted 26-file `crates/nexa-gui/src/` UI/UX baseline** present in the working tree on `2026-12-06`. Do **NOT** revert or discard existing uncommitted GUI edits. Compare the "Current state" excerpts below against the live files before editing; on a mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1 (blocks `019`)
- **Effort**: M
- **Risk**: LOW
- **Depends on**: none
- **Category**: ui / ux
- **Planned at**: commit `97801d2` (+ uncommitted 26-file `nexa-gui` baseline), `2026-12-06`

## Why this matters

Three chrome-level inconsistencies undermine spatial stability when launching Nexa or navigating between tools:

1. **Sidebar brand instability**: `WorkspaceShellView::render` replaces the Nexa application header (`render_default_sidebar_header`) with `AccountSwitcher` whenever an active tool returns `Some(...)` from `GuiToolInstance::render_sidebar_header`. Navigating from HSSK to *Manage Tools*, *Run History*, *Settings*, or offline tools causes the global app brand to swap in and out, and tool-specific portal authentication leaks into global shell chrome.
2. **Cluttered launch tabs & misaligned tab strip**: `WorkspaceShellView::new` opens 3 tabs (`[initial_target, NavTarget::History, NavTarget::Settings]`) on every launch even though History and Settings are permanently pinned in the sidebar. Worse, `TitlebarTabStrip` places the first tab immediately after the macOS traffic-light clearance (`74 px`) plus three `xsmall` buttons (~`172 px`), ~`48 px` left of the `rems(13.75)` (`220 px`) expanded sidebar edge — breaking the vertical alignment spine with the inset rounded content sheet below.
3. **Verbose breadcrumb tab labels**: Settings and Guide titlebar tabs show `Settings › <tab>` and `Guide › <tab>`, which truncate awkwardly inside `max_w(rems(13.0))`.

Moving the tool-scoped account pill to the HSSK workspace header (top-right), keeping Nexa permanently anchored in the sidebar header, launching with 1 active tab, and aligning the titlebar tab strip to the shared sidebar width constant restores a crisp Linear-for-macOS frame.

## Decisions already made (do not relitigate)

1. **Permanent Nexa logo in sidebar top header; tool account pill in tool Header Row 1 (top-right)**: Maintained and locked with the project owner (`2026-12-06`). Do not put the account switcher in `NavRail::footer` or keep it replacing the sidebar header.
2. **Launch with 1 tab only**: Start `WorkspaceTabState` with `vec![initial_target.clone()]` (History and Settings remain 1 click away in `NavRail` and the titlebar `+` menu).
3. **Strict shell isolation**: `crates/nexa-gui/src/shell/` must **never** import `nexa_tool_hssk` or reference `hososuckhoe`. Remove `GuiToolInstance::render_sidebar_header` cleanly rather than special-casing HSSK in the shell.
4. **Tokens & relative geometry**: Share `NAV_RAIL_WIDTH_REMS` (`13.75`) via `rems(...)` rather than hardcoding magic pixel widths in `tab_strip.rs`. Only physical macOS traffic-light clearance (`px(74.0)`) uses `px(...)`.

## Current state

Relevant files in the live working tree:

- `crates/nexa-gui/src/shared/components/nav_rail.rs` — defines `NavRail` width inline at `L177-183`:
  ```rust
  let rail_width: Length = if collapsed {
      rems(3.25).into()
  } else {
      self.width
          .map(Length::from)
          .unwrap_or_else(|| rems(13.75).into())
  };
  ```
- `crates/nexa-gui/src/shared/components/tab_strip.rs` — `TitlebarTabStrip::render` (`L368-490`) places traffic-light padding + `sidebar_toggle` + `nav_history`, then `gap_2()`, then `#workspace-tab-list` with no awareness of expanded `NavRail` width.
- `crates/nexa-gui/src/shell/workspace_shell.rs`:
  - `L191-198`: initializes `WorkspaceTabState::new(vec![initial_target.clone(), NavTarget::History, NavTarget::Settings], initial_target.clone())`.
  - `L1305-1343` (`tab_meta`): formats `NavTarget::Settings` as `"{} › {}", tr(lang, TextKey::NavSettings), ...` and `NavTarget::Guide` as `"{} › {}", tr(lang, TextKey::NavGuide), ...`.
  - `L1484-1513` (`render_titlebar`): constructs `TitlebarTabStrip` without passing expanded sidebar width.
  - `L1766-1790` (`render`): calls `inst.render_sidebar_header(self.sidebar_collapsed, window, cx)` and falls back to `render_default_sidebar_header`.
- `crates/nexa-gui/src/tools/mod.rs` — `GuiToolInstance::render_sidebar_header` (`L125-132`).
- `crates/nexa-gui/src/tools/hssk/mod.rs` — `HsskGuiToolInstance::render_sidebar_header` (`L417-489`) calls `render_hssk_account_switcher(...)`; `HsskToolCoordinator` subscribes to `BatchWorkspaceEvent` (`L193-237`).
- `crates/nexa-gui/src/tools/hssk/account_switcher.rs` — renders full-width sidebar header dropdown pill (`L56-231`) expecting `collapsed: bool` and `max_w(rems(9.5))`.
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs` — `BatchWorkspaceEvent` (`L58-65`) and `render_band1_header` (`L1327-1407`), where the account pill will live on the right edge.

## Suggested executor toolkit

Read before editing:
- `/Users/hainguyen/.gemini/config/skills/gpui-kit/SKILL.md`
- `/Users/hainguyen/.agents/skills/gpui-kit-design-guides/SKILL.md` (especially *Alignment details* and *Button vs Link*)

Verified `IconName` variants used here: `PanelLeftOpen`, `PanelLeftClose`, `ChevronLeft`, `ChevronRight`, `User`, `RefreshCw`, `ExternalLink`, `ArrowLeft`, `SlidersHorizontal`, `Clock`, `Settings`, `BookOpen`, `Stethoscope`, `Blocks`, `FileSpreadsheet`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Lint GUI | `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Full lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| GUI tests | `cargo test -p nexa-gui --locked` | exit 0, all tests pass |
| Shell isolation guard | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |
| Token hygiene guard | `! grep -rnE "\brgb\(\|\bhsla\(" crates/nexa-gui/src/ --exclude=theme.rs` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-gui/src/shared/components/nav_rail.rs`
- `crates/nexa-gui/src/shared/components/tab_strip.rs`
- `crates/nexa-gui/src/shared/components/mod.rs`
- `crates/nexa-gui/src/shell/workspace_shell.rs`
- `crates/nexa-gui/src/tools/mod.rs`
- `crates/nexa-gui/src/tools/hssk/mod.rs`
- `crates/nexa-gui/src/tools/hssk/account_switcher.rs`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
- `plans/README.md` (status update on completion)

**Out of scope** (do NOT modify):
- `crates/nexa-platform`, `crates/nexa-sdk`, `crates/nexa-tabular`, `crates/nexa-batch`, `crates/nexa-tool-hssk`, `crates/nexa-app`, `crates/nexa-cli`
- `crates/nexa-gui/src/shell/{history_view,settings_view,guide_view,tool_manager_view}.rs`
- `crates/nexa-gui/src/tools/hssk/{results_panel,module_config_panel,confirm_production,login_dialog,login_view}.rs`
- `crates/nexa-gui/src/shared/theme.rs`, `crates/nexa-gui/src/shared/components/error_banner.rs`

## Git workflow

- Work on current branch or `advisor/018-shell-chrome-brand-tabs-and-alignment` (do **not** run `git checkout` / `git reset` against the uncommitted baseline!).
- Commit only after all verification gates pass, unless the operator asked to keep changes staged/uncommitted.
- Do not push or open a PR unless instructed.

## Steps

### Step 1: Export shared sidebar widths and align `TitlebarTabStrip` to the content sheet

1. In `crates/nexa-gui/src/shared/components/nav_rail.rs`:
   - Add public constants near the top:
     ```rust
     /// Default expanded left sidebar width in `rem` units (shared with `TitlebarTabStrip`).
     pub const NAV_RAIL_WIDTH_REMS: f32 = 13.75;
     /// Collapsed icon-only sidebar width in `rem` units.
     pub const NAV_RAIL_COLLAPSED_WIDTH_REMS: f32 = 3.25;
     ```
   - Replace the hardcoded `rems(3.25)` and `rems(13.75)` in `NavRail::render` with `rems(NAV_RAIL_COLLAPSED_WIDTH_REMS)` and `rems(NAV_RAIL_WIDTH_REMS)`.
2. In `crates/nexa-gui/src/shared/components/mod.rs`:
   - Re-export `NAV_RAIL_COLLAPSED_WIDTH_REMS, NAV_RAIL_WIDTH_REMS` alongside `NavRail`.
3. In `crates/nexa-gui/src/shared/components/tab_strip.rs`:
   - Add `leading_zone_width: Option<DefiniteLength>` field on `TitlebarTabStrip` (default `None`) with builder:
     ```rust
     /// Reserve an exact width for the leading chrome zone (traffic-light clearance +
     /// sidebar/back/forward controls) so the first workspace tab aligns flush with the
     /// main content sheet edge below when the sidebar is expanded.
     pub fn leading_zone_width(mut self, width: impl Into<DefiniteLength>) -> Self {
         self.leading_zone_width = Some(width.into());
         self
     }
     ```
   - Refactor `TitlebarTabStrip::render`:
     - Remove `.pl(leading_pad)` and `.gap_2()` from the outer titlebar bar if `leading_zone_width` handles leading padding inside the chrome zone; instead keep outer titlebar `h_flex().id("nexa-titlebar-strip").w_full().h(rems(2.375)).flex_shrink_0().items_center().pr_3().bg(title_bg).window_control_area(WindowControlArea::Drag)`.
     - Wrap the leading controls group (`sidebar_toggle` + `nav_history`) in a dedicated leading container:
       - Always `.pl(leading_pad)` and `.flex_shrink_0().items_center()`.
       - When `self.leading_zone_width` is `Some(w)`: apply `.w(w).justify_between().pr_2()` so the right edge of the leading chrome zone lands at the **exact** `rems(NAV_RAIL_WIDTH_REMS)` boundary (`NavRail` edge = inset sheet left border edge!), placing `sidebar_toggle` + `nav_history` inside without shrinking below macOS traffic lights + control width (`74px + ~84px = ~158px < 220px` at 100% zoom, and `rems(13.75)` scales proportionally with zoom!). Note: at very low zoom (< 85%, min clamp is already `85% = 14px rem -> 13.75 * 14 = 192.5px`), verify `min_w(...)` isn't clipped by adding `.overflow_hidden()`? No — do NOT clip focus rings; `74px + 3 * 20px + gaps` ≈ `142px < 192.5px`, so it always fits cleanly inside `192.5px–297px`.
       - When `self.leading_zone_width` is `None` (e.g. collapsed sidebar or `TermsView` without sidebar controls): apply `.gap_2()` between leading controls (if `has_controls`) and `#workspace-tab-list` / `center_title`, keeping `.pr_2()` when `has_controls`.
     - Ensure `#workspace-tab-list` does NOT add extra leading left margin/padding when `leading_zone_width` is `Some(_)`, so the first tab's left border is flush with the rounded main sheet border directly below!

**Verify**: `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` → exit 0, 0 warnings.

### Step 2: Launch with 1 tab, concise tab titles, and permanent Nexa sidebar header

1. In `crates/nexa-gui/src/tools/mod.rs`:
   - Remove `fn render_sidebar_header(...)` from `GuiToolInstance` (`L125-132`).
2. In `crates/nexa-gui/src/tools/hssk/mod.rs`:
   - Remove `fn render_sidebar_header(...)` from `impl GuiToolInstance for HsskGuiToolInstance` (`L417-489`) and clean up now-unused imports (`render_hssk_account_switcher`, `AccountSwitcherCallbacks`, `Rc` if unused in `mod.rs`).
3. In `crates/nexa-gui/src/shell/workspace_shell.rs`:
   - At `L191-198`, change `WorkspaceTabState::new`:
     ```rust
     let tab_state = WorkspaceTabState::new(
         vec![initial_target.clone()],
         initial_target.clone(),
     );
     ```
   - At `L1326-1342` (`tab_meta`): simplify `NavTarget::Settings` and `NavTarget::Guide` labels to concise destination nouns (matching `Design Guides` "let context carry context"):
     ```rust
     NavTarget::Settings => (tr(lang, TextKey::NavSettings).to_string(), IconName::Settings),
     NavTarget::Guide => (tr(lang, TextKey::MenuUserGuide).to_string(), IconName::BookOpen),
     ```
   - In `render_titlebar` (`L1484-1513`), when `!collapsed`, chain `.leading_zone_width(rems(NAV_RAIL_WIDTH_REMS))` onto `TitlebarTabStrip::new()` (import `NAV_RAIL_WIDTH_REMS` from `crate::shared::components`). When `collapsed`, omit `leading_zone_width` so controls sit compactly next to macOS traffic lights.
   - In `WorkspaceShellView::render` (`L1766-1790`), remove `tool_sidebar_header` from the destructured tuple and always compute:
     ```rust
     let sidebar_header = self.render_default_sidebar_header(cx);
     ```
   - Note: `Obs_settings` / `Settings` updates keep working identically; check for unused warnings.

**Verify**: `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings && ! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` → exit 0.

### Step 3: Move the HSSK Account Switcher pill to `BatchWorkspaceView` Header Row 1 (top-right)

1. In `crates/nexa-gui/src/tools/hssk/account_switcher.rs`:
   - Update `render_hssk_account_switcher` to target `BatchWorkspaceView`'s Header Row 1 rather than the narrow sidebar:
     - Remove the `collapsed: bool` parameter (Header Row 1 is always full horizontal Chrome; it remains visible even when the sidebar is collapsed!).
     - Change button styling from `.ghost().compact().xsmall()` full-width wrapper to a crisp compact header pill:
       - `Button::new("hssk-header-account-switcher").secondary().compact().small().dropdown_caret(true)` (consistent `.small()` height with sibling Header Row 1 controls).
       - Keep the monogram / `IconName::User` badge (`size(rems(1.0))`), truncated identity (`max_w(rems(11.5))`), semantic status dot when authenticated (Green = Online, Amber = Expiring <= 300s, Red = Expired <= 0s), or muted offline label when signed out.
       - Add a full-identity + TTL hover `Tooltip` on the outer `div().id("hssk-header-account-switcher-wrap")` when authenticated so truncated facility names remain readable.
       - Preserve all `dropdown_menu` items identically (`identity`, `status_summary`, `RetryProfileCta` when `profile_missing`, `HsskOpenPortal`, `SwitchAccountCta`/`HsskSignInCta`, `SignOutCta`, with `pipeline_busy` guards) and wrap the dropdown button in `.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())` if needed (check existing wrapper pattern).
     - Return the wrapped pill element directly (no `.w_full().justify_between()` container wrapper).
2. In `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`:
   - Import `AccountSwitcherCallbacks, render_hssk_account_switcher` from `crate::tools::hssk::account_switcher`.
   - In `render_band1_header` (`L1327-1407`):
     - Build `AccountSwitcherCallbacks`:
       - `on_sign_in` & `on_switch_account`: `ws.update(cx, |_, cx| cx.emit(BatchWorkspaceEvent::RequestSignIn))`
       - `on_retry_profile`: `ws.update(cx, |_, cx| cx.emit(BatchWorkspaceEvent::RetryProfile))`
       - `on_sign_out`: `ws.update(cx, |this, cx| this.session.update(cx, |s, cx| s.sign_out(cx)))`
     - Pass `&self.session`, `busy`, `self.services.runtime.hssk().config().login_url.clone()`, and callbacks into `render_hssk_account_switcher(...)`.
     - Place `account_pill` at the trailing end of the Header Row 1 right action group (`[Template…]` when applicable, `[Guide]` until Plan 019 moves it, vertical `Separator::vertical().h_4()`, and `[account_pill]`).

**Verify**: `cargo fmt --all -- --check && cargo clippy -p nexa-gui --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked` → exit 0.

## Test plan

1. Add/update unit tests in `crates/nexa-gui/src/shared/components/tab_strip.rs`:
   - `WorkspaceTabState::new(vec![t.clone()], t.clone())` starts with length `1` and `open_tabs() == &[t]`.
2. Add unit test in `crates/nexa-gui/src/shared/components/nav_rail.rs`:
   - Verify `NAV_RAIL_WIDTH_REMS > NAV_RAIL_COLLAPSED_WIDTH_REMS` and matches expected desktop default (`13.75`).
3. Run `cargo test -p nexa-gui --locked` → all tests pass (baseline `86` + new unit tests).

## Done criteria

All must hold:
- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0 with 0 warnings
- [ ] `cargo test -p nexa-gui --locked` exits 0 with all tests passing
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0 (0 matches)
- [ ] `grep -rn "render_sidebar_header" crates/nexa-gui/src/` exits 1 (0 matches)
- [ ] `plans/README.md` status row for `018` updated to `DONE`

## STOP conditions

Stop and report back immediately if:
- Any "Current state" excerpt above does not match disk on the drift check.
- `AccountSwitcher` callbacks need access to `Window` or `HsskToolCoordinator` methods not reachable from `BatchWorkspaceView` / `BatchWorkspaceEvent`.
- A verification gate fails twice after a reasonable fix attempt.

## Maintenance notes

- **Future portal tools**: Any new `GuiToolInstance` that needs account switching should render its own account pill inside its workspace header (using `ProviderSecretVault`-backed session controllers), never inside `NavRail`'s global brand header.
- **Follow-up in Plan 019**: Plan 019 replaces `BatchWorkspaceView::render_band1_header` with the shared `PageHeader` component and removes the standalone `Guide` button in favor of an inline `Guide` tab, keeping the trailing `account_pill` introduced here.
