# Plan 033: Fix GUI Controller Generation IDs, Reset Leaks, Modal Locks, and Tab State Consistency

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat dfa8b47..HEAD -- crates/nexa-gui/src/shell/controllers/history.rs crates/nexa-gui/src/shell/history_view.rs crates/nexa-gui/src/shared/dialogs/support.rs crates/nexa-gui/src/tools/hssk/results_panel.rs crates/nexa-gui/src/tools/hssk/batch_workspace.rs crates/nexa-gui/src/shell/workspace_shell.rs crates/nexa-gui/src/shell/tool_manager_view.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P2
- **Effort**: M
- **Risk**: LOW
- **Depends on**: [plans/024-gui-safety-gates-and-clean-quit.md](024-gui-safety-gates-and-clean-quit.md)
- **Category**: bug
- **Planned at**: commit `dfa8b47`, 2026-12-07

## Why this matters

Six small GUI state-consistency bugs allow stale async responses, leftover filters, unlocked in-flight dialogs, or desynced tab/selection state:
1. `HistoryController` (`controllers/history.rs:102-131`) has no refresh generation ID (`refresh_gen`), so rapid filter switches can let an older slow query overwrite newer results; meanwhile `HistoryView`'s `"hist-err-dismiss"` button (`history_view.rs:914-922`) only clears `open_error`, leaving `ctrl.last_error()` visible on the next frame.
2. The Support Bundle modal (`support.rs:162-232`) keeps `.keyboard(true)`, Cancel enabled, and the *"Include events"* checkbox enabled while an export is actively running.
3. `ResultsPanel::reset` / `ResultTableModel::reset` (`results_panel.rs:537-545, 1306-1334`) does not clear `filter_text`, `problems_only`, or `filter_input`, and `render_td` (`:992, 1021`) builds cell `ElementId`s from `row.row_index * 16 + logical` (colliding if duplicate row numbers appear).
4. `BatchWorkspaceView::load_workbook_for_mode` (`:696-715`) and `switch_to_mode` (`:1038-1055`) assign `self.active_tab = WorkspaceTab::Mode(mode)` without reading back the clamped `b.batch_mode()`.
5. `WorkspaceShellView::close_tab` (`workspace_shell.rs:1351-1370`) re-activates the already-active tab when closing a background tab and omits `can_switch_to(&neighbor, cx)` when closing the active tab.
6. `ToolManagerView::handle_list_key_down` (`tool_manager_view.rs:355-400`) indexes `selected_tool_id` directly against `filtered`, failing to treat `filtered[0]` as selected when `selected_tool_id` was filtered out (unlike `Render::render` at `:1418-1420`).

## Current state

- `crates/nexa-gui/src/shell/controllers/history.rs:40-47, 102-131`: `HistoryController` has no `refresh_gen: u64` and no `clear_error` method.
- `crates/nexa-gui/src/shell/history_view.rs:287-290, 914-922`: `banner_error = self.open_error.clone().or_else(|| ctrl.last_error().map(ToOwned::to_owned))`, and `on_dismiss` only clears `v.open_error = None`.
- `crates/nexa-gui/src/shared/dialogs/support.rs:162-232`: `dialog.keyboard(true)` (missing `.overlay_closable(!busy).close_button(!busy).keyboard(!busy)`), `support-cancel` has no `.disabled(busy)`, and `support-include-events` has no `.disabled(self.busy)`.
- `crates/nexa-gui/src/tools/hssk/results_panel.rs:537-545, 992, 1021, 1306-1334`: `ResultTableModel::reset` leaves `filter_text` and `problems_only` untouched; `ResultsPanel::reset` leaves `filter_input` and `filter_epoch` untouched; `render_td` uses `row.row_index * 16 + logical`.
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:696-715, 1038-1055`: sets `self.active_tab` from raw parameter instead of clamped `self.batch.read(cx).batch_mode()`.
- `crates/nexa-gui/src/shell/workspace_shell.rs:1351-1370`: calls `self.activate_target(next, window, cx)` unconditionally whenever `tab_state.close(&target)` returns `true`.
- `crates/nexa-gui/src/shell/tool_manager_view.rs:355-400, 1418-1420`: `current_ix` is `None` when `selected_tool_id` is absent from `filtered`, while `Render` falls back to `filtered.first()`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Full clippy | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| GUI tests | `cargo test -p nexa-gui --locked` | all pass |
| Shell isolation guard | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-gui/src/shell/controllers/history.rs`
- `crates/nexa-gui/src/shell/history_view.rs`
- `crates/nexa-gui/src/shared/dialogs/support.rs`
- `crates/nexa-gui/src/tools/hssk/results_panel.rs`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
- `crates/nexa-gui/src/shell/workspace_shell.rs`
- `crates/nexa-gui/src/shell/tool_manager_view.rs`

**Out of scope**:
- `crates/nexa-gui/src/shell/controllers/updater.rs` (owned by Plan `032`).
- `crates/nexa-tabular/src/excel/failed_rows.rs`.
- Non-GUI crates.

## Git workflow

- Branch: `advisor/033-gui-controllers-and-state-consistency`
- Commit message style: `fix(gui): harden controller generation IDs, results reset, support lock, and tab state`
- Do NOT push or open a PR unless instructed.

## Steps

### Step 1: Add `refresh_gen` and `clear_error` to `HistoryController` + fix `HistoryView` dismiss

1. In `crates/nexa-gui/src/shell/controllers/history.rs`:
   - Add `refresh_gen: u64` field (initialized `0` in `new`).
   - Add `pub fn clear_error(&mut self, cx: &mut Context<Self>) { if self.last_error.take().is_some() { cx.notify(); } }`.
   - In `refresh` (`:102-131`): increment `self.refresh_gen = self.refresh_gen.wrapping_add(1); let gen = self.refresh_gen;` and in the `spawn_tokio_once` callback return early if `this.refresh_gen != gen`.
2. In `crates/nexa-gui/src/shell/history_view.rs:914-922`:
   - In `"hist-err-dismiss"` `on_dismiss` closure, call `v.controller.update(cx, |c, cx| c.clear_error(cx));` alongside `v.open_error = None; cx.notify();`.

**Verify**: `cargo test -p nexa-gui --lib shell::history_view` → pass.

### Step 2: Lock Support Bundle dialog while exporting (`crates/nexa-gui/src/shared/dialogs/support.rs`)

- In `SupportDialogState::render` (`support.rs:162-169`): disable `Checkbox::new("support-include-events")` when `self.busy` (`.disabled(self.busy)`).
- In `open_support_dialog` (`:198-232`):
  - Set `.keyboard(!busy).overlay_closable(!busy).close_button(!busy)` and `.on_cancel(move |_, _, cx| !state_cancel.read(cx).busy)`.
  - Add `.disabled(busy)` to `Button::new("support-cancel")` and `Button::new("support-save")`.

**Verify**: `cargo check -p nexa-gui` → compiles cleanly.

### Step 3: Clear filters & fix cell IDs in `ResultsPanel`, clamp `active_tab` in `BatchWorkspaceView`

1. In `crates/nexa-gui/src/tools/hssk/results_panel.rs`:
   - In `ResultTableModel::reset` (`:537-545`), add `self.filter_text.clear();` and `self.problems_only = false;`.
   - In `ResultsPanel`, track a `pending_clear_filter_input: bool` flag (or pass `window` if callers always have it — using `pending_clear_filter_input = true` processed at the start of `Render::render` avoids changing `reset(&mut self, for_validation, cx)` callers without `window`!). Bump `self.filter_epoch = self.filter_epoch.wrapping_add(1);` in `ResultsPanel::reset` and clear `self.filter_input` safely on next render when `pending_clear_filter_input` is set (also clear `pending_clear_filter_input = false` when user edits `filter_input`). Also ensure `set_validation_failed` resets cleanly.
   - In `ResultsTableDelegate::render_td` (`:992, 1021`), replace `("cell", row.row_index * 16 + logical)` with `("cell", row_ix.saturating_mul(16).saturating_add(logical))`.
2. In `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`:
   - Extract a tiny helper `fn clamped_mode_tab(&self, cx: &App) -> WorkspaceTab { WorkspaceTab::Mode(self.batch.read(cx).batch_mode()) }`.
   - Update `load_workbook_for_mode` (`:710`) and `switch_to_mode` (`:1045`) to set `self.active_tab` *after* `self.batch.update(cx, |b, cx| b.set_batch_mode(..., cx))` using `self.clamped_mode_tab(cx)`.

**Verify**: `cargo test -p nexa-gui --lib tools::hssk::results_panel && cargo test -p nexa-gui --lib tools::hssk::batch_workspace` → pass.

### Step 4: Fix `close_tab` in `WorkspaceShellView` and keyboard fallback in `ToolManagerView`

1. In `crates/nexa-gui/src/shell/workspace_shell.rs:1351-1370`:
   - When `target == self.nav_target`, find `neighbor` and guard with `if !self.can_switch_to(&neighbor, cx) || self.guard_unsaved_leave(&neighbor, window, cx) { return; }`.
   - After `if self.tab_state.close(&target)`, capture `let was_active = target == self.nav_target;` before closing, and call `self.activate_target(next, window, cx)` **only** when `was_active || next != self.nav_target` (otherwise just `cx.notify()`).
2. In `crates/nexa-gui/src/shell/tool_manager_view.rs:355-400`:
   - Extract a pure helper `resolve_list_key_next_id(filtered_ids: &[&str], current_id: Option<&str>, key: &str) -> Option<String>` (mirrors `Render::render`'s fallback where `None` or missing ID defaults visually to index `0`):
     - `let effective_ix = current_id.and_then(|id| filtered_ids.iter().position(|fid| *fid == id)).unwrap_or(0);`
     - `"up"` → `effective_ix.saturating_sub(1)`
     - `"down"` → `(effective_ix + 1).min(filtered_ids.len() - 1)`
     - `"home"` → `0`, `"end"` → `filtered_ids.len() - 1`
     - `"enter"` → acts on `filtered[effective_ix]` (only when enabled).
   - Call the helper from `handle_list_key_down` so `filtered` key navigation works identically even before an explicit click when filters change.

### Step 5: Add unit tests & run full GUI/lint verification

- Add unit tests in:
  - `crates/nexa-gui/src/tools/hssk/results_panel.rs`: `ResultTableModel::reset` clears `filter_text` and `problems_only`.
  - `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`: `load_workbook_for_mode` / `switch_to_mode` clamps unsupported mode tab (`BatchMode::Update` → `WorkspaceTab::Mode(BatchMode::Create)`).
  - `crates/nexa-gui/src/shell/tool_manager_view.rs`: `resolve_list_key_next_id` handles filtered-out selection on `down`/`up`/`enter`.
- Note: Full `HistoryController` entity/async generation-ID tests are covered in Plan `034`.

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked && ! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` → all pass, 0 warnings, 0 shell isolation violations.

## Test plan

- `results_panel.rs`: `reset()` clears `filter_text` and `problems_only`, preserves no stale filter state.
- `batch_workspace.rs`: unsupported `BatchMode::Update` tab clamps to `BatchMode::Create`.
- `tool_manager_view.rs`: `down` from stale filtered-out `selected_tool_id` advances from index `0` to `1`; `enter` selects `filtered[0]`.
- `cargo test -p nexa-gui --locked` passes cleanly.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test -p nexa-gui --locked` exits 0
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` returns 0 matches
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:
- `workspace_shell.rs` or `batch_workspace.rs` drifted from concurrent Plans `030`/`031`/`032` and the conflict is non-trivial.
- `Dialog` or `Checkbox` API in `gpui-kit 0.11` lacks expected `.disabled(...)` or `.on_cancel(...)` methods (verify against `login_dialog.rs:96-101` first).
- Any verification fails twice.

## Maintenance notes

- **Overlap note**: `workspace_shell.rs` is also touched by Plan `032` (updater card / removing `render_update_banner` — disjoint from `close_tab`); `batch_workspace.rs` and `results_panel.rs` are also touched by Plan `030` (Band 4 / hint text — disjoint lines). Re-run drift check before starting.
