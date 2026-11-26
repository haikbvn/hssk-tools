# CLAUDE.md

Guidance for coding agents working in this repository.

## What this is

A cross-platform (Windows + macOS) native Rust + GPUI desktop app and CLI that bulk-pushes
health-checkup ("khám sức khoẻ") data from an Excel file into the national health-record system
**hososuckhoe.com.vn**, via that site's **internal/undocumented** API using the operator's own
authorized account. Operators are clinic staff, hence the GUI; `hssk-cli` drives the same
`hssk-core` engine.

> The hard safety constraints below (throttling, dry-run default, ledger, exact-match) are product
> requirements locked with the project owner — treat them as invariants, not implementation details
> to be optimized away.

## Commands

Rust toolchain is pinned in `rust-toolchain.toml` (`1.100.0`).

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --release --locked --workspace

cargo run -p hssk-gui                      # launch the GPUI desktop app
cargo run -p hssk-cli -- --help            # run CLI subcommands
```

CLI subcommands (`crates/hssk-cli/src/main.rs`):
- `hssk login [--username <USER>]` — interactive 2-step `signin_v2` → SMS OTP (`check-otp`) login
- `hssk logout` — clear saved token and cached facility profile
- `hssk template [-o <PATH>] [-m <MAPPING>] [--no-examples] [--no-protect] [--update | --delete]`
- `hssk validate -i <INPUT> [-m <MAPPING>] [--delete]` — offline mapping & cell validation
- `hssk run -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--reset-ledger] [--retry-pending] [--yes]`
- `hssk update -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--yes]`
- `hssk delete -i <INPUT> [-m <MAPPING>] [--commit] [--limit <N>] [--delay <SECS>] [--yes]`

Runtime knobs are `Settings` fields (`crates/hssk-core/src/config.rs`) overridable via `HSSK_*`
env vars or `.env` (e.g. `HSSK_REQUEST_DELAY=2`, `HSSK_DATA_DIR=/tmp/hssk`,
`HSSK_AUTH_HEADER_PROFILE=browser`).

## Architecture

### Cargo workspace (`crates/`)

- `crates/hssk-core` — pure, UI-free async engine (`tokio`, `reqwest` with `rustls`, `calamine`,
  `rust_xlsxwriter`, `serde-saphyr`, `keyring`) emitting structured `events::Msg` / `LogEvent`
  values and `pipeline::runner::Callbacks`.
- `crates/hssk-cli` — `clap` CLI driver (`hssk` binary) rendering English diagnostics via
  `events::render_en`.
- `crates/hssk-gui` — native desktop app (`hssk-gui` binary) built with `gpui-kit` (`0.11`).

### Per-row pipeline (`crates/hssk-core/src/pipeline/runner.rs`)

`run` (Create), `run_update` (Update), and `run_delete` (Delete) share a single `_run_batch`
skeleton (`RunOptions` + `Callbacks`), holding `RunLock` for the duration of the batch and writing
reports (`results.csv`, `results.xlsx`, `events.jsonl`, `payloads/`).

Create path:
```
reader::read_rows          # Excel -> raw rows, validates mapped columns exist
  -> coerce::coerce_row    # types/dates/VN-decimals -> API values + warnings
  -> Ledger::state         # skip 'done'; hold/flag 'pending' unless --retry-pending
  -> patients::resolve     # search API -> exact patientId + medicalIdentifierCode
  -> payload::builder      # canonical template + defaults + coerced values + validate_payload
  -> dry-run: write JSON   |   commit: mark pending -> exams::create -> mark done
```

Update path skips patient search and the ledger (`medicalRecordId` -> `records::fetch_detail` ->
`update_builder::build_update` -> `records::update`). Delete path filters the overlay mapping to
identifier + `medicalRecordId`, verifies record detail, and sends delete (no ledger).

### Safety invariants (do not weaken)

- **Never overload the server.** All API calls go through `api/client.rs:ApiClient`: strictly
  sequential, `request_delay` + `jitter`, exponential backoff on 429/5xx + transient errors
  (honoring `Retry-After`), circuit breaker after N consecutive failures, and `CancellationToken`
  awareness during waits.
- **Dry-run is the default.** Live sends require `--commit` (CLI) or unticking Dry-run **and**
  confirming `confirm_production` (GUI, Cancel-focused by default).
- **Write-ahead dedup ledger.** `pipeline/ledger.rs:Ledger` writes `pending` before `create` and
  `done` on confirmed success, fsyncing appends so interrupted sends are flagged rather than
  silently duplicated.
- **Single-instance & batch locks.** `lock.rs:SingleInstanceLock` prevents concurrent GUI windows;
  `pipeline/lock.rs:RunLock` prevents concurrent GUI/CLI batches from racing the ledger.
- **Exact patient matching.** `patients::resolve` refuses ambiguous matches unless configured
  otherwise via `search.multi_match`.

### Payload assembly & response probing

- `payload/templates.rs` + `payload/models.rs` define the canonical create body and valid field
  sets (`RECORD_INFO_TARGETS`, `PATIENT_DETAIL_TARGETS`). `builder::validate_payload` rejects
  unknown keys (e.g., typos in `mapping.yaml` `defaults`) without mutating wire bytes or leaking
  PII cell inputs.
- `api/adapters.rs` contains tolerant response probers and emits one-time `LOG_DRIFT` warnings on
  unrecognized non-empty server payloads.

### Auth, TokenStore & `UiSettings` migration

- **2-step login (`crates/hssk-core/src/auth/login.rs`)**: `AuthClient::initiate_signin` calls
  `POST /api/v1/resource/authentication/signin_v2` and returns `SigninChallenge` (`masked_phone`);
  `AuthClient::verify_otp` calls `check-otp` with `Credentials` + `OtpCode` (both `Zeroize` on
  drop/error, preserving leading zeros in OTP); `commit_authenticated_session` persists the token
  and hydrates facility profile (`auth/profile.rs`).
- **Header profiles**: `AuthHeaderProfile::Native` (default) vs `Browser`
  (`HSSK_AUTH_HEADER_PROFILE=browser`).
- **Token persistence (`auth/token_store.rs`)**: OS keychain (`service = "hssk-tools"`,
  `user = "token"`) with silent fallback to a gitignored `chmod 600` file in `secrets_dir()`,
  schema-compatible with `v1.x` tokens.
- **UI settings (`ui_settings.rs`)**: Persisted in `config_dir()/ui-settings.json`. On first load,
  automatically performs a one-time migration from `v1.x` `QSettings` (macOS
  `~/Library/Preferences/com.hssk-tools.hssk-gui.plist` or Windows
  `HKCU\Software\hssk-tools\hssk-gui`), preserving `language`, `terms_accepted`, `mode`,
  `last_file`, `recent_files`, `delay`, `limit`, `dry_run`, `check_updates`, and `auto_purge`.

### GPUI desktop shell (`crates/hssk-gui/src/`)

- Entry point (`main.rs`): `AppRootView` manages `TermsView` -> `LoginView` / `WorkspaceShellView`,
  app menus, keyboard shortcuts, close guard, and `SingleInstanceLock`.
- **Live language switching**: Vietnamese (`Language::Vi`) is default; switching language in
  `TermsView`, `LoginView`, or `Preferences` updates menus and re-renders active views immediately
  via `LanguageChanged` events without requiring an app restart.
- **Theme (`theme.rs`)**: Clinical teal primary palette (`#1F8A86` light / `#2CA8A3` dark) layered
  on GitHub Primer semantic tokens, synced live with OS Light/Dark appearance.
- **Assets (`assets.rs`)**: `HsskAssets` embeds `assets/sponsor/momo.png` and
  `packaging/assets/icon.png` directly into the binary via `include_bytes!`.
- **Views & Dialogs**: `views/workspace_shell.rs`, `views/results_panel.rs` (batched row updates,
  filtering, 5,000-line log cap), `views/login_view.rs` (2-step login + offline mode),
  `views/terms_view.rs`, and `dialogs/{about,confirm_production,guide,legal,preferences,sponsor,support}.rs`.
- **Updater (`hssk-core/src/updater.rs`)**: Fail-closed GitHub Releases check + HTTPS download
  restricted to GitHub hosts with mandatory SHA-256 verification.

## Packaging & CI

3-target release matrix in [`.github/workflows/build.yml`](.github/workflows/build.yml):
- **macOS (`macos-arm64`, `macos-intel`)**: `packaging/macos/make_app.sh` assembles and ad-hoc
  signs `dist/HSSK Tools.app` (`Info.plist.in`, `hssk-gui` + `hssk` binaries, `icon.icns`, example
  mappings, `momo.png`), verifies binary arch via `lipo -archs`, and `packaging/make_dmg.sh` builds
  `out/HSSK-Tools-<ver>-<arch>.dmg` (`apple-silicon` / `intel`).
- **Windows (`windows`)**: `crates/hssk-gui/build.rs` embeds `packaging/assets/icon.ico` and
  version metadata via `winresource`; CI stages `hssk-gui.exe` + `hssk.exe` into `dist\hssk-gui\`
  and compiles `packaging/hssk_gui.iss` (`AppId={{B9F46FFD-C84B-48CE-B65B-C19E41A88FAD}}`) with
  `[InstallDelete]` cleaning up legacy `v1.x` `_internal\` and `ms-playwright\` directories.

## Transitional Python layout

Legacy Python source (`src/hssk/`, `src/hssk_gui/`), Python tests (`tests/test_*.py`),
`pyproject.toml`, `constraints.txt`, and PyInstaller specs (`packaging/hssk_gui.spec`,
`packaging/launch.py`, `packaging/runtime_hook_playwright.py`) remain in the repository strictly
during `2.0.0-alpha` cutover validation and will be removed in a dedicated post-`v2.0.0` cleanup PR.
**Keep `tests/golden/` and `tests/fixtures/parity/` permanently** — Rust integration tests depend
on them.

## Notes

- Excel files, reports, tokens, `secrets/`, and user `mapping.yaml` / `mapping.update.yaml`
  contain PII or secrets and are gitignored — never commit them.
- `support_bundle.rs` zips redacted logs (`logs/hssk.log`), mappings, and settings snapshot while
  excluding `secrets/` (token + profile), matching `v1.x` privacy guarantees.
- Keep Vietnamese diacritics and exact constant strings in `payload/templates.rs` unchanged.
