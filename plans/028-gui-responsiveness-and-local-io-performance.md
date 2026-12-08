# Plan 028: Eliminate UI-thread Keychain/SQLite polling and optimize local SQLite, Excel, and table bottlenecks

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `028`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 461e4c2..HEAD -- crates/nexa-gui/src/tools/mod.rs crates/nexa-gui/src/tools/hssk/mod.rs crates/nexa-gui/src/shell/workspace_shell.rs crates/nexa-gui/src/shell/tool_manager_view.rs crates/nexa-gui/src/tools/hssk/results_panel.rs crates/nexa-gui/src/tools/hssk/batch_workspace.rs crates/nexa-gui/src/tools/hssk/account_switcher.rs crates/nexa-gui/src/tools/hssk/module_config_panel.rs crates/nexa-platform/src/storage/sqlite.rs crates/nexa-tabular/src/excel/reader.rs crates/nexa-tool-hssk/src/services/autofill.rs crates/nexa-tool-hssk/src/health_checkup/api.rs`
> Execute **after Plans `024` and `025`** have landed (`024` & `025` modify `workspace_shell.rs`, `batch_workspace.rs`, and `autofill.rs`). Compare "Current state" excerpts against live code before editing; on a mismatch, treat it as a STOP condition.

## Status

- **Priority**: P2
- **Effort**: M
- **Risk**: LOW
- **Depends on**: `plans/024-gui-safety-gates-and-clean-quit.md`, `plans/025-batch-locks-report-durability-and-autofill-safety.md`
- **Category**: perf
- **Planned at**: commit `461e4c2`, 2026-12-06

## Why this matters

While signed in to HSSK, `HsskToolCoordinator` (`tools/hssk/mod.rs:226-261, 344`) fires `ToolShellEvent::StateChanged` every 1 second at idle and on every 120ms batch flush (`obs_batch`). `WorkspaceShellView` (`workspace_shell.rs:701-705`) handles every event synchronously on the GPUI main thread by calling `list_snapshots` **twice** (`refresh_tool_snapshots` + `tool_manager_view.refresh`), triggering 2× OS Keychain IPC calls, 2× `profile.json` disk reads, and 7+ SQLite queries per tick—contending on `SqliteStore`'s `Mutex<Connection>` against `PRAGMA synchronous = FULL` batch ledger writes. Five additional local bottlenecks compound UI and batch latency: synchronous retention-purge `rmtree` + 17 blocking `open::that` UI calls, an unindexed `LIKE ... ESCAPE` full-table scan in `SqliteStore::lookup_unique_record_id_by_prefix`, eager full-table TSV serialization on right-click & `O(N log N)` i18n renders during sort in `ResultsPanel`, triple Excel workbook parsing in `autofill.rs` + per-row header cloning in `reader.rs`, and repeated `normalize_vi` calls across catalog scans.

## Current state

- `crates/nexa-gui/src/tools/mod.rs:97-109` — single `ToolShellEvent::StateChanged` variant.
- `crates/nexa-gui/src/tools/hssk/mod.rs:226-232, 344` — both `obs_batch` and `tick_session_ttl` emit `ToolShellEvent::StateChanged`.
- `crates/nexa-gui/src/shell/workspace_shell.rs:701-705` — calls BOTH `self.refresh_tool_snapshots(cx)` and `self.tool_manager_view.update(cx, |v, cx| v.refresh(cx))`; `:873-889` (`run_auto_purge_on_launch`) and `:975-1052` (`purge_old_reports_prompt`) run `find_old_runs`/`purge_runs` on UI thread; 17 UI-thread `open::that` calls across `workspace_shell.rs` (`613, 945, 966, 1627, 1739, 1801`), `results_panel.rs` (`2525, 2551, 2561`), `batch_workspace.rs` (`948, 1855, 1965`), `account_switcher.rs` (`191, 228`), and `module_config_panel.rs` (`573, 595`).
- `crates/nexa-gui/src/shell/tool_manager_view.rs:256-272` — `refresh()` re-queries `list_snapshots` AND loops `can_move_in_sidebar(snap.id())` per tool (`O(N)` extra SQLite queries).
- `crates/nexa-platform/src/storage/sqlite.rs:270-295` — `lookup_unique_record_id_by_prefix` uses `dedup_key LIKE ?2 ESCAPE '\' LIMIT 2`, defeating `PRIMARY KEY (namespace, dedup_key)` range seeks.
- `crates/nexa-gui/src/tools/hssk/results_panel.rs:792-840, 1038-1050` — `context_menu` eagerly runs `self.model.all_visible_tsv()`, `row_matches` lowercases `filter_text` per row, and `sort_visible` calls `logical_cell(...).to_lowercase()` inside `sort_by`.
- `crates/nexa-tabular/src/excel/reader.rs:946-1027` & `crates/nexa-tool-hssk/src/services/autofill.rs:353-366, 878` — `autofill` opens the same `.xlsx` 3 times (`inspect_target_sheet`, `reader::read_rows`, `write_enriched_copy`), and `reader.rs` clones `ordered_headers` on every row.
- `crates/nexa-tool-hssk/src/health_checkup/api.rs:206-259, 450-533` — `match_admin_unit`, `resolve_exam_type`, `resolve_exam_object` re-run `normalize_vi(&item.name)` per row.
- **Note**: Sequential throttled HTTP in `ThrottledApiClient` is an intentional safety invariant and MUST NOT be made concurrent.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Platform / Tabular / HSSK tests | `cargo test -p nexa-platform -p nexa-tabular -p nexa-tool-hssk --locked` | all pass |
| GUI tests | `cargo test -p nexa-gui --locked` | all pass |
| Full lint & test | `cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` | exit 0, all pass |
| Shell isolation | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-gui/src/tools/mod.rs`
- `crates/nexa-gui/src/tools/hssk/mod.rs`
- `crates/nexa-gui/src/shell/workspace_shell.rs`
- `crates/nexa-gui/src/shell/tool_manager_view.rs`
- `crates/nexa-gui/src/tools/hssk/{results_panel.rs, batch_workspace.rs, account_switcher.rs, module_config_panel.rs}`
- `crates/nexa-platform/src/storage/sqlite.rs`
- `crates/nexa-tabular/src/excel/reader.rs`
- `crates/nexa-tool-hssk/src/services/autofill.rs`
- `crates/nexa-tool-hssk/src/health_checkup/api.rs`
- Tests: `crates/nexa-platform/tests/storage_tests.rs`, `crates/nexa-tool-hssk/tests/health_checkup_tests.rs`, `crates/nexa-gui/src/tools/hssk/results_panel.rs` (`#[cfg(test)]`)
- `plans/README.md` (status row)

**Out of scope**:
- `crates/nexa-platform/src/api/client.rs` (sequential throttling must NOT be weakened!)
- `crates/nexa-platform/src/secrets.rs` (Plan `023`)
- `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs` (Plan `024`)

## Git workflow

- Branch: `advisor/028-gui-responsiveness-and-local-io-performance`
- Commit style: Conventional Commits, e.g. `perf(gui,platform,hssk): offload shell snapshots/purge and optimize SQLite/Excel hot paths`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Split `ToolShellEvent::ChromeChanged` vs `MetadataChanged` and deduplicate snapshot loading (`tools/mod.rs`, `tools/hssk/mod.rs`, `workspace_shell.rs`, `tool_manager_view.rs`)

1. In `crates/nexa-gui/src/tools/mod.rs`: replace `ToolShellEvent::StateChanged` with `ChromeChanged` (lightweight status-bar / header / busy-indicator repaint; zero Keychain or SQLite calls) and `MetadataChanged` (auth status, profile, catalog/KV count, or reset changed).
2. In `crates/nexa-gui/src/tools/hssk/mod.rs`:
   - `obs_batch` (`:226-228`) and `tick_session_ttl` (`:344`) emit `ToolShellEvent::ChromeChanged`. (Only emit `MetadataChanged` when session state/profile actually transitions, e.g. from `obs_session` or on `RunCompleted` / reset / cache clear!)
3. In `workspace_shell.rs`:
   - On `ChromeChanged`: call `self.sync_busy_tools(cx)` + `cx.notify()` only (NO `list_snapshots`!).
   - On `MetadataChanged` / `ToolManagerEvent` mutations: load `list_snapshots` on `cx.background_executor()` (with a generation counter to drop stale results) and apply the resulting `Vec<ManagedToolSnapshot>` once to both `self.tool_snapshots` and `ToolManagerView::apply_snapshots(snaps, cx)`.
4. In `tool_manager_view.rs`: add `apply_snapshots(&mut self, snaps: Vec<ManagedToolSnapshot>, cx: &mut Context<Self>)` that computes `move_caps` in-memory from `snaps` (already ordered!) instead of re-querying SQLite `N` times.

**Verify**: `cargo test -p nexa-gui --locked` → all pass.

### Step 2: Offload retention purge to background and replace UI-thread `open::that` (`workspace_shell.rs`, `tools/hssk/*`)

1. In `workspace_shell.rs`: run `find_old_runs` and `purge_runs` inside `cx.background_executor().spawn(...)` for both `run_auto_purge_on_launch` (`:873-889`) and `purge_old_reports_prompt` (`:975-1052`), posting notification + `history_controller.refresh(cx)` back via `cx.spawn`.
2. Replace the UI-thread `open::that(...)` calls at `workspace_shell.rs:{613,945,966,1627,1739,1801}`, `results_panel.rs:{2525,2551,2561}`, `batch_workspace.rs:{948,1855,1965}`, `account_switcher.rs:{191,228}`, and `module_config_panel.rs:{573,595}` with `open::that_detached(...)` (matching `history.rs:135`; leave Windows `"win-upd-yes"` error-checked launch from Plan `024` intact or use `open::that_detached` if checking `Result` synchronously is desired).

**Verify**: `cargo clippy -p nexa-gui --locked --all-targets -- -D warnings` → exit 0, 0 warnings.

### Step 3: Indexed B-tree prefix range seek in `SqliteStore::lookup_unique_record_id_by_prefix` (`sqlite.rs:270-295`)

1. Add a helper `next_binary_prefix(prefix: &str) -> Option<String>` (find the rightmost byte `< 0xFF` whose incremented byte forms valid UTF-8, or append `"\u{10FFFF}"` / slice up to valid char boundary and increment `char::from_u32` — wait: careful with UTF-8 string comparison in SQLite! Because SQLite compares `TEXT` as UTF-8 bytes, incrementing the last UTF-8 scalar or byte: specifically, find the last `char` in `prefix` with `ch != char::MAX`, or more simply, pop trailing `\u{10FFFF}` chars and replace the preceding `char` `c` with `char::from_u32(c as u32 + 1)` skipping surrogate `0xD800..=0xDFFF` — that gives the exact tightest valid UTF-8 string `upper` such that `s.starts_with(prefix) <==> s >= prefix && s < upper`!).
2. Query `WHERE namespace = ?1 AND dedup_key >= ?2 AND dedup_key < ?3 AND state = 'done' AND record_id IS NOT NULL AND record_id != '' LIMIT 2` (or omit `< ?3` when `next_binary_prefix` returns `None`).
3. Keep `escape_like_literal` only if still referenced elsewhere (`#[allow(dead_code)]` or remove if unused).

**Verify**: `cargo test -p nexa-platform --test storage_tests --locked` → all pass (including existing prefix escape/uniqueness test + new `EXPLAIN QUERY PLAN` test).

### Step 4: Lazy `ResultsPanel` TSV & `O(N)` sort/filter (`results_panel.rs:792-840, 1038-1050`)

1. In `ResultsTableDelegate::context_menu` (`:1038-1050`): do NOT call `self.model.all_visible_tsv()` eagerly on right-click; instead capture `cx.entity().downgrade()` (or `table` weak handle) and compute `table.read(cx).delegate().model.all_visible_tsv()` lazily inside the `"Copy All"` menu item's `on_click` handler!
2. In `ResultTableModel::rebuild_visible` (`:815-820`): compute `let needle = self.filter_text.trim().to_lowercase();` ONCE before iterating rows and pass `&needle` to `row_matches`.
3. In `ResultTableModel::sort_visible` (`:822-840`): precompute `Vec<(usize, String)>` (`row_idx`, lowercased `logical_cell`) in `O(N)` when `logical_col != 0`, then sort by the precomputed key instead of calling `logical_cell(...).to_lowercase()` inside `sort_by`.

**Verify**: `cargo test -p nexa-gui --locked` → all `results_panel` tests pass.

### Step 5: Single-open workbook in `autofill.rs` & pre-normalized `CatalogCache` (`reader.rs`, `autofill.rs`, `health_checkup/api.rs`)

1. In `crates/nexa-tabular/src/excel/reader.rs:946-1027`:
   - Hoist `let mut ordered_headers: Vec<String> = Vec::new();` computed once when `found_header` is set (`:1004`), instead of re-filtering/cloning per row (`:1024-1025`).
   - Extract `pub fn read_rows_from_range<F>(path_label: &Path, range: &Range<Data>, mapping: &MappingConfig, on_warning: Option<F>) -> Result<Vec<RawRow>, NexaError>` and delegate `read_rows` to it.
2. In `crates/nexa-tool-hssk/src/services/autofill.rs`: open the input workbook once in `run_offline_pass` (reusing the loaded sheet range for `inspect_target_sheet` + `reader::read_rows_from_range`) and avoid duplicate `open_workbook_auto` where practical.
3. In `crates/nexa-tool-hssk/src/health_checkup/api.rs:79-115, 206-259, 379-533, 663-817`: precompute `name_norm: String` (and `stripped_norm: String` for admin units/exam objects) when building `AdminUnitItem`, `ExamTypeItem`, and `ExamObjectItem` inside `CatalogCache` so `match_admin_unit`, `resolve_exam_type`, `resolve_exam_object`, and `resolve_job` compare precomputed slices with zero per-row allocations. (Check if any external test constructs `AdminUnitItem`/`ExamTypeItem`/`ExamObjectItem` literals directly — grep across `crates/` first! If so, provide constructors or keep `name_norm` private/cached inside `CatalogCache`.)

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` + shell isolation grep → all pass, 0 warnings.

## Test plan

1. **`crates/nexa-platform/tests/storage_tests.rs`**:
   - Existing `sqlite_lookup_unique_record_id_by_prefix_handles_uniqueness_escapes_and_isolation` passes untouched.
   - Add `sqlite_prefix_lookup_uses_primary_key_index_range_seek`: executes `EXPLAIN QUERY PLAN` on the exact SQL shape and asserts `SEARCH ledger_entries USING PRIMARY KEY` (not `SCAN`). Also tests multibyte Vietnamese UTF-8 prefixes + `0x10FFFF` boundary.
2. **`crates/nexa-gui/src/tools/hssk/results_panel.rs` (`#[cfg(test)]`)**:
   - Existing 14 `results_panel` tests pass + add unit test verifying `sort_visible` and `rebuild_visible` produce identical ordering/filtering across `Vi` & `En`.
3. **`crates/nexa-tool-hssk/tests/health_checkup_tests.rs` & `services_tests.rs`**:
   - All existing catalog matching and autofill tests pass unchanged.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` exits 0 with all new tests passing
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] `EXPLAIN QUERY PLAN` confirms `PRIMARY KEY` index seek (no full `SCAN`)
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row for `028` updated to `DONE`

## STOP conditions

Stop and report back (do not improvise) if:
- `AdminUnitItem`, `ExamTypeItem`, or `ExamObjectItem` structs are constructed with struct literals outside `health_checkup/api.rs` (store normalized keys in parallel wrapper structs inside `CatalogCache` instead of breaking public struct fields!).
- Any excerpt in "Current state" does not match live code after Plans `024`/`025`.
- A step's verification fails twice.

## Maintenance notes

- `ToolShellEvent::ChromeChanged` vs `MetadataChanged` separates 1Hz/120ms UI redraws from Keychain/SQLite metadata reloads; any future tool plugin emitting frequent progress updates should use `ChromeChanged`.
- `next_utf8_prefix` depends on UTF-8 byte ordering (`PRIMARY KEY (namespace, dedup_key)` without `COLLATE NOCASE`); do not add `NOCASE` to `ledger_entries.dedup_key`.
