# Plan 035: Harden CI Workflows, Dependabot, Security Auditing, `rusqlite` & Chrono Cleanup

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat dfa8b47..HEAD -- .github/workflows/build.yml .github/PULL_REQUEST_TEMPLATE.md .github/ISSUE_TEMPLATE/bug_report.yml .github/dependabot.yml deny.toml Cargo.toml Cargo.lock crates/nexa-gui/Cargo.toml crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P2
- **Effort**: M
- **Risk**: LOW–MED
- **Depends on**: [plans/034-cli-and-gui-verification-depth.md](034-cli-and-gui-verification-depth.md) (recommended so CI Linux tests include the new CLI E2E suite, though steps are otherwise independent)
- **Category**: dx
- **Planned at**: commit `dfa8b47`, 2026-12-07

## Why this matters

1. `.github/workflows/build.yml` never runs on `push: branches: [main]`, runs no `cargo test` in the fast Linux `lint` job, omits the shell-isolation guard and dependency advisory/license auditing, and compiles full `--release` installers (`inno setup`, `create-dmg`) on every PR even though PR artifacts are discarded (`:165-173`).
2. `.github/PULL_REQUEST_TEMPLATE.md` and `.github/ISSUE_TEMPLATE/bug_report.yml` still instruct contributors to run retired Python v1 commands (`pytest -q`, `ruff`, `mypy`, `.venv/bin/hssk-gui`), and `.github/dependabot.yml` does not exist.
3. `rusqlite` is pinned to `0.32` in `Cargo.toml:43` (missing newer SQLite security/bugfix releases), while `crates/nexa-gui/Cargo.toml:14` pulls in `chrono` solely for one `chrono::Local::now().format("%H:%M:%S")` call in `batch_workspace.rs:1137` even though `jiff` (`1.0`) is already a direct dependency of `nexa-gui`.

## Current state

- `.github/workflows/build.yml`:
  - `on:` (`:3-17`) only lists `push.tags: ["v*"]`, `workflow_dispatch`, and `pull_request` (no `push.branches: [main]`, no weekly schedule).
  - `lint` (`:20-36`, `ubuntu-latest`) runs only `cargo fmt --all -- --check` and `cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings`.
  - `build` (`:38-173`) runs full `cargo build --release` + `ISCC.exe` / `make_app.sh` / `make_dmg.sh` even on `pull_request`, despite `upload-artifact` only running on tags / `workflow_dispatch`.
- `.github/PULL_REQUEST_TEMPLATE.md:18-25` and `.github/ISSUE_TEMPLATE/bug_report.yml:30-42` reference `pytest`, `ruff`, `mypy`, `src/hssk/`, `1.3.7`, `.venv/bin/hssk-gui`.
- `Cargo.toml:43`: `rusqlite = { version = "0.32", features = ["bundled"] }`.
- `crates/nexa-gui/Cargo.toml:14`: `chrono.workspace = true`, used only once at `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:1137` (`chrono::Local::now().format("%H:%M:%S").to_string()`). Note: `zeroize.workspace = true` (`Cargo.toml:27`) IS actively used in 4 GUI files — do NOT remove `zeroize`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Linux CI subset | `cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings && cargo test --workspace --exclude nexa-gui --locked` | all pass |
| Full lint & tests | `cargo clippy --workspace --locked --all-targets -- -D warnings && NO_PROXY=127.0.0.1,localhost cargo test --workspace --locked` | all pass, 0 warnings |
| Packaging script syntax | `bash -n packaging/macos/make_app.sh && bash -n packaging/make_dmg.sh` | exit 0 |
| Security audit (if installed) | `cargo deny check` or `cargo audit` | 0 advisories / violations |

## Scope

**In scope**:
- `.github/workflows/build.yml`
- `.github/PULL_REQUEST_TEMPLATE.md`
- `.github/ISSUE_TEMPLATE/bug_report.yml`
- `.github/dependabot.yml` (create)
- `deny.toml` (create)
- `Cargo.toml`
- `Cargo.lock`
- `crates/nexa-gui/Cargo.toml`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`

**Out of scope**:
- Adding `cargo clippy` to Rosetta `macos-intel` (explicitly rejected in `plans/README.md:209`).
- `docs/index.html` refresh or macOS/Windows code-signing certificates.
- Removing `zeroize` from `crates/nexa-gui/Cargo.toml` (used in `batch_workspace.rs`, `controllers/batch_job.rs`, `controllers/session.rs`, `login_view.rs`), or removing `chrono` from workspace crates that still use it heavily (`nexa-tabular`, `nexa-tool-hssk`).

## Git workflow

- Branch: `advisor/035-ci-hardening-and-dependency-security-audit`
- Commit message style: `ci,deps: harden GitHub workflow, add cargo-deny/dependabot, bump rusqlite`
- Do NOT push or open a PR unless instructed.

## Steps

### Step 1: Upgrade `rusqlite` & remove redundant `chrono` usage in `nexa-gui`

1. Update `Cargo.toml:43` (`rusqlite = { version = "0.32", features = ["bundled"] }`) to the latest compatible `0.3x` version available from crates.io (e.g. `0.35`–`0.39` — run `cargo update -p rusqlite` after setting the target minor version, check compilation against `crates/nexa-platform/src/storage/sqlite.rs` for any minor API changes like `Error`/column types).
2. In `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:1137`:
   - Replace `chrono::Local::now().format("%H:%M:%S").to_string()` with `jiff::Zoned::now().strftime("%H:%M:%S").to_string()` (or import `jiff::Zoned`, checking `module_config_panel.rs:208` for repo `jiff` usage style).
3. Remove `chrono.workspace = true` from `crates/nexa-gui/Cargo.toml:14`.

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && NO_PROXY=127.0.0.1,localhost cargo test --workspace --locked` → all pass, 0 warnings.

### Step 2: Add `deny.toml` and `.github/dependabot.yml`

1. Create `deny.toml` configured for `cargo-deny`:
   - `[advisories]` section denying vulnerabilities (`yanked = "warn"` / `"deny"` as standard in `cargo-deny` v2 format).
   - `[licenses]` allowlist covering standard permissive/OSS licenses actually present in `Cargo.lock` (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `MPL-2.0`, `Unicode-3.0`, `Zlib`, `CC0-1.0`, `CDLA-Permissive-2.0`, `OpenSSL`, `BSL-1.0`, etc. — verify against `cargo metadata --format-version 1 --locked` if `cargo-deny` is not installed locally so `deny.toml` won't reject transitive dependencies like `ring`/`webpki`/`unicode-*`!).
   - `[sources]` restricting to `https://github.com/rust-lang/crates.io-index` + allowing known `git` deps only if present in `Cargo.lock` (check `Cargo.lock` first).
2. Create `.github/dependabot.yml`:
   - Weekly schedule for `package-ecosystem: "cargo"` (directory `/`) and `"github-actions"` (directory `/`), grouping minor/patch updates sensibly.

### Step 3: Update GitHub PR/Issue templates and harden `.github/workflows/build.yml`

1. Update `.github/PULL_REQUEST_TEMPLATE.md` to reference Nexa `v2` Rust commands (`cargo fmt --all -- --check`, `cargo clippy --workspace --locked --all-targets -- -D warnings`, `cargo test --workspace --locked`, shell-isolation rule `crates/nexa-gui/src/shell/`, VI/EN `ALL_TEXT_KEYS`, `tests/golden/vi_messages_golden.json`, no PII/secrets/`mapping*.yaml`).
2. Update `.github/ISSUE_TEMPLATE/bug_report.yml` to reference `Nexa` `2.0.x`, `cargo run -p nexa-gui`, and `nexa` CLI.
3. Update `.github/workflows/build.yml`:
   - Add `push.branches: [main]` (using same path filters or full `main`) and weekly `schedule: - cron: "0 3 * * 1"` for security audit.
   - In `lint` (`ubuntu-latest`):
     - Keep `cargo fmt --all -- --check` and `cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings`.
     - Add shell isolation check (`! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/`).
     - Add bash syntax check (`bash -n packaging/macos/make_app.sh && bash -n packaging/make_dmg.sh`).
     - Add fast non-GUI test step: `cargo test --workspace --exclude nexa-gui --locked` (skip only on pure `schedule` if desired, or always run).
   - Add `security-audit` job (`ubuntu-latest`): SHA-pinned `EmbarkStudios/cargo-deny-action` (or `rustsec/audit-check` — verify exact pinned action SHA and v2 `deny.toml` compatibility).
   - In `build`: keep `cargo clippy` + `cargo test --workspace --locked` on PRs and `main` pushes, and gate `cargo build --release` + `Stage binaries` + `Build installer` / `Bundle .app & build DMG` to `if: ... && (startsWith(github.ref, 'refs/tags/') || github.event_name == 'workflow_dispatch')` so PRs get full compilation/test signal in half the runner minutes.

**Verify**: Run local CI equivalents (`cargo fmt --all -- --check && cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings && cargo test --workspace --exclude nexa-gui --locked && bash -n packaging/macos/make_app.sh && bash -n packaging/make_dmg.sh`) and full `NO_PROXY=127.0.0.1,localhost cargo test --workspace --locked`; also check YAML validity (e.g. `python3 -c 'import yaml; yaml.safe_load(open(".github/workflows/build.yml"))'` if `pyyaml` is available).

## Test plan

- Full `cargo test --workspace --locked` passes after `rusqlite` upgrade (especially `nexa-platform` `storage_tests`).
- `cargo test -p nexa-gui --locked` passes after replacing `chrono` with `jiff` at `batch_workspace.rs:1137`.
- `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0 with zero warnings.
- YAML files parse cleanly and `deny.toml` license list covers every crate in `Cargo.lock`.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `NO_PROXY=127.0.0.1,localhost cargo test --workspace --locked` exits 0
- [ ] `crates/nexa-gui/Cargo.toml` no longer depends on `chrono`
- [ ] `.github/workflows/build.yml` runs on `push: [main]`, runs shell isolation + non-GUI tests in `lint`, audits dependencies, and gates release/installer steps to tags/`workflow_dispatch`
- [ ] `.github/PULL_REQUEST_TEMPLATE.md` and `bug_report.yml` contain zero Python/`pytest`/`ruff` references
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:
- Upgrading `rusqlite` pulls in incompatible SQLite C compilation flags or breaks `storage_tests` in a non-trivial way.
- Network access is blocked and `cargo update -p rusqlite` cannot resolve/download the newer `rusqlite` crate (note: if running inside an offline sandbox, report that `rusqlite` update requires crates.io access instead of fabricating `Cargo.lock`).
- Any verification fails twice.

## Maintenance notes

- Note: Step 1 (`batch_workspace.rs:1137`) has no line conflict with Plans `030`, `031`, or `033`, which touch different methods in `batch_workspace.rs`.
- Reviewer focus: Verify all third-party GitHub Actions added to `.github/workflows/build.yml` use full 40-char commit SHAs (matching `softprops/action-gh-release@718ea10b...`), and verify `deny.toml` matches `cargo-deny` schema without false-failing on `Cargo.lock` licenses.
