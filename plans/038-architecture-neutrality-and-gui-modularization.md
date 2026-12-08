# Plan 038: Clean cross-crate HSSK neutrality, decouple `AppRuntime`, modularize GUI views, and prune `dead_code`

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git diff --stat 961550c..HEAD -- crates/nexa-tabular/src/excel/template.rs crates/nexa-tabular/src/excel/failed_rows.rs crates/nexa-batch/src/report.rs crates/nexa-tool-hssk/src/services/batch.rs crates/nexa-app/src/runtime.rs crates/nexa-gui/src/`
> Note: Plan `036` is expected to modify `failed_rows.rs`, `report.rs`, `runtime.rs`, and `batch_workspace.rs` before this plan runs. Execute `036` first, inspect post-`036` diffs on those files, and compare against the excerpts below before editing.

## Status

- **Priority**: P3 (strictly post-`v2.0.0` release cleanup, sequenced last)
- **Effort**: L
- **Risk**: MED
- **Depends on**: `plans/036-test-keychain-isolation-failed-rows-and-ci-polish.md`
- **Category**: tech-debt

## Why this matters

1. **Portal-agnostic crates still carry `"HSSK"` literals**: `crates/nexa-tabular/src/excel/failed_rows.rs:211` writes `"TỔNG HỢP DÒNG LỖI — HSSK"` and `template.rs:934, 938, 942` writes `"HƯỚNG DẪN SỬ DỤNG — MẪU ... HSSK"`, forcing future non-HSSK tools using `nexa-tabular` to inherit HSSK branding.
2. **Hidden plugin coupling in `nexa-app` and `nexa-gui/src/shell/`**: `AppRuntime` (`crates/nexa-app/src/runtime.rs:25`) stores `hssk: HsskToolRuntime` directly as a concrete field, and `AppServices::build_gui_tools` (`crates/nexa-gui/src/shell/root.rs:64`) directly references `crate::tools::hssk::HsskGuiToolPlugin` even though the shell isolation contract keeps `shell/` portal-agnostic.
3. **Oversized GUI files (`1,963`–`3,411` LOC) and suppressed dead code**: Four GPUI files (`results_panel.rs`, `batch_workspace.rs`, `workspace_shell.rs`, `tool_manager_view.rs`) range from ~2K to ~3.4K LOC each, and several modules suppress warnings with `#![allow(dead_code)]` alongside legacy `TextKey` variants and the unused `UpdateBannerState` alias (`controllers/updater.rs:58`).

## Current state

- `crates/nexa-tabular/src/excel/failed_rows.rs:211` — hardcodes `"TỔNG HỢP DÒNG LỖI — HSSK"`; `template.rs:102-116, 932-945` — `TemplateOptions` has `{ mode, examples, protect }` and `build_guide_sheet` hardcodes `"HƯỚNG DẪN SỬ DỤNG — MẪU NHẬP LIỆU HSSK"` / `CẬP NHẬT HỒ SƠ HSSK` / `XOÁ HỒ SƠ HSSK`.
- `crates/nexa-app/src/runtime.rs:20-26, 61-83, 113-115` — concrete `hssk: HsskToolRuntime` field and `pub fn hssk(&self) -> &HsskToolRuntime`.
- `crates/nexa-gui/src/shell/root.rs:61-66` & `crates/nexa-gui/src/tools/mod.rs:224-245` — `AppServices::build_gui_tools()` constructs `crate::tools::hssk::HsskGuiToolPlugin::new()` directly inside `shell/`.
- Large GPUI modules at `961550c`:
  - `crates/nexa-gui/src/tools/hssk/results_panel.rs` (`3,411` LOC): model/filter (`lines 203-886`), `TableDelegate` (`887-1122`), `ResultsPanel` (`1123-2106`), `Render` & detail drawer (`2107+`).
  - `crates/nexa-gui/src/tools/hssk/batch_workspace.rs` (`3,315` LOC): enums (`lines 60-150`), `BatchWorkspaceView` state/preflight (`392-2510`), banners (`2515-2797`), `Render` (`2798+`).
  - `crates/nexa-gui/src/shell/workspace_shell.rs` (`2,059` LOC): `WorkspaceShellView` navigation/tabs, status bar & footer, `Render` (`1744-1995`), `QuitGuardWorkspace` (`1996+`).
  - `crates/nexa-gui/src/shell/tool_manager_view.rs` (`1,963` LOC): filters/events (`lines 38-189`), `ResetConfirmState` (`190-237`), `ToolManagerView` actions & master list (`238-1402`), `Render` & detail pane (`1403+`).
- Unused suppressions & aliases:
  - `crates/nexa-gui/src/shell/controllers/updater.rs:57-58` — `#[allow(dead_code)] pub type UpdateBannerState = UpdateState;`
  - Blanket `#![allow(dead_code)]` on `guide_view.rs:1`, `settings_view.rs:1`, `shared/components/pill_tabs.rs:1`, `shared/components/tab_strip.rs:1`, and `#[allow(dead_code)]` on `TextKey` (`crates/nexa-gui/src/i18n/keys.rs:2`, including obsolete `ToolManagerPlaceholderTitle`/`Desc` at `lines 60-61`).

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format | `cargo fmt --all -- --check` | exit 0 |
| Clippy | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Foundation neutrality | `! grep -rniE "hssk\|hososuckhoe" crates/nexa-sdk/src/ crates/nexa-tabular/src/ crates/nexa-batch/src/` | exit 0 (no matches) |
| Shell isolation | `! grep -rniE "nexa_tool_hssk\|crate::tools::hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (no matches) |
| Workspace tests | `cargo test --workspace --locked` | all pass |

## Scope

**In scope**:
- `crates/nexa-tabular/src/excel/{template.rs, failed_rows.rs}`
- `crates/nexa-batch/src/report.rs`
- `crates/nexa-tool-hssk/src/services/batch.rs`
- `crates/nexa-app/src/runtime.rs`
- `crates/nexa-gui/src/tools/mod.rs`
- `crates/nexa-gui/src/shell/root.rs`
- `crates/nexa-gui/src/tools/hssk/results_panel.rs` -> `results_panel/` submodules
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs` -> `batch_workspace/` submodules
- `crates/nexa-gui/src/shell/workspace_shell.rs` -> `workspace_shell/` submodules
- `crates/nexa-gui/src/shell/tool_manager_view.rs` -> `tool_manager_view/` submodules
- `crates/nexa-gui/src/shell/controllers/updater.rs`
- `crates/nexa-gui/src/shell/{guide_view.rs, settings_view.rs}`
- `crates/nexa-gui/src/shared/components/{pill_tabs.rs, tab_strip.rs}`
- `crates/nexa-gui/src/i18n/{keys.rs, vi.rs, en.rs}` (and existing test files only where callers/assertions need `brand_label`)

**Out of scope**:
- Changing any behavioral logic, HTTP API payload, SQLite schema, `health_checkup/schema.rs`, or `tests/golden/vi_messages_golden.json`.
- Renaming `OsKeyringStore`'s legacy Windows credential cleanup constant (`LEGACY_HSSK_KEYRING_USER` in `crates/nexa-platform/src/secrets.rs:424`), GitHub repo slug (`updater.rs:26`), or `tracing` log filter targets (`logging.rs:184`).

## Git workflow

- Branch from `main` (after `036` is merged): `advisor/038-neutrality-and-gui-modularization`
- Commit per step so each refactor step is independently reviewable (`git diff --stat`).
- Do NOT push or open a PR unless instructed.

## Steps

### Step 1: Parameterize tool branding in `nexa-tabular` (`template.rs` & `failed_rows.rs`)

1. In `crates/nexa-tabular/src/excel/template.rs`:
   - Add `pub brand_label: Option<&'static str>` to `TemplateOptions` (`Default`: `None`).
   - Update `build_guide_sheet` to take `brand_label: Option<&str>`. Build neutral defaults (`"HƯỚNG DẪN SỬ DỤNG — MẪU NHẬP LIỆU"`, `"HƯỚNG DẪN SỬ DỤNG — MẪU CẬP NHẬT HỒ SƠ"`, `"HƯỚNG DẪN SỬ DỤNG — MẪU XOÁ HỒ SƠ"`) and append `" {label}"` when `brand_label.map(str::trim).filter(|s| !s.is_empty())` is `Some(label)`.
2. In `crates/nexa-tabular/src/excel/failed_rows.rs`:
   - Add `pub brand_label: Option<&'a str>` to `FailedRowsOptions<'a>` (introduced in Plan `036`, `Default`: `None`).
   - Change line `211` hero title from `"TỔNG HỢP DÒNG LỖI — HSSK"` to `"TỔNG HỢP DÒNG LỖI"` when `brand_label` is empty/`None`, or `format!("TỔNG HỢP DÒNG LỖI — {}", label.trim().to_uppercase())` when `Some(label)`.
   - Update `failed_rows.rs`'s unit test (line `499`) to assert `"TỔNG HỢP DÒNG LỖI"` on default options and test `brand_label: Some("DEMO")` explicitly.
3. In `crates/nexa-batch/src/report.rs` (`FailedRowsSink::write`):
   - Set `brand_label: (!ctx.tool_id.trim().is_empty()).then_some(ctx.tool_id)` on `FailedRowsOptions`.
4. In `crates/nexa-tool-hssk/src/services/batch.rs`:
   - Set `brand_label: Some("HSSK")` on `TemplateOptions` inside `generate_template` and `generate_template_async` callers (and CLI/GUI `TemplateOptions` sites inside `nexa-tool-hssk` / `nexa-cli` / `tools/hssk/`).

**Verify**: `! grep -rniE "hssk|hososuckhoe" crates/nexa-sdk/src/ crates/nexa-tabular/src/ crates/nexa-batch/src/` exits 0; `cargo test -p nexa-tabular -p nexa-batch -p nexa-tool-hssk --locked` passes.

### Step 2: Decouple `AppRuntime` tool-runtime registry & `GuiToolRegistry::with_builtin_tools()`

1. In `crates/nexa-app/src/runtime.rs`:
   - Replace the concrete field `hssk: HsskToolRuntime` with `tool_runtimes: HashMap<TypeId, Arc<dyn Any + Send + Sync>>` (preserving `#[derive(Clone)]`).
   - Add:
     - `pub fn register_tool_runtime<R: Any + Send + Sync>(&mut self, runtime: R)`
     - `pub fn tool_runtime<R: Any + Send + Sync>(&self) -> Option<&R>` (calling `self.tool_runtimes.get(&TypeId::of::<R>()).and_then(|arc| arc.downcast_ref::<R>())`)
   - In `with_backends_and_registry`, insert `HsskToolRuntime::new(context.clone(), hssk_config)` into `tool_runtimes`.
   - Keep `pub fn hssk(&self) -> &HsskToolRuntime` delegating to `self.tool_runtime::<HsskToolRuntime>().expect("built-in HsskToolRuntime is registered")` so existing callers remain ergonomic and future tools can register their own runtimes cleanly without adding fields to `AppRuntime`.
2. In `crates/nexa-gui/src/tools/mod.rs` and `crates/nexa-gui/src/shell/root.rs`:
   - Add `pub fn with_builtin_tools() -> Self` on `GuiToolRegistry` (`crates/nexa-gui/src/tools/mod.rs`) registering `Arc::new(crate::tools::hssk::HsskGuiToolPlugin::new())`.
   - Replace `AppServices::build_gui_tools()` (`crates/nexa-gui/src/shell/root.rs:62-66`) with `GuiToolRegistry::with_builtin_tools()`.

**Verify**: `! grep -rniE "nexa_tool_hssk|crate::tools::hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0; `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0.

### Step 3: Split the 4 multi-thousand-line GPUI view files into cohesive submodules (behavior-preserving)

Split one file at a time (running `cargo test -p nexa-gui --locked` after each split) without altering public API paths or behavior:
1. `crates/nexa-gui/src/tools/hssk/results_panel.rs` -> directory module `crates/nexa-gui/src/tools/hssk/results_panel/`:
   - `model.rs` (`ResultsPanelEvent`, `ResultsTab`, `ResultsChromeState`, `RowDetail`, `ValidationProblem`, `StatusFilterKey`, `RowPayload`, `ResultRow`, `LogBuffer`, `ResultTableModel`)
   - `table_delegate.rs` (`CounterBadge`, `ResultsTableDelegate`, `TableDelegate` impl)
   - `detail_drawer.rs` (row detail & summary footer rendering helpers)
   - `mod.rs` (`ResultsPanel`, `Render` impl, public re-exports preserving `crate::tools::hssk::results_panel::*`)
   - `tests.rs` (`#[cfg(test)]`)
2. `crates/nexa-gui/src/tools/hssk/batch_workspace.rs` -> directory module `crates/nexa-gui/src/tools/hssk/batch_workspace/`:
   - `mod.rs` (`WorkspaceTab`, `BatchWorkspaceEvent`, `StartBlockReason`, `FacilityBannerActionKind`, `BatchWorkspaceView`, public re-exports)
   - `preflight.rs` (limit parsing, readiness, dry-run/live/autofill launch handlers)
   - `banners.rs` (`render_banners`, autofill summary strip)
   - `render.rs` (`Render` impl + step panes)
   - `tests.rs` (`#[cfg(test)]`)
3. `crates/nexa-gui/src/shell/workspace_shell.rs` -> directory module `crates/nexa-gui/src/shell/workspace_shell/`:
   - `mod.rs` (`WorkspaceEvent`, `WorkspaceShellView`, `Drop`, `Focusable`, `QuitGuardWorkspace`)
   - `navigation.rs` (sidebar/tab-strip switching, history artifact routing, tool enable/disable sync)
   - `status_bar.rs` (status bar & update card slot)
   - `render.rs` (`Render` impl)
   - `tests.rs` (`#[cfg(test)]`)
4. `crates/nexa-gui/src/shell/tool_manager_view.rs` -> directory module `crates/nexa-gui/src/shell/tool_manager_view/`:
   - `mod.rs` (`ToolFilterTab`, `ToolManagerEvent`, `ToolManagerView`)
   - `detail_pane.rs` (tool detail card, workflows, directories, auth/cache actions)
   - `reset_dialog.rs` (`ResetConfirmState` + reset modal)
   - `render.rs` (`Render` impl & master list)
   - `tests.rs` (`#[cfg(test)]`)

Ensure every resulting `.rs` file is `< 1,200` LOC (verified with `wc -l`).

**Verify**: `cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked` → all pass, zero warnings.

### Step 4: Prune unused `UpdateBannerState`, dead `TextKey` variants, and blanket `#![allow(dead_code)]`

1. Delete `#[allow(dead_code)] pub type UpdateBannerState = UpdateState;` in `crates/nexa-gui/src/shell/controllers/updater.rs:57-58` (check `shell/controllers/mod.rs` re-exports too).
2. Remove `#![allow(dead_code)]` from `guide_view.rs:1`, `settings_view.rs:1`, `pill_tabs.rs:1`, `tab_strip.rs:1`, and remove `#[allow(dead_code)]` from `TextKey` (`crates/nexa-gui/src/i18n/keys.rs:2`).
3. Delete or wire every dead helper/variant reported by `cargo clippy --workspace --locked --all-targets -- -D warnings` (removing dead `TextKey` variants such as `ToolManagerPlaceholderTitle` / `ToolManagerPlaceholderDesc` cleanly from `keys.rs`, `vi.rs`, and `en.rs` in lockstep).

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` → exit 0, zero warnings.

## Test plan

- Existing workspace unit + integration suites (`373+` tests) remain green across every step.
- Additional `nexa-tabular` unit assertions verify neutral default `"TỔNG HỢP DÒNG LỖI"` / `"HƯỚNG DẪN SỬ DỤNG — MẪU NHẬP LIỆU"` vs explicit `brand_label: Some("HSSK")`.
- Structural check verifies `wc -l` of all split submodules under `crates/nexa-gui/src/{shell,tools}/` is `< 1,200` lines each.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` passes with 0 failures
- [ ] `! grep -rniE "hssk|hososuckhoe" crates/nexa-sdk/src/ crates/nexa-tabular/src/ crates/nexa-batch/src/` exits 0
- [ ] `! grep -rniE "nexa_tool_hssk|crate::tools::hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] Every submodule created in Step 3 is under 1,200 lines (`wc -l`)
- [ ] `plans/README.md` status row for `038` updated to `DONE`

## STOP conditions

Stop and report back if:
- `plans/036` has not yet landed and `failed_rows.rs`, `report.rs`, `runtime.rs`, or `batch_workspace.rs` differ unexpectedly.
- Removing `#![allow(dead_code)]` reveals an intentional public trait/SDK surface (`GuiToolInstance` / `ToolShellEvent` in `tools/mod.rs`) needed for future tools — keep targeted `#[allow(dead_code)]` ONLY on SDK boundary methods (`tools/mod.rs`), not blanket crate/module ignores or dead `TextKey`s.

## Maintenance notes

- New Nexa tools added after `038` register their tool-owned state runtime via `AppRuntime::register_tool_runtime::<T>(...)` and their GUI plugin inside `GuiToolRegistry::with_builtin_tools()` without modifying `nexa-app`'s struct layout or `crates/nexa-gui/src/shell/`.
- Existing tests asserting exact `"TỔNG HỢP DÒNG LỖI — HSSK"` or `"HƯỚNG DẪN SỬ DỤNG — MẪU ... HSSK"` strings inside `nexa-tool-hssk` still see those exact titles via `brand_label: Some("HSSK")`.
