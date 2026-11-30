# Plan 015e: Native 3-Target Packaging, CI Matrix, Polar Doc Cleanup, Upgrade/Rollback & Cutover

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git status -sb && cargo test --workspace`
> Confirm Plans `015a`–`015d` are complete and `cargo test --workspace` passes cleanly before updating installers, CI workflows, and documentation.
>
> **Master architecture**: see [015-native-gpui-and-login.md](015-native-gpui-and-login.md).

## Status

- **Priority**: P1
- **Effort**: L
- **Risk**: HIGH (broken `AppId` breaks Windows upgrades; missing `[InstallDelete]` leaves ~350 MB of legacy Chromium; version mismatch breaks `updater.rs`; `v1.18.0` Polar paywall blocks rollback unless handled)
- **Depends on**: [015d](015d-phase4-gpui-workspace-and-dialogs.md)
- **Category**: architecture / packaging, CI & cutover
- **Planned at**: commit `36f9b00` (v1.18.0), 2026-11-25

## Why this matters

Phase 5 produces shippable, drop-in replacement installers (`HSSK-Tools-<ver>-apple-silicon.dmg`, `HSSK-Tools-<ver>-intel.dmg`, `HSSK-Tools-Setup-<ver>.exe`) from GitHub Actions, finishes removing all Polar license references from documentation and landing page branches, verifies in-place upgrade and safe rollback on real `v1.x` user profiles, and establishes the cutover checklist before retiring legacy PySide6/Playwright source in a final cleanup PR.

## Decisions already made (maintainer-approved — do not relitigate)

1. **Preserve installer identities & filenames**: Keep Inno Setup `AppId={{B9F46FFD-C84B-48CE-B65B-C19E41A88FAD}` and artifact naming (`HSSK-Tools-<ver>-apple-silicon.dmg`, `HSSK-Tools-<ver>-intel.dmg`, `HSSK-Tools-Setup-<ver>.exe`) unchanged so existing `updater.rs` and `v1.18.0` auto-update asset selection work seamlessly once `2.0.0` releases.
2. **Clean up legacy PyInstaller/Playwright directories on Windows upgrade**: Use `[InstallDelete]` in `packaging/hssk_gui.iss` for `{app}\_internal` and `{app}\ms-playwright`.
3. **Zero Polar remnants**: Remove Polar sections from `README.md`, `CHANGELOG.md`, and coordinate removal from unmerged `advisor/014-website-redesign` (`docs/index.html`) before merging to `main`.
4. **Two-stage retirement**: Keep transitional Python engine/CLI functional during `2.0.0-alpha.x` validation; delete Python source, `pyproject.toml`, `constraints.txt`, and PyInstaller specs only in a dedicated cleanup PR after `v2.0.0` installed checks pass.

## Current state

- `packaging/make_dmg.sh` (60 lines): reads version via `.venv/bin/python -c 'import hssk; print(hssk.__version__)'`, inspects `dist/HSSK Tools.app/Contents/MacOS/hssk-gui` via `lipo -archs`, outputs `out/HSSK-Tools-<ver>-<arch>.dmg`.
- `packaging/hssk_gui.iss` (56 lines): copies `..\dist\hssk-gui\*` into `{app}`, uses `AppId={{B9F46FFD-C84B-48CE-B65B-C19E41A88FAD}`, no `[InstallDelete]` entries yet.
- `.github/workflows/build.yml` (177 lines): triggers PR builds only on `src/**`, `tests/**`, `packaging/**`, `pyproject.toml`, `constraints.txt`, `.github/workflows/build.yml`; runs Python lint + pytest + PyInstaller + Playwright cache on `windows-latest`, `macos-14`, `macos-14` (`arch -x86_64` Rosetta). Still uses `softprops/action-gh-release@718ea10b132b3b2eba29c1007bb80653f286566b`.
- `README.md` (lines 30–59): still documents Polar license keys (`## License`) and Python 3.12 / Playwright installation.
- `CHANGELOG.md` (lines 7–20): documents `v1.18.0` Polar paywall.
- `plans/README.md`: notes `advisor/014-website-redesign` (`acce428`) describes the Polar model.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Rust lint & test | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` | exit 0 |
| Local macOS bundle | `cargo build --release --workspace && bash packaging/macos/make_app.sh && bash packaging/make_dmg.sh` | `out/HSSK-Tools-<ver>-apple-silicon.dmg` created |
| Tag version guard | `grep -E '^version = ' Cargo.toml` | matches git release tag without `v` |

## Scope

**In scope**:
- `Cargo.toml`, `crates/hssk-gui/Cargo.toml`, `crates/hssk-gui/build.rs` (Windows icon/version resource)
- `packaging/macos/Info.plist.in`, `packaging/macos/make_app.sh`, `packaging/make_dmg.sh`
- `packaging/hssk_gui.iss`
- `.github/workflows/build.yml`
- `README.md`, `CHANGELOG.md`, `CLAUDE.md`
- Post-stabilization cleanup PR specification (final step, gated behind release verification)

**Out of scope**:
- Feature additions to `crates/hssk-core` or `crates/hssk-gui`
- Merging `advisor/014-website-redesign` until its Polar copy is removed

## Git workflow

- Packaging/CI commit style: `build(packaging,ci): add native 3-target Rust packaging, Windows cleanup, and Polar doc removal`
- Final Python retirement commit (separate PR after `v2.0.0` verification): `chore: retire legacy PySide6/Playwright implementation after native cutover`
- Do **not** push tags or force-push unless explicitly instructed.

## Steps

### Step 1: macOS `.app` Bundler & DMG Script (`packaging/macos/`, `packaging/make_dmg.sh`)

1. Create `packaging/macos/Info.plist.in` with template placeholders `__VERSION__` and `__BUNDLE_VERSION__`:
   - `CFBundleIdentifier` = `vn.hososuckhoe.hssktools`
   - `CFBundleName` / `CFBundleDisplayName` = `HSSK Tools`
   - `CFBundleExecutable` = `hssk-gui`
   - `CFBundleIconFile` = `icon.icns`
   - `CFBundlePackageType` = `APPL`
   - `LSMinimumSystemVersion` = `11.0`
   - `NSHighResolutionCapable` = `<true/>`
   - `CFBundleDocumentTypes` declaring `.xlsx` and `.xlsm` as Viewer role so double-click / Open With works cleanly.
2. Create `packaging/macos/make_app.sh [version] [cargo_target]`:
   - Resolve `version` from `$1` or parse `[workspace.package]` `version` from `Cargo.toml` (fail if empty).
   - Locate release binaries in `target/${TARGET}/release/` (or `target/release/` when `$2` is empty): `hssk-gui` and `hssk`.
   - Build clean `dist/HSSK Tools.app/Contents/{MacOS,Resources}`:
     - Copy `hssk-gui` and `hssk` into `Contents/MacOS/` (`chmod +x`).
     - Copy `packaging/assets/icon.icns`, `config/mapping.example.yaml`, `config/mapping.update.example.yaml` (into `Resources/config/`), and `assets/sponsor/momo.png` (into `Resources/assets/sponsor/`).
     - Render `Info.plist.in` → `Contents/Info.plist`.
     - Verify binary arch via `lipo -archs` (`arm64` for `aarch64-apple-darwin`, `x86_64` for `x86_64-apple-darwin`).
     - Run `codesign --force --deep --sign - "dist/HSSK Tools.app"` so Apple Silicon ad-hoc execution succeeds cleanly without Gatekeeper corruption errors.
3. Update `packaging/make_dmg.sh`:
   - Replace the `.venv/bin/python` version lookup (`line 14`) with a Python-free `Cargo.toml` version extraction (e.g. `awk -F'"' '/^version = /{print $2; exit}' Cargo.toml`) and update header comment to reference `packaging/macos/make_app.sh`. Keep `DMG_PATH="$OUT_DIR/HSSK-Tools-${VERSION}-${ARCH}.dmg"` unchanged!

### Step 2: Windows `.exe` Resources & Inno Setup Upgrade Cleanup (`crates/hssk-gui/build.rs`, `packaging/hssk_gui.iss`)

1. Add `[target.'cfg(windows)'.build-dependencies]` `winresource = "0.1"` in `crates/hssk-gui/Cargo.toml` (and root `Cargo.toml`) and create `crates/hssk-gui/build.rs`:
   - When `CARGO_CFG_TARGET_OS == "windows"`, attach `../../packaging/assets/icon.ico` and version metadata to `hssk-gui.exe` (and re-run on icon change via `println!("cargo:rerun-if-changed=...")`).
2. Update `packaging/hssk_gui.iss`:
   - Keep `AppId={{B9F46FFD-C84B-48CE-B65B-C19E41A88FAD}}`, `PrivilegesRequired=lowest`, `OutputBaseFilename=HSSK-Tools-Setup-{#MyAppVersion}`, and `MyAppExeName = "hssk-gui.exe"` **identical**.
   - Stage `..\dist\hssk-gui\*` containing both `hssk-gui.exe` and `hssk.exe`.
   - Add `[InstallDelete]` section removing legacy PyInstaller & Playwright directories during in-place upgrades:
     ```iss
     [InstallDelete]
     Type: filesandordirs; Name: "{app}\_internal"
     Type: filesandordirs; Name: "{app}\ms-playwright"
     ```

### Step 3: GitHub Actions 3-Target Rust CI Matrix (`.github/workflows/build.yml`)

Rewrite `.github/workflows/build.yml` for pure-Rust builds (preserving identical release asset paths/names and SHA-pinned release action):
1. Update `pull_request.paths` to watch: `crates/**`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `config/**`, `assets/**`, `packaging/**`, `.github/workflows/build.yml`, plus `src/**` / `tests/**` until Python retirement.
2. Add `lint` job:
   - `ubuntu-latest`: `cargo fmt --all -- --check` + `cargo clippy -p hssk-core -p hssk-cli --locked --all-targets -- -D warnings` (plus full `--workspace` clippy on the `macos-arm64` / `windows` runners where native Metal/DirectX GPUI deps exist without Linux X11/Wayland packages, OR install the exact Linux GPUI system libraries if `hssk-gui` compiles on `ubuntu-latest` — verify on CI!).
   - Keep transitional Python lint (`ruff` / `mypy` / `pytest`) job running while `src/` remains in the repo.
3. Update `build` matrix (`fail-fast: false`, `Swatinem/rust-cache@v2`):
   - `windows` (`windows-latest`, target `x86_64-pc-windows-msvc`): `cargo clippy --workspace --locked --all-targets -- -D warnings`, `cargo test --workspace --locked`, `cargo build --release --locked --workspace`, stage `dist\hssk-gui\{hssk-gui.exe, hssk.exe}`, build Inno Setup `.exe`.
   - `macos-arm64` (`macos-14`, target `aarch64-apple-darwin`): `cargo clippy --workspace --locked --all-targets -- -D warnings`, `cargo test --workspace --locked`, `cargo build --release --locked --workspace`, `bash packaging/macos/make_app.sh`, `bash packaging/make_dmg.sh`.
   - `macos-intel` (`macos-14`, target `x86_64-apple-darwin`): `softwareupdate --install-rosetta --agree-to-license || true`, `rustup target add x86_64-apple-darwin`, `arch -x86_64 cargo test --workspace --locked --target x86_64-apple-darwin`, `cargo build --release --locked --workspace --target x86_64-apple-darwin`, `bash packaging/macos/make_app.sh "$VER" x86_64-apple-darwin`, `bash packaging/make_dmg.sh "$VER" intel`.
4. Extract `version` from `Cargo.toml`, and add a tag verification guard on `startsWith(github.ref, 'refs/tags/')`: fail immediately if `${GITHUB_REF_NAME#v} != ${VER}`!
5. Upload `out/*` and attach `artifacts/**/*.dmg` + `artifacts/**/*.exe` via `softprops/action-gh-release@718ea10b132b3b2eba29c1007bb80653f286566b`.

### Step 4: Polar Cleanup, Docs Update & Upgrade/Rollback Verification

1. Update `README.md`:
   - Remove the `## License` Polar section (lines 30–44) and `Requirements` Python/Playwright instructions.
   - Document native downloads (`apple-silicon.dmg`, `intel.dmg`, `Setup-*.exe`), direct 2-step sign-in + offline template/validation mode, and Rust source build (`cargo run -p hssk-gui` / `cargo run -p hssk-cli`).
2. Update `CHANGELOG.md`: prepend `## [2.0.0]` entry covering native GPUI desktop rewrite, 2-step `signin_v2` → `check-otp` sign-in (removing ~130 MB Playwright Chromium), clinical teal UI redesign, and full removal of Polar license gating.
3. Update `CLAUDE.md`: document the Rust Cargo workspace (`crates/hssk-core`, `crates/hssk-cli`, `crates/hssk-gui`), `cargo test` / `cargo clippy` commands, GPUI UI patterns, and updated auth architecture.
4. **Website branch coordination (`docs/index.html`)**: Inspect unmerged `advisor/014-website-redesign` (`git show advisor/014-website-redesign:docs/index.html`) and strip Polar checkout/pricing/license copy (and highlight native 2-step login + free clinical tool) **before** merging `docs/index.html` to `main`.
5. **Upgrade & Rollback Verification Protocol (mandatory before cutting `v2.0.0`)**:
   - **Rollback readiness**: Because `v1.18.0` shipped with the hard Polar paywall (`012`), decide and execute one before releasing `v2.0.0`: either tag a Polar-free `v1.18.1` maintenance Python release from `main` (which already has Polar removed in `src/`!) OR document `v1.17.1` as the rollback target.
   - **Side-by-side synthetic workbook parity**: Run identical create/update/delete synthetic workbooks through `v1.18.1`/Python and `hssk` Rust CLI against local mock server; diff `ledger.jsonl`, dry-run payloads, `results.csv`, `events.jsonl`, and `results.xlsx`.
   - **In-place upgrade test (Windows + macOS)**: Copy a real/populated `v1.18.0` user data folder (`%LOCALAPPDATA%\hssk-tools\hssk-tools` on Windows, `~/Library/Application Support/hssk-tools` + `com.hssk-tools.hssk-gui.plist` + OS keychain token on macOS), install `2.0.0-alpha`, launch `hssk-gui`, and verify:
     - Existing `mapping.yaml`, `mapping.update.yaml`, `ledger.jsonl`, `output/` reports, `QSettings` preferences (`terms_accepted`, `language`, `recent_files`, `mode`, `last_file`), and OS keychain token load intact.
     - Legacy `{app}\_internal` and `{app}\ms-playwright` are removed on Windows upgrade.
   - **Authorized live auth smoke test**: Run sanitized live `signin_v2` → SMS OTP → `check-otp` → `GET /api/v1/resource/sys-users/?isLogin=true` → `hssk run` (dry-run only), verifying whether `AuthHeaderProfile::Native` passes Cloudrity WAF or requires switching default to `Browser`.

### Step 5: Final Python Retirement (Separate Follow-up PR AFTER `v2.0.0` Ships)

Only after `v2.0.0` release builds pass all checks above in production:
- Remove `src/hssk/`, `src/hssk_gui/`, Python test modules `tests/test_*.py` / `tests/conftest.py`, `pyproject.toml`, `constraints.txt`, `packaging/hssk_gui.spec`, `packaging/launch.py`, `packaging/runtime_hook_playwright.py`, and Python CI jobs.
- Remove `--browser` delegation remnants and **keep** `tests/golden/` and `tests/fixtures/parity/` permanently for Rust CI parity tests!

## Verification

```bash
cargo fmt --all -- --check && \
cargo clippy --workspace --all-targets -- -D warnings && \
cargo test --workspace && \
grep -rn -i "polar" README.md packaging/ crates/ .github/
```
Expected:
- Zero Polar hits across `README.md`, `packaging/`, `crates/`, and `.github/`.
- Tag/version matching, macOS `.app` & DMG creation (`lipo -archs` validated), Windows `.iss` staging & `[InstallDelete]` validated, and all 3 CI matrix legs green on GitHub Actions.

## STOP conditions

- Live Cloudrity WAF smoke test blocks `AuthHeaderProfile::Native` with HTTP 403/challenge — stop and evaluate promoting `Browser` profile headers or capturing exact missing header before cutting `v2.0.0`.
- Windows upgrade test leaves orphaned `{app}\_internal` or fails to read Python's Credential Manager `TargetName = "hssk-tools"` entry — stop and fix before releasing.
- `advisor/014-website-redesign` is merged with Polar pricing/checkout copy still active — stop and patch `docs/index.html` immediately.
