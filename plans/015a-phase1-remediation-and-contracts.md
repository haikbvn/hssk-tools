# Plan 015a: Remediate Phase 1 Cross-Language Contracts, QSettings Migration, Auth Fixes & Config Seeders

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git status -sb && cargo test --workspace`
> Confirm the baseline Phase 0/1 working tree compiles and passes its existing 18 tests before applying these contract fixes. Review every excerpt under **Current state** against disk; on an unexpected structural mismatch, treat it as a STOP condition.
>
> **Master architecture**: see [015-native-gpui-and-login.md](015-native-gpui-and-login.md).

## Status

- **Priority**: P1 (blocks Phases 2–5 parity and upgrade safety)
- **Effort**: M
- **Risk**: MED (modifies wire/disk serialization contracts across Rust and transitional Python)
- **Depends on**: none (remediates the Phase 0/1 scaffold committed at `4fc0508`)
- **Category**: architecture / parity remediation
- **Planned at**: commit `4fc0508` (Phase 0/1 scaffold on `36f9b00`), 2026-11-25

## Why this matters

An audit of the Phase 0/1 Rust scaffold found several silent cross-language contract breaks that would block Phases 2–5 and corrupt user upgrades:
1. `crates/hssk-core/src/events.rs` invented brand-new `snake_case` `MessageCode` names instead of Python's 32 `SCREAMING_SNAKE_CASE` codes, dropped `Msg.detail`, changed `LogEvent` shape, omitted `PENDING_VERIFY` from `RowStatus`, and forced `crates/hssk-gui/src/i18n.rs` to resurrect 13 fragile English-parsing regexes.
2. `crates/hssk-core/src/ui_settings.rs` reads the wrong legacy `QSettings` plist/registry paths (`HSSK Tools` instead of `hssk-gui`), wrong consent key (`legal.accepted` instead of `terms_accepted`), misses `mode`/`last_file`/JSON-string `recent_files`, and `crates/hssk-gui/src/main.rs` unconditionally calls `save()` at startup (which would overwrite a temporarily unreadable `ui-settings.json` or save a settings file even when Terms are declined).
3. `crates/hssk-core/src/auth/profile.rs` serializes `display_name: Option<String>` as JSON `null`, breaking transitional Python `profile.py` (`raw["display_name"]`).
4. `crates/hssk-core/src/auth/login.rs` uses `.to_ascii_lowercase()` (failing on uppercase Vietnamese diacritics), omits defensive masking of unmasked `signin_v2` phone strings, hardcodes macOS UA on Windows WAF fallback, and `login_view.rs` misses Step 1 invalid-credentials password focus, Step 2 password buffer clearing, and Step 2 `OtpExpired` cooldown reset; CLI `hssk login` also fails on a single OTP typo instead of allowing bounded retry.
5. `crates/hssk-core/src/config.rs` lacks the embedded `mapping*.example.yaml` seeders specified in Plan 015, and `rust-toolchain.toml` pins macOS target triples globally (forcing Windows CI to fetch Apple stdlibs).

## Decisions already made (maintainer-approved — do not relitigate)

1. **Typed events without regex parsing**: Rust `hssk-core` emits the exact 32 `SCREAMING_SNAKE_CASE` `MessageCode` variants + `Msg { code, params, detail }` + `LogEvent` and 12-variant `Status` (including `PENDING_VERIFY`) matching `src/hssk/events.py` and `src/hssk/pipeline/results.py`; `hssk-gui` renders directly from `Msg`/`LogEvent`/`Status` codes with zero regex string parsing.
2. **Expired OTP (`OtpExpired`) UX**: On `AuthError::OtpExpired` in GPUI `LoginView`, **stay on Step 2 (`LoginStep::Otp`)** and reset `resend_cooldown = 0` so **"Gửi lại OTP"** is clickable in one click.
3. **Transitional `profile.json` parity**: `ProfileData` serializes `display_name` and `username` as non-null JSON strings (`""` default). `ProfileData::identity_label` keeps the redesigned Rust display (`"{name} (CSYT {fid})"`).

## Current state

- `crates/hssk-core/src/events.rs` (lines 8–296): defines 40 `snake_case` `MessageCode` variants (`ReadingFile`, `RowWillSend`, …), `Msg { code, params }` (no `detail`), `LogEvent { action, row, sheet, status, code, detail, elapsed_ms }`, and 11-variant `RowStatus` (missing `PendingVerify`).
- `src/hssk/events.py` (lines 21–188): canonical 32 `SCREAMING_SNAKE_CASE` `MessageCode`s, `Msg { code, params, detail }`, `LogEvent { code, params, detail, level }`, and byte-stable `render_en`.
- `src/hssk/pipeline/results.py` (lines 17–30): 12 `Status` variants (`CREATED`, `UPDATED`, `DELETED`, `DRY_RUN_OK`, `SKIPPED_ALREADY`, `PENDING_VERIFY`, `INVALID`, `NO_PATIENT`, `MULTI_MATCH`, `FAILED`, `AUTH_EXPIRED`, `RATE_LIMITED`).
- `crates/hssk-gui/src/i18n.rs` (lines 439–984): holds `RE_MULTI_MATCH`..`RE_TOKEN_SHORT` and `translate_raw_message`, `render_msg`, `render_log`, `translate_status`.
- `src/hssk_gui/i18n.py` (lines 24–130, 350–362): holds exact `msg_<CODE>` and `status_<STATUS>` VI/EN strings (including `msg_ROW_PENDING_VERIFY`, `msg_ROW_PAYLOAD_INVALID`, `msg_LOG_DRIFT`, `status_PENDING_VERIFY`).
- `src/hssk_gui/settings.py` (lines 9–148): `QSettings("hssk-tools", "hssk-gui")`, keys `"terms_accepted"`, `"language"`, `"delay"`, `"limit"`, `"dry_run"`, `"check_updates"`, `"auto_purge"`, `"mode"` (fallback `"update_mode"`), `"last_file"`, and JSON-string `"recent_files"`.
- `crates/hssk-core/src/ui_settings.rs` (lines 59–262): reads `"com.hssk-tools.HSSK Tools.plist"` / `"Software\\hssk-tools\\HSSK Tools"` and `"legal.accepted"`, misses `mode` and `last_file`.
- `crates/hssk-gui/src/main.rs` (lines 404–469): calls `let _ = ui_settings_initial.save(&settings);` unconditionally at startup and saves inside `on_window_should_close` for Maximized/Fullscreen bounds too without checking `terms_accepted`.
- `crates/hssk-core/src/auth/profile.rs` (lines 19–86): `display_name: Option<String>`, `username: Option<String>`, only checks `payload.get("data")?.as_object()?`.
- `crates/hssk-core/src/auth/login.rs` (lines 183–205, 286–295, 558–580): `AuthHeaderProfile::Browser` hardcodes `Macintosh`/`"macOS"`, `initiate_signin` passes `env.data` without defensive masking, `looks_like_bad_credentials`/`classify_otp_failure` use `.to_ascii_lowercase()`.
- `crates/hssk-gui/src/views/login_view.rs` (lines 165–188, 254–276, 316–358, 729–749): `start_signin_challenge` does not clear `password_input` on Step 2 or focus `password_input` on `InvalidCredentials`; `submit_otp` does not pass `win_handle` and does not reset `resend_cooldown = 0` on `OtpExpired`.
- `crates/hssk-cli/src/main.rs` (lines 103–120): single `verify_otp` call aborts on `OtpRejected`.
- `crates/hssk-core/src/config.rs`: lacks `mapping_file`, `update_overlay_file`, `ensure_mapping_file`, `ensure_update_overlay_file`.
- `rust-toolchain.toml` (line 3): `targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"]`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Rust format | `cargo fmt --all -- --check` | exit 0 |
| Rust lint | `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| Rust tests | `cargo test --workspace` | exit 0, all contract + golden + parity tests pass |
| Python regression | `.venv/bin/pytest -q && .venv/bin/ruff check .` | exit 0 (521+ passed) |

## Scope

**In scope** (only modify these files):
- `rust-toolchain.toml`
- `crates/hssk-core/src/config.rs`
- `crates/hssk-core/src/logging.rs`
- `crates/hssk-core/src/events.rs`
- `crates/hssk-core/src/ui_settings.rs`
- `crates/hssk-core/src/auth/profile.rs`
- `crates/hssk-core/src/auth/login.rs`
- `crates/hssk-core/tests/auth_contract_tests.rs`
- `crates/hssk-core/tests/core_contracts_tests.rs`
- `crates/hssk-cli/src/main.rs`
- `crates/hssk-gui/Cargo.toml`
- `crates/hssk-gui/src/i18n.rs`
- `crates/hssk-gui/src/main.rs`
- `crates/hssk-gui/src/views/login_view.rs`
- `Cargo.lock`

**Out of scope** (do NOT implement here — owned by `015b`–`015e`):
- `mapping.rs`, `excel/*`, `payload/*` (`015b`), `api/*`, `pipeline/*`, `report.rs`, `updater.rs` (`015c`), full workspace/results/dialogs (`015d`), installers/CI (`015e`).
- Any edits inside `src/hssk/`, `src/hssk_gui/`, `tests/golden/`, or `tests/fixtures/`.

## Git workflow

- Commit style: `fix(core,gui,cli): align Phase 1 events, QSettings migration, profile schema, and auth UX`
- Do **not** push or open a PR unless explicitly instructed.

## Steps

### Step 1: Align `crates/hssk-core/src/events.rs` & typed `crates/hssk-gui/src/i18n.rs`

1. In `crates/hssk-core/src/events.rs`:
   - Replace `MessageCode` with the exact 32 `#[serde(rename_all = "SCREAMING_SNAKE_CASE")]` variants from `src/hssk/events.py:21-60`:
     `RowCreated`, `RowUpdated`, `RowDeleted`, `RowDryRun`, `RowAlreadyProcessed`, `RowPendingVerify`, `RowIdBlank`, `RowRecordIdBlank`, `RowCoerceError`, `RowFetchDetailFailed`, `RowSearchFailed`, `RowNoPatient`, `RowMultiMatch`, `RowMatchNoPatientId`, `RowPayloadInvalid`, `CoerceCannotParse`, `CoerceMissingRequired`, `CoerceRange`, `CoerceDateBefore`, `FileMissingColumns`, `FileDuplicateColumns`, `LogUnmappedColumns`, `LogFirstSearchSaved`, `LogRetry`, `LogNoRecordId`, `LogLedgerCorrupt`, `LogSearchSavedRow`, `LogTokenShort`, `LogDrift`, `LoginWaiting`, `LoginTokenCaptured`, `Passthrough`.
   - Keep `Msg` aligned with `src/hssk/events.py:71-78`:
     ```rust
     #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
     pub struct Msg {
         pub code: MessageCode,
         #[serde(default)]
         pub params: BTreeMap<String, Value>,
         #[serde(default)]
         pub detail: Option<String>,
     }
     ```
     Add builder method `pub fn with_detail(mut self, detail: impl Into<String>) -> Self`.
   - Keep `LogEvent` aligned with `src/hssk/events.py:80-88`:
     ```rust
     #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
     #[serde(rename_all = "lowercase")]
     pub enum LogLevel {
         #[default]
         Info,
         Warning,
     }

     #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
     pub struct LogEvent {
         pub code: Option<MessageCode>,
         #[serde(default)]
         pub params: BTreeMap<String, Value>,
         #[serde(default)]
         pub detail: Option<String>,
         #[serde(default)]
         pub level: LogLevel,
     }
     ```
   - Update `RowStatus` (and export `pub type Status = RowStatus;`) to all 12 `SCREAMING_SNAKE_CASE` variants from `src/hssk/pipeline/results.py:17-30`, inserting `PendingVerify` (`"PENDING_VERIFY"`).
   - Implement `render_en_parts(code: Option<MessageCode>, params: &BTreeMap<String, Value>, detail: Option<&str>) -> String` shared by `render_en(&Msg) -> String` and `render_log_en(&LogEvent) -> String`, reproducing **every single string** in `src/hssk/events.py:90-188` byte-for-byte! Pay careful attention to exact formatting:
     - `CoerceRange`: `"{target}={value} outside expected range {lo}–{hi}"` (note en-dash `\u{2013}`, matching `events.py:145` and `events.jsonl`).
     - `FileMissingColumns` / `FileDuplicateColumns`: Python formats lists via `p['missing']`/`p['headers']` (`['A', 'B']`); provide a small helper formatting `Value::Array` of strings as `['A', 'B']` so `render_en` matches Python's output identically.
     - `RowMultiMatch`: append `"; skipping"` iff `params.get("skipping").and_then(Value::as_bool) == Some(true)` (note Python `ROW_MULTI_MATCH` also passes `"count"` and `"query"`).
     - `RowCreated`/`RowUpdated`/`RowDeleted`/`RowDryRun`: append `" — {who}"` if non-empty `"who"`, and `" (no record id returned)"` if `"no_record_id"` is truthy.
   - Update `render_status_en(status)` adding `RowStatus::PendingVerify => "Needs verification"` (`src/hssk_gui/i18n.py:355`).
   - Add `AuthUiNotice` (or auth progress message formatting directly in `crates/hssk-cli` / `crates/hssk-gui` `i18n.rs`) instead of polluting engine `MessageCode` with non-engine UI codes.
2. In `crates/hssk-gui/src/i18n.rs`:
   - **Delete** `translate_raw_message`, `translate_row_message`, `translate_coerce_message`, `translate_log_message`, `translate_login_message`, and all `RE_*` static regexes (lines 593–852). Remove `regex` from `crates/hssk-gui/Cargo.toml` if no longer used in `hssk-gui`!
   - Implement typed `render_msg(&Msg, Language) -> String`, `render_log(&LogEvent, Language) -> String`, `render_all(&[Msg], Language) -> String`, and `render_validation_row(errors: &[Msg], warnings: &[Msg], Language) -> String` mirroring `src/hssk_gui/render.py:18-79` using the exact VI/EN templates from `src/hssk_gui/i18n.py:24-130`:
     - Note `FileMissingColumns` and `FileDuplicateColumns` join `params["missing"]` / `params["dups"]` as `"'X', 'Y'"` (single-quoted, comma-separated, matching `src/hssk_gui/render.py:75-78` and `vi_messages_golden.json:144,150`).
     - Note `RowPendingVerify`: VI `"Lần gửi trước bị gián đoạn — kiểm tra trên website xem hồ sơ đã tồn tại chưa trước khi gửi lại"`, EN `"Interrupted while sending previously — check on the website whether the record exists before re-sending"`.
     - Note `RowPayloadInvalid`: VI `"Dữ liệu gửi không hợp lệ: {detail}"`, EN `"Payload failed validation: {detail}"`.
     - Note `LogDrift`: VI `"⚠ Phản hồi máy chủ từ {endpoint} không nhận dạng được — API của website có thể đã thay đổi. Hãy chạy thử và kiểm tra kết quả trước khi gửi thật."`, EN `"⚠ Server response from {endpoint} was not recognised — the website's API may have changed. Dry-run and check the results before committing."`.
     - Add `RowStatus::PendingVerify` to `translate_status` (VI `"Cần kiểm tra lại"`, EN `"Needs verification"`).
3. Update `crates/hssk-core/tests/core_contracts_tests.rs` and `crates/hssk-gui/src/i18n.rs` tests:
   - Deserialize `tests/fixtures/parity/coerced_create.json` (`errors`/`warnings` as `Vec<Msg>`) and `tests/fixtures/parity/sample_report/events.jsonl` (`status` as `Status` including `PENDING_VERIFY`, `codes` as `Vec<Msg>`) directly into `hssk-core` types.
   - Verify all 12 `Status` variants in both VI and EN against `vi_messages_golden.json` + explicit `PENDING_VERIFY` check.
   - Verify `render_en` and `render_msg` (`Vi`/`En`) against typed `Msg` / `LogEvent` equivalents of `tests/golden/vi_messages_golden.json` (plus `RowPendingVerify`, `RowPayloadInvalid`, `LogDrift`).

### Step 2: Fix `UiSettings` QSettings migration & safe startup persistence (`ui_settings.rs`, `main.rs`)

1. In `crates/hssk-core/src/ui_settings.rs`:
   - Add `RunMode`:
     ```rust
     #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
     #[serde(rename_all = "lowercase")]
     pub enum RunMode {
         #[default]
         Create,
         Update,
         Delete,
     }
     ```
     and add `pub mode: RunMode` and `pub last_file: Option<String>` to `UiSettings`.
   - Extract a pure helper `apply_legacy_kv(&mut UiSettings, key: &str, val: LegacyVal)` so both macOS plist and Windows registry migration (and unit tests!) share one exact mapping for all Python `src/hssk_gui/settings.py` keys:
     - `"language"` → `Language::from_raw`
     - `"terms_accepted"` (plus legacy `"legal.accepted"` fallback) → bool
     - `"delay"` → `f64.clamp(0.2, 10.0)` (or `.max(0.0)` matching `0.2..10.0`? Use `.max(0.2)` / `.clamp(0.0, 60.0)` — preserve `.max(0.0)` and check NaN/Inf!)
     - `"limit"` → `u32`
     - `"dry_run"` → bool
     - `"check_updates"` → bool
     - `"auto_purge"` → bool
     - `"mode"` → `"create" | "update" | "delete"`; fallback `"update_mode"` boolean (`true` → `RunMode::Update`, else `Create`) only if `"mode"` was not explicitly set
     - `"last_file"` → non-empty `Some(String)`
     - `"recent_files"` → parse JSON string (`serde_json::from_str::<Vec<String>>`) first (how Python `QSettings` always writes it!), falling back to native plist array, deduped and truncated to `RECENT_FILES_LIMIT` (5).
   - Update macOS path lookup to check `~/Library/Preferences/com.hssk-tools.hssk-gui.plist` **first** (and `com.hssk-tools.HSSK Tools.plist` as fallback only if the primary doesn't exist).
   - Update Windows registry lookup to open `Software\hssk-tools\hssk-gui` under `HKCU` **first** (fallback `Software\hssk-tools\HSSK Tools`). Read `recent_files` and `last_file` from registry `REG_SZ` values too.
   - Improve `UiSettings::load(settings)`: return an enum/tuple or preserve corrupt file! Specifically, if `ui-settings.json` exists and fails JSON parsing, back it up via `fs::rename(&path, path.with_extension("corrupt.json"))` **or** record `load_failed_existing: bool` without silently overwriting the file on boot! Keeping `UiSettings::load` returning `Result<Self, HsskError>` and backing up malformed `ui-settings.json` to `ui-settings.corrupt.json` (plus NEVER auto-saving in `main()`) ensures corrupt data isn't lost on transient glitches and first-run Terms decline writes nothing.
2. In `crates/hssk-gui/src/main.rs`:
   - Delete line 405 (`let _ = ui_settings_initial.save(&settings);`).
   - In `on_window_should_close` (lines 455–469):
     - Only update `ui.window` width/height/x/y when `matches!(window.window_bounds(), WindowBounds::Windowed(_))` (never overwrite saved windowed coordinates when closed while maximized or fullscreen!).
     - Only call `ui.save(&settings_close)` if `ui.terms_accepted` is `true`.

### Step 3: Align `secrets/profile.json` schema (`crates/hssk-core/src/auth/profile.rs`)

1. Change `ProfileData` fields:
   ```rust
   #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
   pub struct ProfileData {
       #[serde(default, deserialize_with = "deserialize_null_or_string")]
       pub display_name: String,
       #[serde(default, deserialize_with = "deserialize_null_or_string")]
       pub username: String,
       #[serde(default)]
       pub healthfacilities_id: Option<String>,
       pub captured_at: f64,
   }
   ```
   So saving `profile.json` always writes `"display_name": ""` and `"username": ""` (never JSON `null`), while loading tolerates `null` or missing keys written by earlier versions.
2. Update `ProfileData::identity_label(&self)` to match the new empty-string types (`self.display_name.trim()`, `self.healthfacilities_id.as_deref().unwrap_or("").trim()`), returning `"{name} (CSYT {fid})"`, `"{name}"`, `"CSYT {fid}"`, or `self.username.clone()`.
3. Update `parse_profile(payload: &Value)`: unwrap `payload.get("data").and_then(Value::as_object)` or fall back to `payload.as_object()` (matching `src/hssk/auth/profile.py:55`), extract trimmed strings (`""` if absent), return `None` only when `display_name.is_empty() && username.is_empty()`.

### Step 4: Fix Auth edge cases, defensive phone masking & Step 2 OTP UX (`login.rs`, `logging.rs`, `login_view.rs`, `hssk-cli`)

1. In `crates/hssk-core/src/auth/login.rs`:
   - Switch `looks_like_bad_credentials` and `classify_otp_failure` from `.to_ascii_lowercase()` to `.to_lowercase()` so Vietnamese uppercase (`"ĐÃ HẾT HẠN"`, `"KHÔNG ĐÚNG"`, `"SAI MẬT KHẨU"`) classifies reliably.
   - Add `pub fn mask_phone_defensively(raw: &str) -> String`: trim `raw`; if empty return `"***"`; if it already contains `'x'`, `'X'`, or `'*'`, return as-is; if `chars().count() < 6`, return `"***"`; otherwise keep first 3 chars + `'x'` repeated (`len - 5`) + last 2 chars (e.g. `"0976123456"` → `"097xxxxx56"`). Apply this in `initiate_signin` to `env.data` before building `SigninChallenge`.
   - Update `AuthHeaderProfile::Browser` so `#[cfg(target_os = "windows")]` sends a Windows Chrome `User-Agent` and `sec-ch-ua-platform: "\"Windows\""`, while macOS/other sends macOS Chrome headers.
   - Add explicit contract tests in `crates/hssk-core/tests/auth_contract_tests.rs` for: uppercase Vietnamese OTP expiration & bad credentials, unmasked `signin_v2` phone masking, and `AuthHeaderProfile::Browser` platform header matching.
2. In `crates/hssk-core/src/logging.rs`:
   - Add phone-value redaction in `JSON_SECRET_RE` (already covers `"phoneNumber":"..."`) and add a `PHONE_KV_RE` (`(?i)\b(phone|phoneNumber)\s*[=:]\s*([^\s,&"']+)`) so any debug/diagnostic string containing `phone=...` is scrubbed alongside passwords/OTPs/tokens.
3. In `crates/hssk-gui/src/views/login_view.rs`:
   - Clear `password_input` immediately upon:
     - transitioning Step 1 → Step 2 (`Ok(challenge)` in `start_signin_challenge`: `view.password_input.update(cx, |s, cx| s.clean(window, cx));`),
     - `InvalidCredentials` in Step 1 (clear `password_input` AND `view.password_input.focus_handle(cx).focus(window, cx)`!),
     - clicking `login-offline-bypass` or `login-cancel-switch` (`this.password_input.update(cx, |s, cx| s.clean(window, cx)); this.otp_input.update(cx, |s, cx| s.clean(window, cx));`),
     - `go_back_to_credentials` already focuses `password_input` (keep `password_input` clean).
   - Pass `win_handle = window.window_handle()` into `submit_otp`'s `cx.spawn` (`cx.update_window(win_handle, ...)`), matching `start_signin_challenge`, so UI state and focus update safely on the window context.
   - When `submit_otp` receives `Err(AuthError::OtpExpired { .. })`: **stay on `LoginStep::Otp`**, set `view.resend_cooldown = 0`, clear `view.otp_input`, and focus `view.otp_input` (or resend button) so **"Gửi lại OTP"** is immediately clickable in one click! (Do **not** revert to `LoginStep::Credentials`.)
4. In `crates/hssk-cli/src/main.rs`:
   - Allow up to `3` OTP verification attempts in `cmd_login` when `verify_otp` returns `Err(AuthError::OtpRejected { .. })` (re-prompting `"OTP incorrect — check SMS (keep leading zeros). Attempt 2/3"`), while breaking out and zeroizing secrets immediately on `OtpExpired`, `RateLimited`, `Timeout`, EOF/`Cancelled`, or after 3 failed attempts.
   - Update CLI auth output strings cleanly without relying on renamed engine `MessageCode`s if needed.

### Step 5: Embedded mapping seeders (`config.rs`) & `rust-toolchain.toml` cleanup

1. In `crates/hssk-core/src/config.rs`:
   - Embed the repo templates at compile time:
     ```rust
     pub const EXAMPLE_MAPPING_YAML: &str =
         include_str!("../../../config/mapping.example.yaml");
     pub const EXAMPLE_UPDATE_MAPPING_YAML: &str =
         include_str!("../../../config/mapping.update.example.yaml");
     ```
   - Add `Settings::mapping_file(&self) -> Result<PathBuf, HsskError>`, `Settings::update_overlay_file(&self) -> Result<PathBuf, HsskError>`, `Settings::ensure_mapping_file(&self) -> Result<PathBuf, HsskError>`, and `Settings::ensure_update_overlay_file(&self) -> Result<PathBuf, HsskError>` matching `src/hssk/config.py:124-184` (create `config_dir` if missing, write only if target does not exist, return target path).
   - Add unit test in `core_contracts_tests.rs` verifying `ensure_mapping_file` and `ensure_update_overlay_file` create missing files and never overwrite existing customized `mapping.yaml` / `mapping.update.yaml`.
2. In `rust-toolchain.toml`:
   - Remove the `targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"]` line, leaving:
     ```toml
     [toolchain]
     channel = "1.100.0"
     ```
     (CI macOS Intel build installs `x86_64-apple-darwin` explicitly via `rustup target add` so Windows CI doesn't download macOS stdlibs.)

## Verification

Run all checks after completing Steps 1–5:
```bash
cargo fmt --all -- --check && \
cargo clippy --workspace --all-targets -- -D warnings && \
cargo test --workspace && \
.venv/bin/pytest -q && \
.venv/bin/ruff check .
```
Expected:
- Zero rustfmt diffs, zero clippy warnings, all `hssk-core` & `hssk-gui` unit/contract/golden/fixture tests pass.
- Python test suite (`521 passed`) and `ruff check .` remain green.

## STOP conditions

- Any test in `tests/golden/vi_messages_golden.json` or `tests/fixtures/parity/{coerced_create.json, sample_report/events.jsonl}` disagrees with `src/hssk/events.py` or `src/hssk_gui/render.py` on deserialization or wording — stop and report the exact key/diff rather than modifying the golden/parity fixtures.
- `gpui-kit` `0.11` `InputState` fails to clear masked state cleanly via `.clean(window, cx)` or introduces focus panics inside `update_window` — stop and report the API behavior.
- Pre-existing Python tests regress — stop and fix before continuing to Plan `015b`.
