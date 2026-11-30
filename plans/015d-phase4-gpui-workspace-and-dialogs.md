# Plan 015d: Build Full Native GPUI Workspace, Virtualized Results Panel, Dialogs & Desktop Polish

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git status -sb && cargo test --workspace`
> Confirm Plan `015c` is complete (sequential `ApiClient`, `runner::{run,run_update,run_delete}`, `report`, `maintenance`, `support_bundle`, `updater` all live in `hssk-core`).
>
> **Master architecture**: see [015-native-gpui-and-login.md](015-native-gpui-and-login.md).

## Status

- **Priority**: P1
- **Effort**: XL
- **Risk**: HIGH (GPUI custom-widget layout, async Tokio channel bridging, virtualized table batching, native dialogs/drag-drop, and close safety)
- **Depends on**: [015c](015c-phase3-network-pipeline-reports-ops.md)
- **Category**: architecture / GPUI desktop UI
- **Planned at**: commit `36f9b00` (v1.18.0), 2026-11-25

## Why this matters

Phase 4 replaces the temporary Phase 1 `WorkspaceShellView` cards with the complete clinical GPUI desktop workspace: drag-and-drop Excel loading, native file pickers, full `SafetyStepper`, `Create`/`Update`/`Delete` mode + `--retry-pending`, red `PRODUCTION` warning banner & button, virtualized 6-column `ResultsPanel` with `120ms` batch inserts, `200ms` debounced filtering, `PENDING_VERIFY` status pills, all 7 supporting dialogs (`ConfirmProduction`, `Preferences`, `Guide`, `Legal`, `Sponsor`, `Support`, `About`), assisted auto-update banner + download handoff, native OS menus, Windows no-console subsystem + GUI single-instance notice, and safe close handling.

## Decisions already made (maintainer-approved — do not relitigate)

1. **Direct Tokio task + async channel bridge**: Never call `tokio_rt.block_on(...)` inside `cx.background_executor().spawn(...)` for long-running jobs. Spawn `hssk-core` futures directly onto `tokio_rt.spawn(...)` and forward typed progress/row/log events over an async channel (`tokio::sync::mpsc`) drained by GPUI's foreground `cx.spawn` task, controlled by `tokio_util::sync::CancellationToken`.
2. **Facility-ID preflight & UI clarity**: Offline mode permits `Template` and `Validate` freely. Starting a batch requires a valid non-expired token; in `Create` mode, if neither `profile.healthfacilities_id` nor `mapping.defaults.medicalRecordInfo.healthfacilitiesId` is populated, keep Start disabled with an inline prompt to retry profile loading or set facility defaults.
3. **`PENDING_VERIFY` parity (Plan 011)**: Include the `--retry-pending` checkbox (visible in `Create` mode, with clear warning tooltip requiring website verification first) and give `Status::PendingVerify` a distinct warning/amber pill color (never muted grey).
4. **Sponsor QR (`momo.png`)**: Embed `assets/sponsor/momo.png` via custom GPUI `AssetSource` (matching `src/hssk_gui/sponsor_dialog.py:84-86`, where `vietqr.png` is disabled).
5. **Confirm Production safety**: `ConfirmProductionDialog` sets initial focus on **Cancel** so a stray `Enter` or `Esc` never fires a live push.

## Current state

Python reference GUI & existing Rust GPUI scaffold:
- `crates/hssk-gui/src/main.rs` (lines 382–480): currently misses `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`, prints `eprintln!` when single-instance lock fails, uses `gpui_kit::assets::Assets` alone, and lacks close-time active-run guard.
- `crates/hssk-gui/src/theme.rs` (147 lines): clinical teal palette + Light/Dark OS sync (`Theme::sync_system_appearance`), needs explicit status-pill tokens (`CREATED`/`UPDATED`/`DELETED` → `success`, `DRY_RUN_OK` → `info`, `SKIPPED_ALREADY` → `muted`, `INVALID`/`NO_PATIENT`/`MULTI_MATCH`/`PENDING_VERIFY` → `warning`, `FAILED`/`AUTH_EXPIRED`/`RATE_LIMITED` → `danger`) + red `PRODUCTION` danger button/banner helpers.
- `crates/hssk-gui/src/views/workspace_shell.rs` (508 lines): currently renders only the header strip + Phase 1 placeholder cards.
- `src/hssk_gui/main_window.py` (1230 lines), `components/stepper.py` (77 lines), `results_panel.py` (744 lines), `confirm_dialog.py` (53 lines), `preferences_dialog.py` (557 lines), `guide_dialog.py` (367 lines), `legal_dialog.py` (291 lines), `sponsor_dialog.py` (96 lines).

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format & lint | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| Workspace tests | `cargo test --workspace` | exit 0 (including GPUI state/i18n/render-logic unit tests) |
| Manual GUI run | `cargo run -p hssk-gui` | window opens, interactive workflows & Light/Dark switch cleanly |

## Scope

**In scope**:
- `Cargo.toml`, `crates/hssk-gui/Cargo.toml`
- `crates/hssk-gui/src/main.rs`, `src/theme.rs`, `src/i18n.rs`, `src/assets.rs`
- `crates/hssk-gui/src/views/{mod.rs, workspace_shell.rs, results_panel.rs}`
- `crates/hssk-gui/src/dialogs/{mod.rs, confirm_production.rs, preferences.rs, guide.rs, legal.rs, sponsor.rs, support.rs, about.rs}`

**Out of scope**:
- New engine logic in `crates/hssk-core/` (if a missing small accessor is strictly required, keep it minimal and tested)
- Installers, `.app` bundle script, and CI workflows (`015e`)
- Edits to `src/hssk_gui/` or `packaging/`

## Git workflow

- Commit style: `feat(gui): implement full GPUI workspace, results table, dialogs, and updater UX`
- Do **not** push unless instructed.

## Steps

### Step 1: Dependencies, Embedded Assets, Windows Polish & Async Bridge (`main.rs`, `assets.rs`)

1. Add workspace deps to `Cargo.toml` & `crates/hssk-gui/Cargo.toml`: `rfd`, `csv`, `serde_json`, `tokio-util`. (Use GPUI's built-in `cx.write_to_clipboard(ClipboardItem::new_string(...))` for copy actions; verify `rfd` async dialogs run smoothly alongside GPUI).
2. Add `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` at line 1 of `crates/hssk-gui/src/main.rs`.
3. In `main()`, when `SingleInstanceLock::try_acquire` returns `Ok(None)`: show a localized modal warning via `rfd::MessageDialog::new().set_level(rfd::MessageLevel::Warning).set_title("HSSK Tools").set_description(...)` (using `UiSettings`'s language) before returning.
4. Create `crates/hssk-gui/src/assets.rs` implementing `gpui::AssetSource`:
   - Delegate icon/component lookups to `gpui_kit::assets::Assets`.
   - Embed `assets/sponsor/momo.png` (`"hssk/sponsor/momo.png"`) and `packaging/assets/icon.png` (`"hssk/icon.png"`) via `include_bytes!` so `gpui::img("hssk/sponsor/momo.png")` works from any working directory or packaged `.app`/`.exe`.
5. Register OS application menus (`cx.set_menus(...)`) and GPUI keyboard actions (`⌘O`/`Ctrl+O` choose Excel, `⌘,`/`Ctrl+,` Preferences, `⌘L`/`Ctrl+L` Validate, `⌘R`/`Ctrl+R` Start, `⌘.`/`Ctrl+.` Stop, `⌘C`/`Ctrl+C` Copy table selection) plus compact in-window menu/toolbar triggers (ensuring Windows users have immediate visual discovery alongside native menus).
6. Use `tokio_rt.spawn(...)` + `tokio::sync::mpsc::unbounded_channel()` + `cx.spawn(...)` receiver loops for all async GUI tasks (`Validate`, `Run`, `UpdateCheck`, `UpdateDownload`, `ProfileRefresh`), storing per-job `CancellationToken` handles on `WorkspaceShellView`.
7. Implement close guard in `window.on_window_should_close`:
   - If any batch/validation/download job is active: cancel via `CancellationToken`, warn the user (`"Thao tác đang dừng — vui lòng chờ một lát."` / `"An operation is still stopping — please wait a moment."`) via an in-window modal or native dialog, and return `false` until the worker channel reports completion (`is_busy() == false`), preventing `Ledger` write-ahead state from tearing down mid-send!
   - Persist `WindowGeometry` only when `WindowBounds::Windowed(b)`.

### Step 2: Workspace Shell, Safety Stepper, Drag-and-Drop & Update Banner (`workspace_shell.rs`, `theme.rs`)

1. **Header & Session Pill**:
   - Keep left clinical brand + dry-run safety badge, center 4-step `SafetyStepper` (`Đăng nhập` → `File` → `Đã kiểm tra` → `Chạy thử / Gửi thật`, read-only reflecting actual readiness per `src/hssk_gui/components/stepper.py`), and right session pill (1s TTL ticker, warning tone under 5 min, expired transition updating Start state & logging `log_token_expired`, `Thử tải hồ sơ`, `Đổi tài khoản`, `Đăng xuất` / `Đăng nhập`).
2. **Inline Banners**:
   - Dismissible `error_banner` (surface `LOG_TOKEN_SHORT` and `LOG_DRIFT` as warning severity, validation/run errors as error severity).
   - `update_banner`: on startup (when `ui_settings.check_updates == true`), check `updater::fetch_release_info` silently; if `is_newer` and matching OS/arch `Asset` has `sha256`, offer **"Tải về & Cài đặt"** with live percentage progress bar and Cancel button (else browser download link). On verified download:
     - `#[cfg(target_os = "windows")]`: confirmation prompt defaulting to **No** → `open::that(&path)` → request app exit.
     - `#[cfg(target_os = "macos")]`: `open::that(&path)` → show success banner (`"Kéo HSSK Tools vào thư mục Applications để thay bản cũ, rồi mở lại ứng dụng."`).
3. **Opt-in Launch-time Purge**:
   - When `ui_settings.auto_purge == true`, run `maintenance::find_old_runs` + `purge_runs` on startup inside `WorkspaceShellView::new` and surface info banner when `removed > 0` (`"Đã xoá {n} thư mục báo cáo cũ khi khởi động."`).
4. **Data & Run Control Cards**:
   - File picker (`rfd::AsyncFileDialog`, `.xlsx`/`.xlsm`), recent files menu/dropdown (max 5, pruning missing files with warning banner), middle-elided path label with full-path tooltip, drag-and-drop overlay anywhere on workspace (`on_drop` for `ExternalPaths`, highlighting dashed `theme.info` border on drag-over, rejecting non-`.xlsx`/`.xlsm`).
   - Buttons: **Mẫu Excel…** (saves via `rfd` for active mode `create` | `update` | `delete`, then opens with `open::that`), **Mở file mapping** (calls `settings.ensure_mapping_file()` and opens via `open::that`), **Kiểm tra** (runs offline `Validate` pass into `ResultsPanel`).
   - Run controls: Mode selector (`Tạo mới` / `Cập nhật` / `Xoá`), Delay (`0.2..=10.0s`), Limit (`0 = all`), Dry-run checkbox (default checked), conditional **Gửi lại hàng chờ xác minh (`--retry-pending`)** checkbox visible only in `Create` mode (with tooltip warning to verify on website first), and Start / Stop buttons.
   - **Red `PRODUCTION` Guard**: When Dry-run is unticked, display high-contrast red `PRODUCTION` warning banner (`mode`-specific copy) and switch Start button to red danger styling (`⚠ ĐẨY DỮ LIỆU THẬT` / `⚠ CẬP NHẬT DỮ LIỆU THẬT` / `⚠ XOÁ HỒ SƠ THẬT`).
   - **Pre-run checks**: Disable Start (with explicit tooltip) when busy, no file, expired/missing token, or (`Create` mode with missing facility ID in both profile & mapping). When Dry-run is OFF, prepend unvalidated / validation-errors nudge and gate on `ConfirmProductionDialog`.

### Step 3: Virtualized `ResultsPanel` (`results_panel.rs`)

1. Build `ResultsPanel` matching `src/hssk_gui/results_panel.py` behavior using `gpui_kit::component::table::Table` + `resizable` splitter:
   - Top progress bar (percentage hidden until first run/validate progress tick; live ETA `"Hàng {done}/{total}  còn ~{m}m {s}s"`) + colored summary counters (`thành công` / `bỏ qua` / `lỗi` / `dừng` or `hợp lệ` / `cảnh báo` / `không hợp lệ`).
   - Filter bar: `Input` with `200ms` debounce, status filter `Select`/dropdown (populated with validation kinds during validation or all 12 `Status` entries during runs), `Chỉ dòng có vấn đề` checkbox (`INVALID`, `NO_PATIENT`, `MULTI_MATCH`, `FAILED`, `AUTH_EXPIRED`, `RATE_LIMITED`, `PENDING_VERIFY`), and `Xoá nhật ký` button.
   - Resizable vertical split pane (`splitter_ratio` saved to `UiSettings`):
     - Top pane: scrollable monospaced log area capped at `5000` lines (`VecDeque<String>`).
     - Bottom pane: virtualized 6-column table (`Hàng`, `Mã định danh`, `Trạng thái`, `Mã BN`, `Mã hồ sơ`, `Ghi chú`; hide `Mã BN` & `Mã hồ sơ` columns during validation), sortable by column (numeric sort on `Hàng`!).
   - **`120ms` batch flush**: buffer incoming `RowOutcome`/`ValidationProblem` events and flush into the table delegate at most every `120ms` (plus immediate `flush_now()` on completion/cancel/export/copy).
   - **Semantic Status Pills**: render `Trạng thái` column as rounded pill badges with Light/Dark contrast tokens (`Created/Updated/Deleted` green, `DryRunOk` blue, `SkippedAlready` muted, `Invalid/NoPatient/MultiMatch/PendingVerify` amber/warning, `Failed/AuthExpired/RateLimited` danger red).
   - **Copy & Export**: `⌘C`/`Ctrl+C` + right-click row context menu (`Sao chép ô`, `Sao chép dòng`, `Sao chép tất cả đang hiện` as TSV via `cx.write_to_clipboard`), bottom bar **Xuất CSV…** (UTF-8 BOM via `rfd` save dialog), **Mở bảng kết quả** (`results.xlsx`), and **Mở thư mục báo cáo** (`run_dir`).

### Step 4: Redesign & Implement All 7 Dialogs (`crates/hssk-gui/src/dialogs/`)

Implement GPUI modal/sheet dialogs with clean Light/Dark clinical styling, keyboard Esc handling, and live `Language` synchronization:
1. `confirm_production.rs`: modal warning dialog showing mode-specific confirmation + unvalidated/error warnings; **Cancel** button receives initial focus (`FocusHandle`) and responds to `Enter`/`Esc` safely; **Xác nhận** requires explicit click (or explicit Tab + Enter).
2. `preferences.rs`: 2-tab dialog (`Chung` / `Cài đặt hồ sơ`):
   - `Chung`: `delay`, `limit`, `dry_run`, `check_updates`, `auto_purge` (toggling ON shows one-time confirmation dialog defaulting to **No**), `language` (`Tiếng Việt` / `English`, applies live across `WorkspaceShellView` and open panels on Apply/OK!), `Khôi phục cài đặt chạy`.
   - `Cài đặt hồ sơ`: read-only locked `Mã cơ sở y tế` (`profile.identity_label()` or `chưa đăng nhập`), editable `normal_desc_value` + all `defaults.medicalRecordInfo` keys from `mapping.yaml` (comma-joined list editing for `diagnosesDischargeList`, numeric inputs for codes), `Khôi phục cài đặt hồ sơ` from `EXAMPLE_MAPPING_YAML`, saving via lossless `mapping::save_record_defaults`.
   - Dirty tracking: `Áp dụng` disabled when clean; closing/cancelling when dirty confirms `"Bỏ thay đổi"` vs `"Tiếp tục chỉnh sửa"`.
3. `guide.rs`: scrollable bilingual User Guide covering 2-step Sign-in, Offline mode, Template, Validation, Dry-run, Live Push, `PENDING_VERIFY` recovery, Modes (`Create`/`Update`/`Delete`), Preferences, Mapping, Troubleshooting, and Privacy (without obsolete Playwright browser instructions!).
4. `legal.rs`: 3-tab read-only modal (`Điều khoản sử dụng`, `Chính sách bảo mật`, `Bảo mật`) reflecting direct 2-step API auth & OS keyring storage (Polar purchase/refund sections completely absent!).
5. `sponsor.rs`: renders embedded `hssk/sponsor/momo.png` QR image + selectable MoMo instructions (bilingual, matching `sponsor_dialog.py`).
6. `support.rs`: intro text, opt-in `chk_support_events` checkbox, `rfd` Save Zip picker (`hssk-support-YYYYMMDD-HHMMSS.zip`), writes via `support_bundle::build_support_bundle`.
7. `about.rs`: app version (`hssk_core::crate_version()`), clickable `https://hososuckhoe.com.vn` link (`open::that`), bundle ID `vn.hososuckhoe.hssktools`.

### Step 5: Unit Tests & Visual/Functional Checklist

1. Add Rust unit tests covering `ResultsPanel` filtering (`Problems only`, status dropdown, text search), numeric row sorting, `120ms` batch flush state, `ConfirmProductionDialog` safe default focus state, `PreferencesDialog` dirty tracking + `coerce_record_values` comma-split parity, and complete `TextKey` VI/EN non-empty parity in `crates/hssk-gui/src/i18n.rs`.
2. Perform interactive desktop verification on `cargo run -p hssk-gui`:
   - Terms → 2-step Login → Offline bypass → Template → Validate (with `create_sample.xlsx`) → Sign In → Dry-run → Switch Account → `Preferences` live VI/EN toggle → Light/Dark OS appearance switch → `Sponsor`/`Guide`/`Legal`/`About`/`Support` dialogs.

## Verification

```bash
cargo fmt --all -- --check && \
cargo clippy --workspace --all-targets -- -D warnings && \
cargo test --workspace && \
cargo build -p hssk-gui
```
Expected:
- Zero warnings/errors, all workspace tests pass, `hssk-gui` builds cleanly and passes manual interactive smoke checks.

## STOP conditions

- A required `gpui-kit` `0.11` API (e.g. `Table` dynamic column hiding, `InputState` programmatic numeric spin behavior, or `ExternalPaths` drop handling) behaves unexpectedly or panics under OS Dark/Light switching — stop and document the exact `gpui-kit` constraint before working around it.
- Closing `WorkspaceShellView` mid-run races `RunLock` or fails to drain the active Tokio worker — stop and fix close synchronization before moving to `015e`.
