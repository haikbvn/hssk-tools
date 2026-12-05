# Plan 017e: Cut Over Workspace, Packaging, CI, `.gitignore`, and Documentation to **Nexa**

> **Executor instructions**: Follow this plan step by step. Run every verification command and confirm the expected result before moving to the next step. If anything in the "STOP conditions" section occurs, stop and report — do not improvise. When done, update the status rows for `017e` and `017` in `plans/README.md` — unless a reviewer dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat b04b468..HEAD -- Cargo.toml .gitignore .github/workflows/build.yml packaging AGENTS.md README.md CONTRIBUTING.md SECURITY.md`
> Confirm Plans `017a`, `017b`, `017c`, and `017d` have all landed cleanly (`nexa-*` crates exist and pass, including CLI `nexa tools` and GUI `ToolManagerView`) and compare the "Current state" below against disk; on mismatch, treat it as a STOP condition.
>
> **Master architecture**: see [017-nexa-multi-tool-platform.md](017-nexa-multi-tool-platform.md).

## Status

- **Priority**: P1 (final cutover & release readiness)
- **Effort**: M
- **Risk**: MED (removes legacy `crates/hssk-*` and updates `.github/workflows/build.yml`, `.gitignore`, macOS/Windows installers, and docs)
- **Depends on**: `plans/017d-tool-management-cli-and-gui.md`
- **Category**: migration / dx / docs
- **Planned at**: commit `b04b468`, 2026-12-05

## Why this matters

Once `017a`–`017d` have proven all 8 `nexa-*` crates, cross-surface Tool Management, and parity tests, keeping duplicate `crates/hssk-*` crates, legacy `config/health-checkup/`, `packaging/hssk_gui.iss`, and v1/HSSK-only CI/docs around doubles compile times and breaks release packaging. Removing the legacy crates, fixing `.gitignore`'s `config/*/mapping.yaml` PII glob for 2-level `config/hssk/health-checkup/`, and updating CI/installers/docs completes the clean cutover to Nexa.

## Decisions already made (do not relitigate)

1. **Clean removal:** Delete `crates/hssk-platform/`, `crates/hssk-schema/`, `crates/hssk-jobs/`, `crates/hssk-modules/`, `crates/hssk-app/`, `crates/hssk-cli/`, `crates/hssk-gui/`, `config/health-checkup/`, and `packaging/hssk_gui.iss`. Keep `tests/golden/vi_messages_golden.json` untouched.
2. **`.gitignore` PII protection (`lines 24–27`):** Update `config/*/mapping.yaml` and `config/*/mapping.update.yaml` to recursive `config/**/mapping.yaml` and `config/**/mapping.update.yaml` (so 2-level `config/hssk/health-checkup/mapping.yaml` is ignored!), and ensure `*.db`, `*.db-wal`, `*.db-shm` are ignored.
3. **Installer & bundle identifiers:**
   - macOS (`Info.plist.in`, `make_app.sh`, `make_dmg.sh`): `CFBundleDisplayName = Nexa`, `CFBundleName = Nexa`, `CFBundleExecutable = nexa-gui`, `CFBundleIdentifier = com.haikbvn.nexa`, bundle `dist/Nexa.app` (copying entire `config/` tree via `cp -R "$REPO_ROOT/config" "$RES_DIR/config"`), DMG `out/Nexa-<ver>-<arch>.dmg` with `--volname "Nexa"`.
   - Windows (`packaging/nexa_gui.iss`): `MyAppName = "Nexa"`, `MyAppPublisher = "Nexa"`, `MyAppExeName = "nexa-gui.exe"`, `OutputBaseFilename = "Nexa-Setup-{#MyAppVersion}"`, `AppId={{8C4E9A21-5F3B-4D72-A19E-3E6B0C4F8D12}` (single closing brace `}`), `Source: "..\dist\nexa-gui\*"`, drop obsolete v1 `_internal` / `ms-playwright` `[InstallDelete]` entries.
4. **Full Rust/Nexa rewrite of `CONTRIBUTING.md` & `SECURITY.md`:** Both files still contain stale v1 Python 3.12 / Playwright / `pytest` / `ruff` / `mypy` / `1.3.x` instructions; rewrite them for Rust `1.100.0`, Cargo commands, Nexa's 8-crate boundaries, and `ProviderSecretVault` / `nexa.db`.
5. **Deferred out of scope:** Do **not** modify `docs/index.html`, `media/`, or `packaging/assets/icon.*`.

## Current state

- `Cargo.toml` (`lines 1–15`): currently lists both `crates/hssk-*` and `crates/nexa-*`.
- `.gitignore` (`lines 18–27`): `config/*/mapping.yaml` and `config/*/mapping.update.yaml` (single `*` misses `config/hssk/health-checkup/mapping.yaml`), missing `*.db-wal` / `*.db-shm`.
- `.github/workflows/build.yml` (`lines 35–37, 113–128, 168–173`): runs `cargo clippy --workspace --exclude hssk-gui`, stages `dist\hssk-gui\` (`hssk-gui.exe`, `hssk.exe`), invokes `packaging\hssk_gui.iss`, uploads `hssk-gui-${{ matrix.label }}`.
- `packaging/macos/{Info.plist.in, make_app.sh}` & `packaging/make_dmg.sh`: builds `dist/HSSK Tools.app` (`vn.hososuckhoe.hssktools`) and `out/HSSK-Tools-<ver>-<arch>.dmg`, copying only `config/health-checkup/*.yaml`.
- `packaging/hssk_gui.iss` (`lines 1–61`): builds `HSSK-Tools-Setup-<ver>.exe` with `AppId={{B9F46FFD-C84B-48CE-B65B-C19E41A88FAD}` and v1 `_internal` / `ms-playwright` `[InstallDelete]`.
- `CONTRIBUTING.md` (`lines 1–103`) & `SECURITY.md` (`lines 1–74`): stale v1 Python setup/version docs.
- `AGENTS.md` & `README.md`: document v2.0 7-crate `hssk-*` layout and flat `hssk` CLI.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Refresh lockfile offline | `cargo check --workspace --offline` | exit 0, removes deleted `hssk-*` packages from `Cargo.lock` |
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Linux CI lint subset | `cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings` | exit 0 |
| Full workspace lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0 |
| Full test suite | `cargo test --workspace --locked` | exit 0, all tests across all 8 crates pass |
| Release build | `cargo build --release --locked --workspace` | exit 0, produces `target/release/nexa` and `target/release/nexa-gui` |
| macOS bundle smoke check | `bash packaging/macos/make_app.sh` | exit 0, creates signed `dist/Nexa.app` |

## Scope

**In scope** (create, modify, or delete only these paths):
- Delete `crates/hssk-platform/`, `crates/hssk-schema/`, `crates/hssk-jobs/`, `crates/hssk-modules/`, `crates/hssk-app/`, `crates/hssk-cli/`, `crates/hssk-gui/`, `config/health-checkup/`, `packaging/hssk_gui.iss`
- `Cargo.toml` and `Cargo.lock`
- `.gitignore`
- `.github/workflows/build.yml`
- `packaging/macos/Info.plist.in`, `packaging/macos/make_app.sh`, `packaging/make_dmg.sh`, `packaging/nexa_gui.iss` (new)
- `AGENTS.md`, `README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `plans/README.md`

**Out of scope** (do NOT modify):
- Any Rust behavior inside `crates/nexa-*` (except if an external reference in `nexa-*` still pointed to `config/health-checkup/`, which would indicate a `017b` miss — STOP instead)
- `tests/golden/vi_messages_golden.json`, `docs/`, `media/`, `packaging/assets/`

## Git workflow

- Branch: `advisor/017e-cutover-packaging-ci-and-docs`
- Conventional commits (e.g. `chore(cutover): remove legacy hssk crates and update packaging, CI, and docs for Nexa`).
- Do **not** push or open a PR unless instructed.

## Steps

### Step 1: Retire legacy `crates/hssk-*` and `config/health-checkup/`
1. Remove `crates/hssk-platform/`, `crates/hssk-schema/`, `crates/hssk-jobs/`, `crates/hssk-modules/`, `crates/hssk-app/`, `crates/hssk-cli/`, `crates/hssk-gui/`, and `config/health-checkup/`.
2. Update `Cargo.toml` `[workspace].members` to list strictly the 8 `crates/nexa-*` crates.
3. Run `cargo check --workspace --offline` to prune `hssk-*` entries from `Cargo.lock`.

**Verify**: `cargo check --workspace --offline && cargo test --workspace --locked` → exit 0, all 8 `nexa-*` crates build and pass tests with zero `hssk-*` crates left.

### Step 2: Update `.gitignore`, CI workflow, and macOS / Windows packaging
1. Update `.gitignore`: replace `config/*/mapping.yaml` & `config/*/mapping.update.yaml` with `config/**/mapping.yaml` & `config/**/mapping.update.yaml`, and ignore `*.db`, `*.db-wal`, `*.db-shm`. Verify with `git check-ignore -v config/hssk/health-checkup/mapping.yaml`.
2. Update `.github/workflows/build.yml`:
   - `lint` job: `cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings`.
   - `windows` build: stage `target\release\nexa-gui.exe` and `target\release\nexa.exe` into `dist\nexa-gui\`, invoke `packaging\nexa_gui.iss`.
   - `upload-artifact`: `name: nexa-gui-${{ matrix.label }}`.
3. Update `packaging/macos/Info.plist.in` (`Nexa`, `nexa-gui`, `com.haikbvn.nexa`), `packaging/macos/make_app.sh` (`dist/Nexa.app`, `nexa-gui` + `nexa`, `cp -R "$REPO_ROOT/config" "$RES_DIR/config"`, `lipo -archs` check on `nexa-gui` & `nexa`), and `packaging/make_dmg.sh` (`out/Nexa-${VERSION}-${ARCH}.dmg`, `--volname "Nexa"`).
4. Delete `packaging/hssk_gui.iss` and create `packaging/nexa_gui.iss` (`MyAppName = "Nexa"`, `MyAppPublisher = "Nexa"`, `MyAppExeName = "nexa-gui.exe"`, `OutputBaseFilename = "Nexa-Setup-{#MyAppVersion}"`, `AppId={{8C4E9A21-5F3B-4D72-A19E-3E6B0C4F8D12}`, `Source: "..\dist\nexa-gui\*"`, no `_internal`/`ms-playwright` delete rules).

**Verify**: `git check-ignore -v config/hssk/health-checkup/mapping.yaml && cargo build --release --locked --workspace && bash packaging/macos/make_app.sh` → exit 0, `dist/Nexa.app` assembled and ad-hoc signed, `config/hssk/health-checkup/mapping.yaml` reported as ignored.

### Step 3: Update repository documentation and run final verification gate
1. Rewrite `AGENTS.md` and `README.md` for **Nexa** (8-crate workspace, `nexa.db` including `tool_preferences`, `NEXA_*` / `NEXA_HSSK_*` env vars, `nexa tools [list|info|enable|disable|pin|reset]` + disabled-tool guard, `nexa history`, `nexa hssk <action>` CLI, workspace-first GPUI shell + **Manage Tools** view via `Cmd+Shift+X` / `Ctrl+Shift+X`, and guide for adding offline or portal tools).
2. Rewrite `CONTRIBUTING.md` and `SECURITY.md` for Rust `1.100.0` / Cargo / Nexa `2.0.0` (removing all obsolete Python 3.12 / Playwright / `pytest` / `ruff` / `mypy` / `1.3.x` references).
3. Update `plans/README.md` marking `017e` `DONE` and `017` `DONE`.
4. Run the full verification gate (see **Done criteria**).

**Verify**: Run every command in **Done criteria** → all exit 0.

## Test plan

- Full workspace test verification (`cargo test --workspace --locked`) after all legacy deletions and manifest edits.
- CLI offline smoke execution (`nexa --help`, `nexa tools`, `nexa tools info hssk`, `nexa history`, `nexa hssk --help`, `nexa hssk modules`) plus isolated `NEXA_DATA_DIR` enable/disable toggle round-trip (`nexa tools disable hssk` causes `nexa hssk modules` to fail with non-zero exit; `nexa tools enable hssk` restores exit 0).
- Packaging smoke check (`bash packaging/macos/make_app.sh`) verifying `dist/Nexa.app/Contents/MacOS/{nexa-gui,nexa}` and `dist/Nexa.app/Contents/Resources/config/hssk/health-checkup/`.
- `.gitignore` verification (`git check-ignore -v config/hssk/health-checkup/mapping.yaml`).

## Done criteria

- [ ] Legacy directories (`crates/hssk-*`, `config/health-checkup/`, `packaging/hssk_gui.iss`) are deleted.
- [ ] `cargo fmt --all -- --check` exits 0.
- [ ] `cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings` exits 0.
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0.
- [ ] `cargo test --workspace --locked` exits 0 (all tests pass across all 8 crates).
- [ ] `cargo build --release --locked --workspace` exits 0.
- [ ] `cargo run -p nexa-cli -- --help && cargo run -p nexa-cli -- tools && cargo run -p nexa-cli -- tools info hssk && cargo run -p nexa-cli -- history && cargo run -p nexa-cli -- hssk --help && cargo run -p nexa-cli -- hssk modules` exits 0.
- [ ] Temp `NEXA_DATA_DIR` CLI tool toggle smoke check (`nexa tools disable hssk` blocks `nexa hssk modules`; `nexa tools enable hssk` restores exit 0) passes.
- [ ] `! grep -rn "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` exits 0.
- [ ] `! grep -rn "hssk_platform\|hssk_app\|hssk_modules\|hssk_schema\|hssk_jobs" crates/` exits 0.
- [ ] `git check-ignore -v config/hssk/health-checkup/mapping.yaml` exits 0.
- [ ] `bash packaging/macos/make_app.sh` exits 0 and bundles `dist/Nexa.app` with `nexa-gui` and `nexa`.
- [ ] `plans/README.md` status rows for `017e` and `017` updated to `DONE`.

## STOP conditions

Stop and report back (do not improvise) if:
- Removing `config/health-checkup/` breaks any `nexa-*` compile or test (indicates a missed path update in `017b`).
- `cargo clippy` or `cargo test --workspace --locked` fails twice after a reasonable fix attempt.
- `plutil -lint` or `lipo -archs` fails inside `packaging/macos/make_app.sh`.

## Maintenance notes

- **Manual Post-Build Desktop Checklist (for maintainer before tagging `v2.0.0`):**
  1. Launch `cargo run -p nexa-gui` with clean `NEXA_DATA_DIR` / `NEXA_CONFIG_DIR`: verify Nexa Terms leads directly into `WorkspaceShellView`, and verify `Nexa` branding, VI ↔ EN live switch, Light/Dark/System themes, and UI zoom.
  2. Open **Manage Tools** (`Cmd+Shift+X` / `Ctrl+Shift+X` or `NavRail`): toggle **HSSK** off (verify active HSSK tab closes, Back `<` skips it, `NavRail` hides it, **Manage Tools** stays active), toggle back on, **Pin** it (verify **`Pinned` / `Đã ghim`** section appears at the top of `NavRail`), test **Sign In…** inside Inspector, and test **Clear Cache** + Cancel-focused **Reset Preferences…** dialog.
  3. In HSSK (*Kết quả khám sức khỏe*): verify offline **Template…** and **Validate** work while signed out; click **Sign In** and verify modal `HsskLoginDialog` preserves open tabs/files and cancels cleanly with Escape; run **Dry-run** and verify Run History records `hssk` / `health-checkup` with working **Open failed rows** & **Load failed rows**; verify unticking Dry-run displays the red PRODUCTION banner + Cancel-focused confirmation modal.
  4. Switch to **History**, **Settings**, and **Guide** and confirm HSSK-only status-bar items disappear.
  5. On Windows CI/runner, verify `ISCC.exe` compiles `packaging/nexa_gui.iss` into `out/Nexa-Setup-<ver>.exe` cleanly.
