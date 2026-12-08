# Plan 034: Deepen CLI E2E, GUI Controller, Shell Isolation, and Loopback Proxy-Safe Verification

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat dfa8b47..HEAD -- crates/nexa-platform/src/http.rs crates/nexa-platform/src/api/client.rs crates/nexa-platform/src/updater.rs crates/nexa-tool-hssk/src/auth/login.rs crates/nexa-tool-hssk/src/auth/profile.rs crates/nexa-cli/tests/cli_e2e_tests.rs crates/nexa-gui/tests/shell_isolation_tests.rs crates/nexa-gui/src/shell/controllers/updater.rs crates/nexa-gui/src/shell/controllers/history.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P2
- **Effort**: M
- **Risk**: LOW
- **Depends on**: [plans/032-desktop-app-update-experience.md](032-desktop-app-update-experience.md), [plans/033-gui-controllers-and-state-consistency.md](033-gui-controllers-and-state-consistency.md)
- **Category**: tests
- **Planned at**: commit `dfa8b47`, 2026-12-07

## Why this matters

Several high-value verification gaps leave regressions detectable only manually:
1. `crates/nexa-cli/` has **zero** `tests/*.rs` subprocess tests exercising the compiled `nexa` binary (flag conflicts, legacy command rejection, exit codes, TTY/non-TTY prompts, disabled-tool execution guard, and `nexa.db` persistence across invocations).
2. `crates/nexa-gui/src/shell/controllers/` (`updater.rs` and `history.rs`) have **zero** inline unit tests covering generation-ID discarding, `TryRecvError::Disconnected`, dismiss state, or `clear_error`.
3. `crates/nexa-gui/src/shell/` isolation against `nexa_tool_hssk` / `hososuckhoe` relies on ad-hoc `grep` rather than an always-run `cargo test` test.
4. `Cargo.toml:40` enables `reqwest` `"system-proxy"`, and neither `build_http_client` (`http.rs:127`) nor `updater.rs` bypasses proxies for loopback `127.0.0.1` / `localhost` / `::1` — causing `wiremock` integration tests (`MockServer::start`) to fail whenever `HTTP_PROXY` is set in the developer/agent environment without `NO_PROXY=127.0.0.1,localhost`.

## Current state

- `crates/nexa-platform/src/http.rs:127-146`: `build_http_client(default_headers, connect_timeout_secs, read_timeout_secs)` constructs `Client::builder().redirect(Policy::none())...` without inspecting target URL or disabling proxy for loopback hosts.
- `crates/nexa-platform/src/updater.rs:240-244, 370-379`: builds `Client::builder()` directly; `is_loopback_http` already exists at `:283-289`.
- `crates/nexa-platform/src/api/client.rs:127`, `crates/nexa-tool-hssk/src/auth/login.rs:127`, `crates/nexa-tool-hssk/src/auth/profile.rs:181`: construct `reqwest::Client` via `build_http_client(...)`.
- `crates/nexa-cli/` has no `tests/` directory (`crates/nexa-cli/tests/cli_e2e_tests.rs` does not exist).
- `crates/nexa-gui/` has no `tests/` directory, and neither `crates/nexa-gui/src/shell/controllers/updater.rs` nor `history.rs` has `#[cfg(test)] mod tests`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Platform proxy tests | `HTTP_PROXY=http://127.0.0.1:1 cargo test -p nexa-platform --locked` | loopback tests still pass |
| CLI binary E2E | `cargo test -p nexa-cli --test cli_e2e_tests --locked` | all pass |
| GUI tests + isolation | `cargo test -p nexa-gui --locked` | all pass |
| Full workspace tests | `cargo test --workspace --locked` | all pass (even without `NO_PROXY` override) |
| Full lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |

## Scope

**In scope**:
- `crates/nexa-platform/src/http.rs`
- `crates/nexa-platform/src/api/client.rs`
- `crates/nexa-platform/src/updater.rs`
- `crates/nexa-tool-hssk/src/auth/login.rs`
- `crates/nexa-tool-hssk/src/auth/profile.rs`
- `crates/nexa-cli/tests/cli_e2e_tests.rs` (create)
- `crates/nexa-gui/tests/shell_isolation_tests.rs` (create)
- `crates/nexa-gui/src/shell/controllers/updater.rs`
- `crates/nexa-gui/src/shell/controllers/history.rs`

**Out of scope**:
- Changing HTTP proxy behavior for non-loopback production URLs (`hososuckhoe.com.vn` and `github.com` must continue honoring system proxy!).
- Live network tests against `hososuckhoe.com.vn` or `github.com`.
- Headless GPUI window-rendering harness tests (controllers and pure state transitions are tested directly without requiring a display server on Linux CI).

## Git workflow

- Branch: `advisor/034-cli-and-gui-verification-depth`
- Commit message style: `test(cli,gui,platform): add CLI E2E, shell isolation, controller tests, and loopback proxy bypass`
- Do NOT push or open a PR unless instructed.

## Steps

### Step 1: Bypass HTTP/HTTPS proxy strictly for loopback URLs (`http.rs`, `client.rs`, `updater.rs`, `login.rs`, `profile.rs`)

1. In `crates/nexa-platform/src/http.rs`:
   - Add helper `pub fn is_loopback_base_url(url_str: &str) -> bool` checking `reqwest::Url::parse(url_str)` host against `"127.0.0.1" | "localhost" | "::1" | "[::1]"` (using `IpAddr::is_loopback` when IPv4/IPv6).
   - Add `pub fn build_http_client_for_url(target_url: Option<&str>, default_headers: Option<HeaderMap>, connect_timeout_secs: f64, read_timeout_secs: f64) -> Result<Client, reqwest::Error>`:
     - Preserve existing `build_http_client(...)` signature delegating to `build_http_client_for_url(None, ...)`.
     - When `target_url.is_some_and(is_loopback_base_url)`, call `builder = builder.no_proxy();` so local `wiremock` servers never route through `HTTP_PROXY` / OS proxy settings, while **every non-loopback URL continues honoring system proxy**.
2. Wire `target_url` into:
   - `ThrottledApiClient::new` (`crates/nexa-platform/src/api/client.rs:127`): pass `Some(base_url.as_ref())`.
   - `fetch_release_info` & `download_asset` (`crates/nexa-platform/src/updater.rs:240-244, 370-379`): apply `.no_proxy()` when `url` / `parsed_url` is loopback (`is_loopback_http`).
   - `HsskAuthClient::new` (`crates/nexa-tool-hssk/src/auth/login.rs:127`): pass `Some(&base_url)`.
   - `fetch_profile` (`crates/nexa-tool-hssk/src/auth/profile.rs:181`): pass `Some(&base)`.

**Verify**: `cargo test --workspace --locked` (without setting `NO_PROXY`) → all tests including all 6 `wiremock` suites pass.

### Step 2: Create real `nexa` CLI binary E2E suite (`crates/nexa-cli/tests/cli_e2e_tests.rs`)

Write subprocess tests invoking `std::process::Command::new(env!("CARGO_BIN_EXE_nexa"))` with isolated temp `NEXA_DATA_DIR`, `NEXA_CONFIG_DIR`, `NEXA_SECRETS_DIR`, and `NO_PROXY=127.0.0.1,localhost`:
1. Top-level `--help` exits 0 and legacy flat command `nexa run` exits non-zero.
2. `nexa tools list` / `nexa tools info hssk` / `nexa tools disable hssk` → invoking `nexa hssk modules` while disabled fails non-zero with `"nexa tools enable hssk"` hint → `nexa tools enable hssk` restores execution.
3. Offline `nexa hssk template -o <path>` → `nexa hssk validate -i <path>` → `nexa hssk autofill -i <path> -o <out>` completes end-to-end across separate binary processes and records/reads SQLite in `NEXA_DATA_DIR/nexa.db`.
4. `nexa hssk run --commit` & `nexa hssk run --reset-ledger` without `--yes` on non-TTY piped stdin refuse cleanly without wiping or committing.
5. `nexa hssk pending list` (post-Plan `030` if landed, or `nexa history` cross-process output check; check `HsskCommand` before asserting `pending` if executed independently).

**Verify**: `cargo test -p nexa-cli --test cli_e2e_tests --locked` → all pass.

### Step 3: Add automated shell isolation test (`crates/nexa-gui/tests/shell_isolation_tests.rs`)

- Recursively walk `concat!(env!("CARGO_MANIFEST_DIR"), "/src/shell")` reading every `.rs` file.
- Fail the test with exact file path and line number if any file under `src/shell/` contains `nexa_tool_hssk` or `hososuckhoe` (case-insensitive check for `hososuckhoe`).

**Verify**: `cargo test -p nexa-gui --test shell_isolation_tests --locked` → passes.

### Step 4: Add unit tests to `UpdaterController` & `HistoryController`

1. In `crates/nexa-gui/src/shell/controllers/updater.rs` (`#[cfg(test)] mod tests`):
   - Test generation-ID filtering (`check_gen` / `download_gen` mismatch ignores stale results).
   - Test `TryRecvError::Disconnected` handling in download transitions produces `DownloadFailed` cleanly instead of hanging.
   - Test silent startup vs manual check (`UpToDate` / `CheckFailed` stay `Idle` when `!manual` and surface status when `manual`), plus `dismiss_card` vs `ReadyToInstall` behavior (aligned with Plan `032` types).
2. In `crates/nexa-gui/src/shell/controllers/history.rs` (`#[cfg(test)] mod tests`):
   - Test `HistoryFilterState::to_run_filter`, `set_tool_filter` resetting `workflow_id = None`, `refresh_gen` rejecting out-of-order stale results, and `clear_error` clearing `last_error`.
   - Use pure helper methods or in-memory `HistoryService` with `SqliteStore::open_in_memory()` — zero display server needed!

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` → all pass, 0 warnings.

## Test plan

- `crates/nexa-platform`: loopback URL bypasses proxy while non-loopback preserves system proxy.
- `crates/nexa-cli/tests/cli_e2e_tests.rs`: 4+ subprocess E2E tests against `CARGO_BIN_EXE_nexa`.
- `crates/nexa-gui/tests/shell_isolation_tests.rs`: automated check forbidding `nexa_tool_hssk` / `hososuckhoe` in `src/shell/`.
- `crates/nexa-gui/src/shell/controllers/{updater,history}.rs`: unit tests for gen IDs, disconnect handling, `clear_error`, and filter transitions.
- Verification: `cargo test --workspace --locked` passes cleanly without extra env overrides.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` exits 0 (including all 6 `wiremock` suites without requiring `NO_PROXY`)
- [ ] `crates/nexa-cli/tests/cli_e2e_tests.rs` passes
- [ ] `crates/nexa-gui/tests/shell_isolation_tests.rs` passes
- [ ] Both `UpdaterController` and `HistoryController` contain passing `#[cfg(test)]` suites
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:
- Plans `032` or `033` have not landed yet and `controllers/updater.rs` or `controllers/history.rs` lacks the expected `UpdateState` / `refresh_gen` / `clear_error` APIs (either wait for `032`/`033` or STOP).
- `reqwest::ClientBuilder::no_proxy()` signature differs in `reqwest 0.13`.
- Any verification fails twice.

## Maintenance notes

- If Plan `030` has not landed yet when Step 2 runs, avoid testing `nexa hssk pending` in `cli_e2e_tests.rs` (stick to `tools`, `history`, `template`, `validate`, `autofill`, `run` — add `pending` coverage in Plan `030` Step 5).
