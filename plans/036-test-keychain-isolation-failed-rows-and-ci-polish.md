# Plan 036: Isolate CLI tests from OS Keychain, preserve custom `failed_rows.xlsx` sheets/headers, and harden `deny.toml` & GUI edge polish

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git diff --stat 961550c..HEAD -- crates/nexa-platform/src/secrets.rs crates/nexa-app/src/runtime.rs crates/nexa-cli/src/main.rs crates/nexa-cli/src/tools/manager.rs crates/nexa-cli/src/tools/hssk.rs crates/nexa-cli/tests/cli_e2e_tests.rs crates/nexa-tabular/src/excel/failed_rows.rs crates/nexa-batch/src/report.rs crates/nexa-gui/src/shell/update_widget.rs crates/nexa-gui/src/tools/hssk/batch_workspace.rs crates/nexa-gui/src/tools/hssk/pending_review_dialog.rs deny.toml .github/workflows/build.yml .env.example`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1
- **Effort**: S–M
- **Risk**: LOW
- **Depends on**: `plans/030-pending-verify-operator-review.md`, `plans/032-desktop-app-update-experience.md`, `plans/034-cli-and-gui-verification-depth.md`, `plans/035-ci-hardening-and-dependency-security-audit.md`
- **Category**: bug / tests / dx

## Why this matters

1. **OS Keychain prompts block CLI tests outside sandboxes**: `AppRuntime::open` hardcodes `Arc::new(OsKeyringStore)`. When `nexa-cli` unit tests and CLI E2E subprocesses inspect `"hssk"` auth status outside a sandbox (e.g. local macOS developer runs), `OsKeyringStore::get_secret` hits macOS Keychain and can hang waiting for a GUI Keychain ACL prompt on the freshly compiled test binary. Adding `NEXA_DISABLE_OS_KEYRING` support (`UnavailableSecretStore` + `default_secret_store()`) and `AppRuntime::open_with_secrets` keeps unit tests pure in-memory and E2E subprocesses deterministically sandboxed to `0o600` files in `NEXA_SECRETS_DIR`.
2. **`failed_rows.xlsx` reload fails on custom `mapping.sheet` or `mapping.header_row != 1`**: `write_failed_rows` hardcodes sheet `"Dữ liệu"` and row 1 headers, and `FailedRowsSink` drops `ctx.mapping.sheet` and `ctx.mapping.header_row`. Operators using custom sheets or header offsets cannot immediately reload `failed_rows.xlsx` with the same `mapping.yaml`.
3. **Pre-release CI & UI polish**: `Cargo.lock` pulls 3 transitive unmaintained crates via `gpui-kit 0.11.0` (`paste`, `instant`, `rustls-pemfile`) that can trip `cargo-deny` without `unmaintained = "workspace"` in `deny.toml`; `build.yml` uses case-sensitive `grep -rnE` instead of `-rniE`; `update_widget.rs` advertises a pre-download SHA-256 verified badge before checksum verification runs and lacks `.overflow_hidden()` on sidebar card titles; and `batch_workspace.rs` attaches `"Review pending"` to unrelated blocker/notice banners while manual `record_id` input doesn't reject control characters like the CLI does.

## Current state

- `crates/nexa-app/src/runtime.rs:33-40` — `AppRuntime::open` hardcodes `OsKeyringStore`:
  ```rust
  pub fn open(settings: impl Borrow<AppSettings>) -> Result<Self, NexaError> {
      let settings = settings.borrow().clone();
      let db_path = settings.db_file()?;
      let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open(&db_path)?);
      let secrets: Arc<dyn SecretStore> = Arc::new(OsKeyringStore);
      let hssk_config = HsskConfig::from_env(&settings);
      Ok(Self::with_backends(settings, store, secrets, hssk_config))
  }
  ```
- `crates/nexa-cli/src/main.rs:149-156, 434-438, 470-472`, `crates/nexa-cli/src/tools/manager.rs:69-71, 101-104, 626-630`, `crates/nexa-cli/src/tools/hssk.rs:1001-1008, 1413-1417`, and `crates/nexa-cli/tests/cli_e2e_tests.rs:50-61` — CLI tests invoke `AppRuntime::open(&settings)` directly and E2E subprocesses inherit `OsKeyringStore`.
- `crates/nexa-tabular/src/excel/failed_rows.rs:190-198, 287-325, 332-441` and `crates/nexa-batch/src/report.rs:657-695` — `write_failed_rows` hardcodes `"Dữ liệu"`, 0-based row `0`, freeze at `(1, freeze_col)`, and `build_error_summary_sheet` hardcodes `excel_row = 2 + idx` and `"Dữ liệu"` in `internal_sheet_url`; `FailedRowsSink::write` calls `write_failed_rows_in_dir(ctx.run_dir, &entries)` without `ctx.mapping.sheet` or `ctx.mapping.header_row`.
- `crates/nexa-tabular/src/excel/reader.rs:713-720, 851-855, 971-988, 1053-1068` — `read_rows` requires exact `mapping.sheet` match if `Some(...)` and only auto-detects rows `1..=4` when `mapping.header_row == 1`; `row_at_1based` indexes relative to `range.start()`.
- `deny.toml:4-29` — `[advisories]` sets `ignore = []`, `yanked = "warn"` (missing `unmaintained = "workspace"`), and `[licenses].allow` includes unused `"Unicode-DFS-2016"` and `"OpenSSL"`.
- `.github/workflows/build.yml:44, 58` — `grep -rnE` (case-sensitive, unlike `crates/nexa-gui/tests/shell_isolation_tests.rs:39`); line 58 pins `EmbarkStudios/cargo-deny-action@bb119f768ea239e765aeaef5769558d4f21213aa` (verified against `refs/tags/v2.1.5^{}` — **do NOT change line 58**).
- `crates/nexa-gui/src/shell/update_widget.rs:226, 305, 370, 444, 538, 648-690`:
  - The 5 sidebar update title wrappers (`div().flex_1().min_w_0()`) omit `.overflow_hidden()`.
  - `open_update_details_dialog` sets `verified_badge = true` for `AvailableDownload` (line 660) and `Downloading` (line 685) even though SHA-256 verification only succeeds at `ReadyToInstall` (line 709).
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:2524-2592` — `wrap_banner` unconditionally calls `with_review_action(banner)`, attaching `"Review pending"` even to transient notices (`1)`), offline sign-in blockers (`2)`), and missing-facility blockers (`3)`).
- `crates/nexa-gui/src/tools/hssk/pending_review_dialog.rs:413-421` — trims manual `record_id` without rejecting ASCII/Unicode control characters (unlike `non_blank_portal_id` in `crates/nexa-cli/src/tools/hssk.rs:241-248`).

### Convention exemplars
- Secret errors & fallback: `crates/nexa-platform/src/secrets.rs:322-420` (`InMemorySecretStore`, `SecretStoreError::unavailable`).
- Non-blank portal ID check: `crates/nexa-cli/src/tools/hssk.rs:241-248` (`value.chars().any(char::is_control)`).
- Banner composition: `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:2549-2690`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format | `cargo fmt --all -- --check` | exit 0 |
| Clippy | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Tabular tests | `cargo test -p nexa-tabular --locked` | all pass |
| Batch tests | `cargo test -p nexa-batch --locked` | all pass |
| CLI tests | `cargo test -p nexa-cli --locked` | all pass without Keychain prompts |
| Full workspace tests | `cargo test --workspace --locked` | all pass |
| Shell isolation | `! grep -rniE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (no output) |

## Scope

**In scope**:
- `crates/nexa-platform/src/secrets.rs`
- `crates/nexa-app/src/runtime.rs`
- `crates/nexa-cli/src/main.rs`
- `crates/nexa-cli/src/tools/manager.rs`
- `crates/nexa-cli/src/tools/hssk.rs`
- `crates/nexa-cli/tests/cli_e2e_tests.rs`
- `.env.example`
- `crates/nexa-tabular/src/excel/failed_rows.rs`
- `crates/nexa-batch/src/report.rs`
- `deny.toml`
- `.github/workflows/build.yml`
- `crates/nexa-gui/src/shell/update_widget.rs`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
- `crates/nexa-gui/src/tools/hssk/pending_review_dialog.rs`
- `crates/nexa-gui/src/i18n/{keys.rs, vi.rs, en.rs}` (only if adding a validation message key for control-char `record_id` in `pending_review_dialog.rs`)

**Out of scope**:
- Changing `EmbarkStudios/cargo-deny-action@bb119f768ea239e765aeaef5769558d4f21213aa` in `.github/workflows/build.yml:58`.
- Splitting large GUI files or removing `"HSSK"` strings from `nexa-tabular` (deferred to `plans/038-architecture-neutrality-and-gui-modularization.md`).
- Editing `crates/nexa-tool-hssk/src/health_checkup/schema.rs` or `tests/golden/vi_messages_golden.json`.

## Git workflow

- Branch from `main`: `advisor/036-polish-keychain-failed-rows-ci`
- Conventional commits per step (e.g. `fix(cli,platform): isolate tests from OS Keychain via NEXA_DISABLE_OS_KEYRING`, `fix(tabular,batch): preserve custom sheet and header row in failed_rows.xlsx`).
- Do NOT push or open a PR unless instructed.

## Steps

### Step 1: Isolate CLI unit and E2E tests from OS Keychain

1. In `crates/nexa-platform/src/secrets.rs`:
   - Add `pub struct UnavailableSecretStore;` implementing `SecretStore`:
     - `get_secret_detailed`: `Err(SecretStoreError::unavailable("OS keyring disabled via NEXA_DISABLE_OS_KEYRING"))`
     - `delete_secret_detailed`: `Err(SecretStoreError::unavailable("OS keyring disabled via NEXA_DISABLE_OS_KEYRING"))`
     - `set_secret`: `Err("OS keyring disabled via NEXA_DISABLE_OS_KEYRING".to_string())`
     - `get_secret` / `delete_secret`: delegate to `*_detailed`.
   - Add `pub fn default_secret_store() -> Arc<dyn SecretStore>`: check `std::env::var("NEXA_DISABLE_OS_KEYRING").ok()`, trim and compare ASCII case-insensitively (`"1" | "true" | "yes"`); if matched return `Arc::new(UnavailableSecretStore)`, else return `Arc::new(OsKeyringStore)`.
   - Add unit tests covering `UnavailableSecretStore` + `ProviderSecretVault` round-tripping (`save_json_secret` -> `<secrets_dir>/<provider>/<key>.json` `0o600`, `load_json_secret`, `clear_secret` succeeding via `kr_err.unavailable && read_err.unavailable`).
2. In `crates/nexa-app/src/runtime.rs`:
   - Add `pub fn open_with_secrets(settings: impl Borrow<AppSettings>, secrets: Arc<dyn SecretStore>) -> Result<Self, NexaError>` that opens `SqliteStore::open(&db_path)?` and delegates to `Self::with_backends(settings, store, secrets, hssk_config)`.
   - Change `AppRuntime::open(settings)` to call `Self::open_with_secrets(settings, nexa_platform::secrets::default_secret_store())`.
3. In `crates/nexa-cli/src/`:
   - `tools/manager.rs`: split `dispatch` into `dispatch` (calls `AppRuntime::open(settings)?` -> `dispatch_with_runtime(&runtime, action)`) and `pub(crate) fn dispatch_with_runtime(runtime: &AppRuntime, action: Option<ToolsAction>) -> Result<ExitCode>`. Update `enable_disable_pin_and_ensure_enabled_roundtrip` to use `AppRuntime::open_with_secrets(&settings, Arc::new(InMemorySecretStore::new())).unwrap()`.
   - `main.rs`: extract `fn cmd_history_with_runtime(runtime: &AppRuntime, tool: Option<String>, workflow: Option<String>, limit: Option<usize>) -> Result<ExitCode>`. Update `tools_dispatch_and_ensure_enabled_guard_roundtrip` and `format_history_table_handles_empty_and_populated_runs` to construct `AppRuntime::open_with_secrets(&settings, Arc::new(InMemorySecretStore::new())).unwrap()` and call `tools::manager::dispatch_with_runtime` / `cmd_history_with_runtime`.
   - `tools/hssk.rs`: extract `fn cmd_pending_resolve_with_runtime(runtime: &AppRuntime, args: PendingResolveArgs, is_tty: bool, reader: &mut dyn BufRead) -> Result<ExitCode>` and update `pending_resolution_checks_interactive_confirmation_and_fails_on_non_pending_key` to use `AppRuntime::open_with_secrets` + `InMemorySecretStore`.
4. In `crates/nexa-cli/tests/cli_e2e_tests.rs:50-61`:
   - Add `.env("NEXA_DISABLE_OS_KEYRING", "1")` in `CliTestEnv::run`.
5. In `.env.example`: document `# NEXA_DISABLE_OS_KEYRING=0` under section 1 with a short security/test comment.

**Verify**: `cargo test -p nexa-platform -p nexa-app -p nexa-cli --locked` → all unit + E2E tests pass with zero Keychain prompts.

### Step 2: Preserve custom `mapping.sheet` and `mapping.header_row` in `failed_rows.xlsx`

1. In `crates/nexa-tabular/src/excel/failed_rows.rs`:
   - Define:
     ```rust
     #[derive(Debug, Clone, Copy, Default)]
     pub struct FailedRowsOptions<'a> {
         pub data_sheet_name: Option<&'a str>,
         pub header_row: usize,
     }
     ```
   - Add `pub fn write_failed_rows_with_options(out_path: &Path, failed_rows: &[FailedRowEntry<'_>], options: FailedRowsOptions<'_>) -> Result<Option<PathBuf>, NexaError>` and `pub fn write_failed_rows_in_dir_with_options(run_dir: &Path, failed_rows: &[FailedRowEntry<'_>], options: FailedRowsOptions<'_>) -> Result<Option<PathBuf>, NexaError>`.
   - Make `write_failed_rows` and `write_failed_rows_in_dir` delegate with `FailedRowsOptions::default()`.
   - Resolve `data_sheet_name`: `options.data_sheet_name.map(str::trim).filter(|s| !s.is_empty())`; attempt `ws.set_name(name)` and fall back to `"Dữ liệu"` if Excel rejects `name` (too long or forbidden chars `[]:*?/\`). Store the actual accepted sheet name in `actual_data_sheet`.
   - Resolve `summary_sheet_name`: if `actual_data_sheet.eq_ignore_ascii_case("Tóm tắt lỗi")` use `"Tóm tắt lỗi (2)"`, else `"Tóm tắt lỗi"`.
   - Resolve `header_row_1based = options.header_row.max(1)` (clamp upper bound safely, e.g. `.min(64)`, to prevent accidental huge padding), and `hdr_row = (header_row_1based - 1) as u32`.
   - When `hdr_row > 0`, for each `r in 0..hdr_row`, write `ws.write_blank(r, 0, &cell_fmts.base)` so `calamine` starts the worksheet range at row 0 (otherwise leading blank rows without cell records shift `range.start()` and break `row_at_1based` in `reader.rs:713-720`!).
   - Write headers at `hdr_row`, failed data rows at `hdr_row + 1 + row_offset as u32` (1-based `excel_row = header_row_1based + 1 + idx`), freeze panes at `(hdr_row + 1, freeze_col)`, and autofilter at `(hdr_row, 0, hdr_row, err_col)`.
   - Update `build_error_summary_sheet` signature to take `data_sheet_name: &str`, `summary_sheet_name: &str`, and `first_data_excel_row: usize` (`header_row_1based + 1`), updating `internal_sheet_url(data_sheet_name, &format!("A{excel_row}"), ...)` and the `> MAX_SUMMARY_DETAIL_ROWS` note to display `data_sheet_name`.
2. In `crates/nexa-batch/src/report.rs:692`:
   - Import `FailedRowsOptions` and `write_failed_rows_in_dir_with_options`.
   - Pass `FailedRowsOptions { data_sheet_name: ctx.mapping.sheet.as_deref(), header_row: ctx.mapping.header_row }` in `FailedRowsSink::write`.

**Verify**: `cargo test -p nexa-tabular -p nexa-batch --locked` → all tests pass, including new round-trip reload tests with `reader::read_rows` for custom sheet + custom `header_row = 3`.

### Step 3: Harden `deny.toml` and case-insensitive CI shell isolation

1. In `deny.toml`:
   - Under `[advisories]`, add `unmaintained = "workspace"` so transitive unmaintained dependencies pulled by `gpui-kit 0.11.0` (`paste`, `instant`, `rustls-pemfile`) do not fail CI while direct workspace dependencies stay audited.
   - Remove unused `"Unicode-DFS-2016"` (line 19) and `"OpenSSL"` (line 27) from `[licenses].allow`.
2. In `.github/workflows/build.yml:44`:
   - Change `run: "! grep -rnE \"nexa_tool_hssk|hososuckhoe\" crates/nexa-gui/src/shell/"` to `run: "! grep -rniE \"nexa_tool_hssk|hososuckhoe\" crates/nexa-gui/src/shell/"`.
   - Leave line 58 (`EmbarkStudios/cargo-deny-action@bb119f768ea239e765aeaef5769558d4f21213aa`) untouched.

**Verify**: `! grep -rniE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0; if `cargo deny` is installed locally, `cargo deny check` passes cleanly.

### Step 4: Polish sidebar update card overflow/badge semantics & `PENDING_VERIFY` GUI edges

1. In `crates/nexa-gui/src/shell/update_widget.rs`:
   - Add `.overflow_hidden()` to the five `div().flex_1().min_w_0()` containers wrapping the sidebar card title buttons (`lines 226, 305, 370, 444, 538`).
   - In `open_update_details_dialog` (`lines 648-690`), set `verified_badge` to `false` in `UpdateState::AvailableDownload` (`line 660`) and `UpdateState::Downloading` (`line 685`), preserving `true` strictly in `UpdateState::ReadyToInstall` (`line 709`) once SHA-256 verification has succeeded.
2. In `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:2539-2592`:
   - Keep `wrap_banner` as a pure layout wrapper (no automatic `with_review_action`).
   - Call `with_review_action(...)` only on `pending_banner` (line 2551) and the post-run summary banner branch (`5)`), never on transient notices (`1)`), offline sign-in blocker (`2)`), or missing-facility blocker (`3)`).
3. In `crates/nexa-gui/src/tools/hssk/pending_review_dialog.rs:413-425`:
   - Inspect `let value = record_id.read(cx).value(); let record_id = value.trim();`.
   - If `record_id.chars().any(char::is_control)`, restore the confirmation dialog state (or close confirmation and set `self.notice` with a localized error tone) and `return;` without mutating SQLite — matching `non_blank_portal_id` in `crates/nexa-cli/src/tools/hssk.rs:241-248`. Add `PendingInvalidRecordId` to `crates/nexa-gui/src/i18n/{keys.rs, vi.rs, en.rs}` if needed so both VI and EN display a clear inline error.

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test -p nexa-gui --locked` → pass cleanly.

## Test plan

- `crates/nexa-platform/src/secrets.rs`: add unit test exercising `UnavailableSecretStore` + `ProviderSecretVault` fallback write/read/clear without touching `OsKeyringStore`.
- `crates/nexa-tabular/src/excel/failed_rows.rs`: add test writing failed rows with `FailedRowsOptions { data_sheet_name: Some("Danh sách KSK"), header_row: 3 }` and reloading with `reader::read_rows` under the same `MappingConfig`, plus collision test when `data_sheet_name == Some("Tóm tắt lỗi")`.
- `crates/nexa-gui/src/tools/hssk/pending_review_dialog.rs`: add unit test for control-character validation helper rejecting `"\n"` / `"\x1b"`.
- Full check: `cargo test --workspace --locked` passes with zero Keychain dialogs.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` passes cleanly without Keychain prompts
- [ ] `failed_rows.xlsx` round-trips through `reader::read_rows` with custom `sheet` and `header_row = 3`
- [ ] Only files in Scope are modified (`git status`)
- [ ] `plans/README.md` status row for `036` updated to `DONE`

## STOP conditions

Stop and report back if:
- Any `Current state` excerpt fails to match live code at the cited lines.
- `calamine` shifts `range.start()` when leading blank rows are written with `write_blank` (test fails in Step 2) and requires an alternate blank marker.
- Changes require editing files outside Scope (such as `health_checkup/schema.rs`).

## Maintenance notes

- Keeping `write_failed_rows` and `write_failed_rows_in_dir` delegating to `*_with_options(FailedRowsOptions::default())` preserves binary/source compatibility for Plan `038` (`brand_label` addition later fits onto `FailedRowsOptions`).
- If `NEXA_DISABLE_OS_KEYRING=1` is ever set by a user on a multi-user machine, secrets fall back to `0o600` files in `NEXA_SECRETS_DIR`; keep it commented/off (`# NEXA_DISABLE_OS_KEYRING=0`) in `.env.example`.
