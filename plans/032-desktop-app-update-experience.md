# Plan 032: Redesign In-App Update Flow to Match Claude / ChatGPT Desktop UX

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat dfa8b47..HEAD -- crates/nexa-platform/src/updater.rs crates/nexa-platform/tests/platform_contracts_tests.rs crates/nexa-gui/src/shared/actions.rs crates/nexa-gui/src/shell/mod.rs crates/nexa-gui/src/shell/menus.rs crates/nexa-gui/src/shell/controllers/updater.rs crates/nexa-gui/src/shell/update_widget.rs crates/nexa-gui/src/shell/settings_view.rs crates/nexa-gui/src/shell/workspace_shell.rs crates/nexa-gui/src/i18n/keys.rs crates/nexa-gui/src/i18n/vi.rs crates/nexa-gui/src/i18n/en.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P2
- **Effort**: M–L
- **Risk**: MED
- **Depends on**: [plans/026-transport-updater-support-bundle-and-packaging-security.md](026-transport-updater-support-bundle-and-packaging-security.md)
- **Category**: direction
- **Planned at**: commit `dfa8b47`, 2026-12-07

## Why this matters

Today Nexa's update UX feels jarring and incomplete:
1. Updates appear as a full-width top-of-sheet `ErrorBanner` (`workspace_shell.rs:1738-1882`) that shifts the workspace down, disappears permanently if dismissed, has **no** manual trigger in the **Nexa** app menu or **Settings** (`settings_view.rs:602-618`), and pops an unrequested Windows restart modal (missing `has_active_dialog`) or immediately mounts a macOS DMG the instant the background download finishes (`workspace_shell.rs:913-1034`).
2. `UpdaterController` (`controllers/updater.rs:58-312`) lacks `check_gen` / `download_gen` generation IDs and ignores `TryRecvError::Disconnected` inside `start_download` (`:240`), so a cancelled/restarted check or panicked worker can corrupt or wedge banner state.

Redesigning this into a quiet **sidebar-footer update pill/card** (via `NavRail::footer`) plus **Nexa → Check for Updates…**, a **Settings** status/action row, and an optional *"What's new"* modal gives operators the calm, predictable *"Update available → Downloading → Restart to update"* lifecycle familiar from Claude Desktop and ChatGPT Desktop — while keeping Nexa's SHA-256 + HTTPS + batch-busy safety guarantees intact.

## Current state

- `crates/nexa-platform/src/updater.rs:56-61, 182-198`: `ReleaseInfo` only parses `tag_name`, `html_url`, and `assets` (omits `body` release notes and `published_at`).
- `crates/nexa-gui/src/shared/components/nav_rail.rs:161-164, 441-448`: `NavRail::footer(impl IntoElement)` already exists with a built-in hairline top border, padding, and slot at the bottom of the left sidebar (both expanded and collapsed widths supported).
- `crates/nexa-gui/src/shell/controllers/updater.rs:17-64, 114-311`:
  - `UpdateBannerState`: `Hidden`, `AvailableLink`, `AvailableDownload`, `Downloading`, `Downloaded`, `Failed` (no `Checking`, `UpToDate`, `CheckFailed`, release notes, or generation IDs).
  - `start_download` (`:240-308`): only loops `while let Ok(msg) = rx.try_recv()`, ignoring `TryRecvError::Disconnected`.
- `crates/nexa-gui/src/shell/workspace_shell.rs:913-1034, 1738-1882, 1987-1989`:
  - `handle_downloaded_update`: immediately pops Windows `open_dialog` without `window.has_active_dialog(cx)` (`:926`), or immediately calls `open::that_detached(&path)` on macOS (`:1019`).
  - `NavRail::new(nav_sections).collapsed(self.sidebar_collapsed).header(sidebar_header)` does not mount `.footer(...)`.
- `crates/nexa-gui/src/shell/menus.rs:32-43`: `Nexa` app menu has `About`, `Preferences`, `Quit` (no `CheckForUpdates`).
- `crates/nexa-gui/src/shell/settings_view.rs:602-618`: Maintenance group only has the `Switch` for automatic startup checks (`settings-check-updates`), with no current version readout or *"Check for updates"* button.

## Design Guidelines (Normative — inlined from `gpui-kit-design-guides`)

- **Quiet & desktop-native**: No raw hex, `rgb(...)`, or `hsla(...)`; use `cx.theme()` semantic tokens (`theme.sidebar_accent`, `theme.popover`, `theme.border`, `theme.muted_foreground`, `theme.primary`, `theme.warning`) and `rem`-based spacing helpers (`gap_1p5`, `p_2p5`, `text_xs`, `text_sm`).
- **`Button` vs `Link`**: Every in-app action (*Check for updates*, *Download*, *Restart to update*, *Release notes…*, *Later*) MUST be a `Button`; `Link` is ONLY for the external GitHub Releases URL.
- **Scannable, restrained hierarchy**: Expanded sidebar footer card shows at most 2 compact lines + 1 action button (no loud multi-badge alert wall); collapsed `NavRail` renders a single crisp icon button (`IconName::Download` or `RotateCw` + subtle indicator dot) with localized tooltip.
- **No surprise modals**: Completing a background download transitions smoothly to *"Restart to update"* in the sidebar footer card (plus a non-blocking `Notification::info`); the install dialog / DMG launch happens ONLY when the operator clicks to install, guarded by `window.has_active_dialog(cx)` and `self.is_busy(cx)`.
- **Confirmation safety**: Any restart/quit confirmation follows `ConfirmProductionPolicy` (Cancel/Later button first and focused initially; `window.has_active_dialog(cx)` checked).
- **Shell isolation invariant**: `crates/nexa-gui/src/shell/` must **NEVER** import `nexa_tool_hssk` or contain `"hososuckhoe"`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Platform updater tests | `cargo test -p nexa-platform --test platform_contracts_tests --locked` | all pass |
| GUI tests | `cargo test -p nexa-gui --locked` | all pass |
| Full clippy | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Shell isolation guard | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-platform/src/updater.rs`
- `crates/nexa-platform/tests/platform_contracts_tests.rs`
- `crates/nexa-gui/src/shared/actions.rs`
- `crates/nexa-gui/src/shell/mod.rs`
- `crates/nexa-gui/src/shell/menus.rs`
- `crates/nexa-gui/src/shell/controllers/updater.rs`
- `crates/nexa-gui/src/shell/update_widget.rs` (create)
- `crates/nexa-gui/src/shell/settings_view.rs`
- `crates/nexa-gui/src/shell/workspace_shell.rs`
- `crates/nexa-gui/src/i18n/keys.rs`
- `crates/nexa-gui/src/i18n/vi.rs`
- `crates/nexa-gui/src/i18n/en.rs`

**Out of scope**:
- In-place self-updating binary replacement / code-signing / Apple notarization (still uses verified `.exe` installer on Windows and verified `.dmg` on macOS).
- Changing `updater.rs` host allowlist (`github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`), `MAX_UPDATE_BYTES`, or mandatory SHA-256 verification.
- Any file under `crates/nexa-gui/src/tools/` or `crates/nexa-tool-hssk/`.

## Git workflow

- Branch: `advisor/032-desktop-app-update-experience`
- Commit message style: `feat(gui,platform): redesign updater with sidebar pill, release notes modal, and menu check`
- Do NOT push or open a PR unless instructed.

## Steps

### Step 1: Parse optional release notes & timestamp in `ReleaseInfo` (`crates/nexa-platform/src/updater.rs`)

- Add `pub body: Option<String>` and `pub published_at: Option<String>` to `ReleaseInfo` (`updater.rs:56-61`).
- In `extract_release_info` (`:182-198`):
  - Parse `"published_at"` as non-empty trimmed `String`.
  - Parse `"body"` as trimmed `String`, capping cleanly at 4096 bytes on a valid UTF-8 char boundary (appending `"…"` if truncated).
- Update `updater.rs` unit tests and add a test in `crates/nexa-platform/tests/platform_contracts_tests.rs` verifying `body` truncation and `published_at` parsing without breaking payloads that omit those fields.

**Verify**: `cargo test -p nexa-platform --locked` → all pass.

### Step 2: Upgrade `UpdaterController` state machine, generation IDs & disconnect safety (`controllers/updater.rs`)

- Replace `UpdateBannerState` (keep a `#[allow(dead_code)]` type alias or update all references cleanly in `workspace_shell.rs`) with `UpdateState`:
  - `Idle`
  - `Checking { manual: bool }`
  - `UpToDate { version: String }`
  - `AvailableLink { version: String, html_url: String, notes: Option<String> }`
  - `AvailableDownload { version: String, asset: Asset, html_url: String, notes: Option<String> }`
  - `Downloading { version: String, pct: u32, html_url: String, notes: Option<String> }`
  - `ReadyToInstall { version: String, path: PathBuf, html_url: String, notes: Option<String> }`
  - `CheckFailed`
  - `DownloadFailed { verify_error: bool, html_url: String, version: Option<String> }`
- Add `check_gen: u64`, `download_gen: u64`, and `dismissed_version: Option<String>` on `UpdaterController`:
  - Increment `check_gen` in `check_for_updates(current_version, manual: bool, cx)` and ignore completions where `ctrl.check_gen != my_gen`. If `Already Downloading/ReadyToInstall`, startup auto-check does not clobber active download/ready state; manual check when `UpToDate` sets `UpdateState::UpToDate` and when offline/error sets `UpdateState::CheckFailed`, while silent startup checks stay `UpdateState::Idle`.
  - Increment `download_gen` in `start_download(...)`, discard stale `DownloadMsg` updates when `ctrl.download_gen != my_gen`, and handle `Err(mpsc::error::TryRecvError::Disconnected)` if the tokio task exits unexpectedly without a terminal message (transitioning to `DownloadFailed { verify_error: false, .. }` instead of spinning).
  - Add `dismiss_card(&mut self, cx)` which sets `dismissed_version` so the sidebar card hides while `ReadyToInstall` / available state remains accessible in Settings & Help/Nexa menu, and expose `should_show_sidebar_card(&self) -> bool`.
  - Add pure helper methods for unit testing (`state_for_check_result(...)`, etc.).

**Verify**: `cargo test -p nexa-gui --lib shell::controllers::updater` (or `cargo check -p nexa-gui`) → compiles cleanly.

### Step 3: Add `CheckForUpdates` action & menu item + i18n keys (`actions.rs`, `menus.rs`, `i18n/`)

- In `crates/nexa-gui/src/shared/actions.rs`, add `CheckForUpdates` to `gpui_kit::actions!(nexa, [...])`.
- In `crates/nexa-gui/src/i18n/{keys.rs, vi.rs, en.rs}`, add bilingual VI/EN keys and register in `ALL_TEXT_KEYS`:
  - `MenuCheckForUpdates` ("Kiểm tra cập nhật…" / "Check for Updates…")
  - `UpdateChecking` ("Đang kiểm tra cập nhật…" / "Checking for updates…")
  - `UpdateUpToDate` ("Bạn đang dùng phiên bản mới nhất" / "You're up to date")
  - `UpdateCheckFailed` ("Không kiểm tra được cập nhật" / "Couldn't check for updates")
  - `UpdateAvailableShort` ("Đã có bản cập nhật" / "Update available")
  - `UpdateDownloadingShort` ("Đang tải bản cập nhật…" / "Downloading update…")
  - `UpdateReadyShort` ("Sẵn sàng cập nhật" / "Update ready")
  - `UpdateRestartToUpdate` ("Khởi động lại để cập nhật" / "Restart to update")
  - `UpdateInstallMacAction` ("Mở bộ cài đặt…" / "Open installer…")
  - `UpdateOpenAndQuitMac` ("Mở bộ cài đặt & thoát Nexa" / "Open installer & quit Nexa")
  - `UpdateOpenOnlyMac` ("Chỉ mở bộ cài đặt" / "Open installer only")
  - `UpdateReleaseNotesTitle` ("Có gì mới trong phiên bản này" / "What's new in this update")
  - `UpdateVerifiedBadge` ("Đã xác minh SHA-256" / "SHA-256 verified")
  - `UpdateBusyCannotRestart` (localized busy message for update launch guard)
- In `crates/nexa-gui/src/shell/menus.rs:33-43`, add `MenuItem::action(tr(lang, TextKey::MenuCheckForUpdates), CheckForUpdates)` right below `About Nexa` in the `"Nexa"` menu, and update `menus::tests`.

**Verify**: `cargo test -p nexa-gui --lib i18n` and `cargo test -p nexa-gui --lib shell::menus` → pass.

### Step 4: Create `update_widget.rs` & wire into `NavRail::footer`, `SettingsView`, and `WorkspaceShellView`

1. Create `crates/nexa-gui/src/shell/update_widget.rs` (export in `shell/mod.rs`):
   - `render_sidebar_update_footer(...) -> Option<AnyElement>`:
     - **Expanded `NavRail`**: restrained recessed/accent card (`rounded(radius_md)`, `border_1()`, `border_color(theme.border)`, `bg(theme.sidebar_accent.opacity/theme.secondary)`):
       - `AvailableDownload`: `"Update available · v{version}"` + subtle `"Download"` primary/default compact button + small dismiss `"×"` icon button (`accessible_name`) + clicking version/info opens details modal.
       - `AvailableLink`: `"Update available · v{version}"` + external release button/link.
       - `Downloading { version, pct }`: `"Downloading v{version}… {pct}%"` + compact `Progress` bar + cancel button.
       - `ReadyToInstall { version, .. }`: subtle `"Update ready · v{version}"` + emphasized compact `Button` (**"Restart to update"** on Windows / **"Install update…"** on macOS).
       - `DownloadFailed`: concise retry/releases action + dismiss.
       - Keeps `Checking` / `UpToDate` / `CheckFailed` out of the sidebar footer card (those belong in **Settings → Maintenance** or manual-check notifications so the sidebar stays quiet!).
     - **Collapsed `NavRail`**: renders a single centered compact icon button (`IconName::Download` / `IconName::RotateCw` with small `theme.primary` indicator dot) + tooltip (`"Update available · v{ver}"` / `"Restart to update · v{ver}"`), clicking opens `open_update_details_dialog`.
   - `open_update_details_dialog(...)`:
     - Guarded by `if window.has_active_dialog(cx) { return; }`.
     - Shows `Nexa v{current} → v{target}`, `UpdateVerifiedBadge` for verified downloads (`ReadyToInstall` / `AvailableDownload`), plain-text release notes preview in a scrollable fixed-max-height box (if `notes.is_some()`), external GitHub Releases `Link`, and Cancel-focused `DialogFooter` (`BtnLater` first with initial focus, primary action *Download* / *Restart to update* / on macOS offering *Open installer & quit Nexa* so replacing `/Applications/Nexa.app` is clean + secondary *Open installer only*).
     - Install/Restart handler verifies `!shell.read(cx).is_busy(cx)`, calls `persist_state(cx)`, launches installer via `open::that_detached(&path)`, and calls `cx.quit()` (Windows install and macOS *"Open installer & quit Nexa"*).
2. Update `crates/nexa-gui/src/shell/settings_view.rs`:
   - Pass `Entity<UpdaterController>` into `SettingsView` (or wire `SettingsEvent::CheckForUpdates` + observe `updater` in `WorkspaceShellView`), and right under the `settings-check-updates` row (`:602-618`), add a clean version & update status row showing `Nexa v{crate_version()}` + live status (`Checking…`, `You're up to date`, `vX.Y.Z available`, `Downloading… pct%`, `Ready to install`, or `Couldn't check`) paired with a single contextual `Button` (*Check for updates* / *Download* / *Install…* / *Retry*).
3. Update `crates/nexa-gui/src/shell/workspace_shell.rs`:
   - Replace `render_update_banner` (`:1738-1882`) usage in the main sheet banner stack (`:1910, 1958, 2119`) so updates never shift the main batch/history workspace downwards.
   - Mount `render_sidebar_update_footer(...)` via `NavRail::footer(...)` (`:1987-1989`).
   - Change `UpdaterEvent::DownloadCompleted` handler (`:228-236` & `handle_downloaded_update` `:913-1034`): do **NOT** call `u.dismiss(cx)` or pop modal/DMG automatically; instead push a quiet `Notification::info` (*"Update vX.Y.Z is ready to install"*) and let the sidebar card / Settings button / menu trigger `open_update_details_dialog` on explicit click (with `window.has_active_dialog(cx)` + `self.is_busy(cx)` checks).
   - Handle `&CheckForUpdates` action in `WorkspaceShellView::render` (`:2008+`): trigger `updater.check_for_updates(crate_version(), true, cx)` (and optionally open/focus feedback notification or details dialog if already available/ready).

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked && ! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` → all pass, 0 warnings, 0 shell isolation violations.

## Test plan

- `crates/nexa-platform/tests/platform_contracts_tests.rs`: `extract_release_info` parses & truncates long `body` + `published_at`.
- `crates/nexa-gui/src/shell/menus.rs`: updated item counts + `CheckForUpdates` menu presence.
- `crates/nexa-gui/src/shell/update_widget.rs`: unit tests for sidebar card visibility across `UpdateState` variants and release-note truncation/normalization.
- `crates/nexa-gui/src/i18n/mod.rs`: parity & hygiene checks pass for all new VI/EN keys.
- Note: Full `UpdaterController` unit tests (`check_gen`, `download_gen`, `Disconnected`) are added cleanly in Plan `034` (or in `controllers/updater.rs` here if time permits without colliding).

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test -p nexa-platform --locked && cargo test -p nexa-gui --locked` exits 0
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` returns 0 matches
- [ ] Top-of-sheet `render_update_banner` is removed; updates live in `NavRail::footer`, `SettingsView`, and `Nexa` app menu
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:
- `gpui_kit` `NavRail::footer` clipping or `IconName` variants referenced fail to compile against `gpui-kit 0.11`.
- `workspace_shell.rs` has drifted in `render_update_banner` / `handle_downloaded_update` due to concurrent Plan `033` edits without resolving cleanly.
- Any verification fails twice.

## Maintenance notes

- **Overlap note**: `crates/nexa-gui/src/shell/workspace_shell.rs` is also touched by Plan `033` in `close_tab` (`:1351-1370`); keep changes strictly localized to updater wiring, `NavRail::footer`, and removing `render_update_banner`.
- Follow-up controller tests (`UpdaterController`) live in Plan `034`.
