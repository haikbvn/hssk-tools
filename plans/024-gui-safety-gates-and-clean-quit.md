# Plan 024: Fix dropped GUI batch stream messages, dry-run default overwrite, row-limit validation, and busy-run quit/modal guards

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `024`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 461e4c2..HEAD -- crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs crates/nexa-gui/src/tools/hssk/batch_workspace.rs crates/nexa-gui/src/tools/hssk/confirm_production.rs crates/nexa-gui/src/shell/root.rs crates/nexa-gui/src/main.rs crates/nexa-gui/src/shell/workspace_shell.rs crates/nexa-gui/src/shared/dialogs/about.rs crates/nexa-gui/src/shared/dialogs/legal.rs crates/nexa-gui/src/shared/dialogs/sponsor.rs crates/nexa-gui/src/shared/dialogs/support.rs crates/nexa-gui/src/i18n/keys.rs crates/nexa-gui/src/i18n/vi.rs crates/nexa-gui/src/i18n/en.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1 (Release-Blocking — P0)
- **Effort**: M
- **Risk**: LOW
- **Depends on**: none
- **Category**: bug / safety
- **Planned at**: commit `461e4c2`, 2026-12-06

## Why this matters

Four GUI operational-safety defects undermine Nexa's dry-run default, row-limit scoping, and clean shutdown guarantees:

1. **Dropped batch stream messages (`Finished`/`Failed`/`Row`)**: `BatchJobController::start_batch` (`batch_job.rs:841-909`) runs a second `rx.try_recv()` at line `899` solely to test `TryRecvError::Disconnected`. Any `BatchStreamMsg` pushed during `this.update(...)` (`:863-897`) is popped and discarded—losing results rows, error messages, `last_outcome`, `has_pending_verify`, `last_dry_run_passed`, and History refresh.
2. **Silent overwrite of global `ui.batch_defaults.dry_run`**: `BatchWorkspaceView::persist_run_controls` (`batch_workspace.rs:724-727`) mutates `ui.batch_defaults.{delay, limit, dry_run}` on every run. A single live push writes `dry_run: false` to `ui-settings.json`, causing future Nexa launches to boot directly in Live mode (`batch_job.rs:247, 275`), weakening Safety Invariant #2.
3. **Malformed limit silently becomes `0` (= all rows) & stale dry-run badge**: `BatchWorkspaceView::parsed_limit` (`batch_workspace.rs:1317-1326`) calls `.parse::<u32>().ok().unwrap_or(0)`, turning `"10a"`, `"1,000"`, or overflowing integers into `0` (all rows, including Live Delete!). Moreover, increasing `limit` after a 1-row dry-run does not invalidate `last_dry_run_passed`, leaving the green "Dry-run passed" badge active in `ConfirmProduction` for an unrehearsed scope.
4. **`Cmd/Ctrl+Q` and Windows restart bypass busy-run guards + modal stacking**: When focus is inside any modal or outside `#nexa-workspace-root`, `QuitApp` reaches `AppRootView::render` (`root.rs:237-240`), which calls `cx.quit()` immediately without checking `is_busy` or calling `persist_state`. Windows "Install & Restart" (`workspace_shell.rs:936-940`) also calls `cx.quit()` without checking `is_busy`, `persist_state`, or whether `open::that(&path_launch)` succeeded. And six `open_*_dialog` helpers omit `window.has_active_dialog(cx)` guards.

## Current state

- `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs:841-909`:
  ```rust
                while let Ok(msg) = rx.try_recv() {
                    // ...
                }
                // ...
                if finished || matches!(rx.try_recv(), Err(mpsc::error::TryRecvError::Disconnected))
                {
                    // ...
                    break;
                }
  ```
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:716-736` & `:1317-1326`:
  ```rust
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.batch_defaults.delay = self.parsed_delay(cx);
            ui.batch_defaults.limit = self.parsed_limit(cx);
            ui.batch_defaults.dry_run = b.dry_run();
  ```
  ```rust
    fn parsed_limit(&self, cx: &App) -> u32 {
        self.limit_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .map(|v| v.min(1_000_000))
            .unwrap_or(0)
    }
  ```
- `crates/nexa-gui/src/shell/root.rs:237-240`:
  ```rust
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| {
                this.state.record_window_geometry(window);
                cx.quit();
            }))
  ```
- `crates/nexa-gui/src/main.rs:86-114` (`handle_window_close`) — existing exemplar for busy-check (`ws.read(cx).is_busy(cx)` -> `cancel_all_for_close`) and `persist_state(cx)`.
- `crates/nexa-gui/src/shell/workspace_shell.rs:933-940`:
  ```rust
                                Button::new("win-upd-yes")
                                    .primary()
                                    .label(tr(lang, TextKey::BtnInstallAndRestart))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let _ = open::that(&path_launch);
                                        cx.quit();
                                    }),
  ```
- **Repo conventions & constraints**:
  - Maintain strict `crates/nexa-gui/src/shell/` isolation from `nexa_tool_hssk` / `hososuckhoe`.
  - Maintain VI/EN parity across `i18n/{keys.rs, en.rs, vi.rs}` and `ALL_TEXT_KEYS`.
  - Model pure controller tests after existing tests at the bottom of `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| GUI clippy | `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| GUI tests | `cargo test -p nexa-gui --locked` | all pass |
| Full lint & test | `cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` | exit 0, all pass |
| Shell isolation | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
- `crates/nexa-gui/src/tools/hssk/confirm_production.rs` (`has_active_dialog` guard)
- `crates/nexa-gui/src/shell/root.rs` (`QuitApp` busy-check + `persist_state` delegation)
- `crates/nexa-gui/src/main.rs` (only if `AppRootView` needs a quit-guard callback matching `handle_window_close`)
- `crates/nexa-gui/src/shell/workspace_shell.rs` (only Windows update restart `:932-941` and `has_active_dialog` in `purge_old_reports_prompt` `:975-1005`)
- `crates/nexa-gui/src/shared/dialogs/{about.rs, legal.rs, sponsor.rs, support.rs}` (`has_active_dialog` guard)
- `crates/nexa-gui/src/i18n/{keys.rs, vi.rs, en.rs}` (for `InvalidLimit` / `RestartBlockedBusy` keys if added)
- `plans/README.md` (status row)

**Out of scope**:
- `crates/nexa-gui/src/tools/hssk/mod.rs` (TTL ticker perf is Plan `028`)
- `crates/nexa-gui/src/tools/hssk/results_panel.rs`
- `crates/nexa-gui/src/shell/{tool_manager_view.rs, history_view.rs}`
- Non-GUI crates

## Git workflow

- Branch: `advisor/024-gui-safety-gates-and-clean-quit`
- Commit style: Conventional Commits, e.g. `fix(nexa-gui): fix stream message drop, dry-run overwrite, limit parsing, and quit guards`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Fix `BatchJobController::start_batch` channel drain (`batch_job.rs:835-914`)

1. Extract a small helper `drain_batch_messages(rx: &mut mpsc::UnboundedReceiver<BatchStreamMsg>) -> (Vec<RowOutcome>, Vec<LogEvent>, Option<(usize, usize)>, Option<Result<RunOutcome, String>>, bool)` using:
   ```rust
   loop {
       match rx.try_recv() {
           Ok(BatchStreamMsg::Progress(d, t)) => latest_progress = Some((d, t)),
           Ok(BatchStreamMsg::Row(r)) => rows_batch.push(r),
           Ok(BatchStreamMsg::Log(l)) => logs_batch.push(l),
           Ok(BatchStreamMsg::Finished(out)) => {
               terminal = Some(Ok(out));
               break;
           }
           Ok(BatchStreamMsg::Failed(err)) => {
               terminal = Some(Err(err));
               break;
           }
           Err(mpsc::error::TryRecvError::Empty) => break,
           Err(mpsc::error::TryRecvError::Disconnected) => {
               disconnected = true;
               break;
           }
       }
   }
   ```
2. Replace `if finished || matches!(rx.try_recv(), ...)` at `:899` with `if finished || disconnected`. Never call `rx.try_recv()` outside `drain_batch_messages`.

**Verify**: `cargo test -p nexa-gui --locked` → all pass.

### Step 2: Stop `persist_run_controls` from overwriting global `ui.batch_defaults` (`batch_workspace.rs:716-736`)

1. In `BatchWorkspaceView::persist_run_controls`, remove lines `:725-727` (`ui.batch_defaults.delay = ...`, `.limit = ...`, `.dry_run = ...`).
2. Keep persisting only `HsskUiSettings` (`mode`, `last_module_id`, `splitter_ratio`, `results_split_view`).

**Verify**: `cargo check -p nexa-gui --locked` → exit 0.

### Step 3: Strict row-limit parsing and scope-bound `last_dry_run_passed` (`batch_workspace.rs`, `batch_job.rs`)

1. In `batch_workspace.rs`: add a pure `pub(crate) fn parse_limit_input(raw: &str) -> Result<u32, ()>`:
   - `let trimmed = raw.trim();`
   - `if trimmed.is_empty() { return Ok(0); }`
   - Accept only ASCII digits parsing to `u32` `<= 1_000_000`; return `Err(())` for anything else (`"10a"`, `"1,000"`, `"-5"`, `"1000001"`, overflow).
2. Store or query limit validity in `BatchWorkspaceView`:
   - In `sub_limit` (`:333-336`), `request_start_run` (`:1097-1163`), and `launch_batch_run` (`:1165-1229`): if `parse_limit_input` returns `Err(())`, disable/refuse Start (add `StartBlockReason::InvalidLimit` or show an error notice in `request_start_run` + early return in `launch_batch_run`) — NEVER convert malformed input to `0`!
   - Also check `parsed_limit` callers (`:2011`, `:2147` quick-action buttons): when invalid, treat safely without overwriting with `0`.
3. In `ContextSafetyState` (`batch_job.rs:99-135`):
   - Add `pub last_dry_run_limit: Option<usize>` (recorded on `Finished` when `last_dry_run_passed` becomes `true`, storing the `self.limit` used for that dry run, or `out.summary.total`).
   - In `BatchJobController::set_limit(&mut self, limit: usize, cx: &mut Context<Self>)` (`:516-519`): if `self.safety.last_dry_run_passed` and the new `limit` expands scope beyond the rehearsed `last_dry_run_limit` (i.e. `last == Some(prev)` where `prev > 0 && (limit == 0 || limit > prev)`), clear `self.safety.last_dry_run_passed = false` (and `last_dry_run_limit = None`)!

**Verify**: `cargo test -p nexa-gui --locked` → all pass.

### Step 4: Enforce busy-run quit guards on `AppRootView`, Windows update restart, and modal stacking (`root.rs`, `workspace_shell.rs`, `dialogs/*`, `confirm_production.rs`)

1. In `crates/nexa-gui/src/shell/root.rs:237-240` (and `main.rs` if passing a handler or extending `Workspace` bounds cleanly):
   - Extract a shared quit path matching `handle_window_close` (`main.rs:86-114`): when `QuitApp` fires on `AppRootView`, check if the active screen is `Workspace` and `is_busy(cx)`. If busy, call `cancel_all_for_close(window, cx)` and do NOT call `cx.quit()`. Otherwise call `persist_state(cx)`, `record_window_geometry(window)`, and `cx.quit()`.
2. In `crates/nexa-gui/src/shell/workspace_shell.rs:932-942` (Windows update install dialog):
   - Capture `shell = cx.entity().downgrade()` in `"win-upd-yes"`'s `on_click`. Check `is_busy(cx)` -> if busy, close dialog, push warning notice/notification, and do NOT quit! Otherwise call `persist_state(cx)`, run `open::that_detached(&path_launch)` (or `open::that(&path_launch)`), and call `cx.quit()` ONLY on `Ok(())` (on `Err`, set `shell_notice` error and do NOT quit).
3. Add `if window.has_active_dialog(cx) { return; }` at the top of `open_confirm_production_dialog`, `open_support_dialog`, `open_legal_dialog`, `open_about_dialog`, `open_sponsor_dialog`, and `WorkspaceShellView::purge_old_reports_prompt`.

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked` and `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` → all pass.

## Test plan

In `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs` (`#[cfg(test)]`) and `batch_workspace.rs` (`#[cfg(test)]`):
1. `drain_batch_messages_captures_finished_sent_right_before_disconnect`: send `Row`, `Finished`, and drop sender; call `drain_batch_messages` once; assert `Finished` is returned and `disconnected` handling does not drop it.
2. `parse_limit_input_rejects_malformed_and_overflow`: `""` -> `Ok(0)`, `"0"` -> `Ok(0)`, `"25"` -> `Ok(25)`, `"1000000"` -> `Ok(1_000_000)`, `"10a"` / `"1,000"` / `"-1"` / `"1000001"` / `"99999999999999"` -> `Err(())`.
3. `expanding_limit_clears_last_dry_run_passed_while_shrinking_preserves_it`: rehearsed at `limit = 1` -> setting `limit = 10` or `limit = 0` clears `last_dry_run_passed`; rehearsed at `limit = 10` -> setting `limit = 5` keeps it `true`.
4. `persist_run_controls_never_mutates_global_batch_defaults`: verify `UiSettings::batch_defaults` stays untouched.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` exits 0 with all new tests passing
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row for `024` updated to `DONE`

## STOP conditions

Stop and report back (do not improvise) if:
- Any excerpt in "Current state" does not match live files at `461e4c2`.
- Adding a new `TextKey` breaks i18n parity tests in `crates/nexa-gui/src/i18n/mod.rs`.
- Shell isolation grep fails.
- A step's verification fails twice.

## Maintenance notes

- `SettingsView` is now the sole writer of `UiSettings::batch_defaults`; tool workspaces own only tool-scoped settings in `UiSettings::tool_settings`.
- Any future modal dialog added to `nexa-gui` must start with `if window.has_active_dialog(cx) { return; }`.
