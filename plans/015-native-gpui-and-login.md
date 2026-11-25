# 015 · Master Architecture: Native GPUI Desktop App, UI Redesign, and 2-Step HSSK Sign-in

> **Baseline inspected**: commit `36f9b00` (`v1.18.0`), updated with maintainer decisions on `2026-11-25`.
> **How to execute**: Do **not** execute this overview document directly. Execute the self-contained sub-plans in order ([015a](015a-phase1-remediation-and-contracts.md) → [015b](015b-phase2-offline-engine-parity.md) → [015c](015c-phase3-network-pipeline-reports-ops.md) → [015d](015d-phase4-gpui-workspace-and-dialogs.md) → [015e](015e-phase5-packaging-ci-and-cutover.md)) and keep [plans/README.md](README.md) updated.

## End State

Replace the PySide6 + PyInstaller + ~130 MB Playwright Chromium desktop app with a pure-Rust workspace:
- `crates/hssk-core`: UI-free core engine, direct 2-step authentication (`signin_v2` → `check-otp`), OS credential/profile store, Excel coercion/templating, payload validation/assembly, sequential throttled API client, write-ahead `pending`/`done` JSONL ledger, cross-process `RunLock`, reports, retention maintenance, redacted support bundle, and fail-closed GitHub release updater.
- `crates/hssk-cli`: Full-parity CLI (`hssk login`, `logout`, `template`, `validate`, `run`, `update`, `delete`). During the transition period, Python `src/hssk/cli.py:cmd_login` delegates interactively to the Rust `hssk login` binary when present (`--browser` keeps the emergency Playwright fallback until final cutover).
- `crates/hssk-gui`: Native desktop UI built on **GPUI** via `gpui-kit` `0.11` (`gpui-component` + bundled assets), packaged cleanly for Windows (`x86_64-pc-windows-msvc`), Apple Silicon (`aarch64-apple-darwin`), and Intel Mac (`x86_64-apple-darwin`) with Polar licensing completely removed.

---

## Maintainer-Locked Decisions (2026-11-25 — Do Not Relitigate)

1. **Polar License Removal**: Remove Polar licensing (`api.polar.sh` validation, `LicenseDialog`, `hssk license`, and Terms purchase/refund sections) across the Rust workspace, transitional Python code, and public docs (`README.md`, `CHANGELOG.md`, and unmerged `advisor/014-website-redesign` `docs/index.html` before merging).
2. **UI Stack & Design Direction (`gpui-kit 0.11`)**: Build with `gpui-kit` (`0.11`), synced live to OS Light/Dark appearance. Apply HSSK's crisp clinical teal accent (`#1F8A86` light / `#2FB8B2` dark) paired with GitHub Primer semantic safety tokens (`success`, `info`, `warning`, `danger`, `muted`, amber/warning `PENDING_VERIFY`, red `PRODUCTION` warning banner and live-action button).
3. **2-Step Sign-in Screen + Offline Bypass**: After first-run Terms consent (`terms_accepted`), unauthenticated launches open a Vietnamese-first 2-step Sign-in screen (`1. Tài khoản` → `2. Mã OTP`) with a subtle offline bypass (**`"Tiếp tục ngoại tuyến (Kiểm tra / Tạo file mẫu)"`**) for offline Excel template/validation work. Inside the workspace, a live header session pill shows facility identity, 1-second TTL countdown, **"Đổi tài khoản"**, **"Đăng xuất"**, and **"Thử tải hồ sơ"** when profile hydration failed.
4. **Expired OTP UX (`AuthError::OtpExpired`)**: When `check-otp` reports an expired OTP in GPUI, **stay on Step 2 (`LoginStep::Otp`)** and immediately reset `resend_cooldown = 0` so **"Gửi lại OTP"** is clickable in one click without re-entering credentials.
5. **Facility-ID (`healthfacilitiesId`) Guard**: `ProfileData.healthfacilities_id` (extracted from `_(\d+)_` in the logged-in username) overrides `medicalRecordInfo.healthfacilitiesId` when present. If `profile.json` is unavailable or the username does not match `_(\d+)_`, `create`/`update` batches **proceed whenever `healthfacilitiesId` is populated** via `mapping.yaml` defaults or (in `update` mode) the fetched existing record, failing closed (per-row `INVALID` / `ROW_PAYLOAD_INVALID`) **only** when the final assembled payload's `healthfacilitiesId` would be null or blank.
6. **Username Memory & WAF Header Profile**: Persist only `last_username` in `ui-settings.json` (never password, OTP, or tokens). Auth and API requests default to clean native headers (`Accept`, `Content-Type`, `Origin`, `Referer`, `User-Agent: hssk-tools/<version>`), with `HSSK_AUTH_HEADER_PROFILE=browser` supplying OS-appropriate browser headers for Cloudrity WAF compatibility if needed.

---

## Cross-Language Wire & Disk Contracts (Upgrade/Rollback Critical)

Every phase must preserve byte-level compatibility with existing `v1.x` user data directories, credentials, ledgers, and test fixtures:

| Surface | Exact Contract | Source of Truth |
|---|---|---|
| **App Data & Config Dirs** | Windows: `%LOCALAPPDATA%\hssk-tools\hssk-tools` for **both** `data_dir` and `config_dir` (exact `platformdirs` parity — **never** `directories::ProjectDirs`). macOS: `~/Library/Application Support/hssk-tools` for both. | `src/hssk/config.py:65-76`, `crates/hssk-core/src/config.rs:218-255` |
| **OS Keyring & Token** | Service `"hssk-tools"`, user `"token"`. Windows writes `TargetName = "hssk-tools"` (`Entry::new_with_modifiers` `target = "hssk-tools"`) with fallback reads on `"token@hssk-tools"` and `"token.hssk-tools"`. Degrades silently to `0o600` `secrets_dir()/token.json` and migrates legacy file → keyring on read. | `src/hssk/auth/token_store.py:27-150`, `crates/hssk-core/src/auth/token_store.rs:15-268` |
| **`secrets/profile.json`** | JSON `{"display_name": "<str, never null>", "username": "<str, never null>", "healthfacilities_id": "<str\|null>", "captured_at": <f64>}`. Must never serialize `null` for `display_name`/`username` while transitional Python reads it (`profile.py:100`). | `src/hssk/auth/profile.py:73-106`, `crates/hssk-core/src/auth/profile.rs:19-28` |
| **`config_dir()/ui-settings.json` + Legacy `QSettings`** | Legacy Python uses `QSettings("hssk-tools", "hssk-gui")` → macOS `~/Library/Preferences/com.hssk-tools.hssk-gui.plist`, Windows `HKCU\Software\hssk-tools\hssk-gui`. Migrates `language`, `terms_accepted`, `delay`, `limit`, `dry_run`, `check_updates`, `auto_purge`, `mode` (fallback `update_mode`), `last_file`, and JSON-encoded `recent_files` (max 5). Never overwrites existing corrupt `ui-settings.json` on startup or persists before `terms_accepted == true`. | `src/hssk_gui/settings.py:9-148`, `src/hssk_gui/app.py:21-31` |
| **`signin_v2` Wire Contract** | `POST /api/v1/resource/authentication/signin_v2` JSON `{"username": "...", "password": "..."}`. Requires HTTP 200, JSON `code == 200`, non-empty `data` string (defensively masked if server omits masking). `redirect::Policy::none()`, zero retries, HTTPS required for non-loopback. | `crates/hssk-core/src/auth/login.rs` |
| **`check-otp` Wire Contract** | `POST /api/v1/resource/authentication/check-otp` JSON `{"username": "...", "password": "...", "phoneNumber": null, "otp": "012345", "captcha": null}` (explicit JSON nulls, leading OTP zeros preserved). Requires HTTP 200, JSON `code == 200`, `Bearer` `token_type`, valid 3-segment JWT `access_token`. Effective expiry = `min(jwt_exp, now + expires_in)` when both present; `refresh_token` ignored/unpersisted. | `crates/hssk-core/src/auth/login.rs` |
| **Typed Engine Events & Statuses** | Exact **32** `SCREAMING_SNAKE_CASE` `MessageCode` variants (`ROW_CREATED`..`PASSTHROUGH`), `Msg { code, params, detail }`, `LogEvent { code, params, detail, level }`, and **12** `SCREAMING_SNAKE_CASE` `Status` variants including `PENDING_VERIFY`. Byte-stable `render_en`; typed VI/EN rendering in GUI (no regex re-parsing). | `src/hssk/events.py:21-188`, `src/hssk/pipeline/results.py:17-30`, `tests/golden/vi_messages_golden.json` |
| **Locks** | `data_dir()/hssk-gui.lock` (`SingleInstanceLock`, GUI lifetime) and `data_dir()/hssk.lock` (`RunLock`, cross-process batch lifetime across CLI + GUI). | `src/hssk/pipeline/lock.py`, `src/hssk_gui/app.py:46` |
| **Ledger & Run Reports** | `data_dir()/ledger.jsonl` (`\`/`\|` escaped keys, write-ahead `{"key","pending":true,"ts"}` + `fsync` before create, `{"key","recordId","ts"}` + `fsync` after create). Output under `data_dir()/output/run-YYYYMMDD-HHMMSS[-dryrun]/`: `results.csv` (UTF-8 BOM, CRLF), `events.jsonl` (with `codes`), `results.xlsx` (`Results` sheet). | `src/hssk/pipeline/ledger.py`, `src/hssk/report.py` |
| **Versioning & Rollback** | Workspace uses `2.0.0-alpha.x` while pre-cutover; shipped `v1.18.0` Python `parse_version` rejects pre-release tags so alphas do not prompt v1 users; Rust `updater.rs` uses `semver` (`2.0.0 > 2.0.0-alpha.1`). **Rollback trap**: `v1.18.0` enforces the Polar paywall, so emergency rollback for Polar-free users requires either cutting a Polar-free `v1.18.1` Python release before `v2.0.0` or rolling back to `v1.17.1`. | `src/hssk_gui/update_check.py:38-46`, `Cargo.toml:10` |

---

## Safety & Security Invariants (Never Weaken)

1. **Sequential & Throttled Network I/O**: All data HTTP calls go through a single sequential `ApiClient` enforcing `request_delay` + random `jitter`, exponential backoff with full jitter on `{429, 500, 502, 503, 504}` + transport errors (honoring `Retry-After` seconds or HTTP-date), circuit breaker after `circuit_breaker_threshold` consecutive failures, and immediate `CancellationToken` abort on Stop. Auth requests (`AuthClient`) perform **zero** automatic retries and refuse HTTP redirects (`UnexpectedRedirect`).
2. **Dry-run Default & Confirm Guard**: CLI `run`/`update`/`delete` require `--commit` (`--yes` or interactive confirmation); GUI starts with Dry-run ON and requires confirming a danger dialog whose default/focused button is **Cancel**.
3. **Zero Credential/PII Leakage**: Passwords and OTPs live in `Zeroizing<String>` and are cleared from UI `InputState` immediately upon leaving Step 1, cancelling, skipping offline, or dropping `LoginView`. Logs scrub `Bearer`, bare JWTs, JSON secret fields, and phone numbers; `hssk_*` crates cap at `DEBUG` while HTTP crates stay at `WARN`; payload validation errors emit field paths + reasons only (never cell input values); `build_support_bundle` excludes `secrets/`, `payloads/`, and `search_response_*.json`.

---

## Sub-Plan Execution Index

| Plan | Phase & Focus | Effort | Depends on |
|---|---|---|---|
| [015a](015a-phase1-remediation-and-contracts.md) | Phase 1 remediation: typed `events.rs` & regex-free `i18n.rs`, `QSettings` migration & startup-save safety, `profile.json` parity, Vietnamese/phone/OTP/focus auth fixes, embedded mapping seeders, `rust-toolchain.toml` cleanup | M | — |
| [015b](015b-phase2-offline-engine-parity.md) | Phase 2: `mapping.rs` (`IndexMap` + lossless `save_record_defaults`), `excel/{reader,coerce,template}`, `payload/` (60+15 schema, zero-PII gate, facility guard), CLI `template`/`validate`, Phase 0 fixture parity tests | L | 015a |
| [015c](015c-phase3-network-pipeline-reports-ops.md) | Phase 3: sequential throttled `ApiClient`, `adapters`/`patients`/`exams`/`records`, write-ahead `Ledger` + `RunLock` + shared `_run_batch`, `report`/`maintenance`/`support_bundle`/`updater`, CLI `run`/`update`/`delete` | XL | 015b |
| [015d](015d-phase4-gpui-workspace-and-dialogs.md) | Phase 4: full GPUI workspace (drag-drop, native menus, `SafetyStepper`, `PRODUCTION` banner, `--retry-pending`), virtualized `ResultsPanel` (`120ms` batching, `PENDING_VERIFY` pill, TSV/CSV), all dialogs, Tokio channel bridge, Windows subsystem + single-instance alert | XL | 015c |
| [015e](015e-phase5-packaging-ci-and-cutover.md) | Phase 5: macOS `.app` + DMG scripts, Windows `.exe` icon + Inno `[InstallDelete]`, 3-target GitHub Actions CI matrix, Polar doc/website cleanup, upgrade/rollback gates, final Python retirement checklist | L | 015d |

---

## Release Evidence Required

- `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` green on all 3 targets (`aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-msvc`).
- Fixture parity green against `tests/golden/vi_messages_golden.json` and `tests/fixtures/parity/{create_sample,update_sample,delete_sample}.xlsx`, `coerced_create.json`, `payloads_create.json`, `payload_update.json`, `sample_ledger.jsonl`, and `sample_report/{results.csv,events.jsonl}`.
- Installed-build manual checks on Apple Silicon macOS, Intel macOS (Rosetta/Intel host), and Windows x86_64: cross-language keyring & `platformdirs` migration from `v1.18.0`, legacy `QSettings` migration, expired-token relaunch, Step 2 `OtpExpired` one-click resend, `attempt_id` stale-response rejection, Vietnamese Telex/VNI IME, masked password & clipboard paste, VoiceOver / Narrator focus traversal, and Light/Dark OS switching.
- Sanitized live smoke test (`signin_v2` → SMS OTP → `check-otp` → `sys-users/?isLogin=true` → `hssk run` dry-run), plus in-place upgrade and rollback verification.
