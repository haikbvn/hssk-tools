# Plan 023: Isolate Windows Credential Manager targets, preserve newest account token on fallback, and harden sign-out/profile-refresh races

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `023`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 461e4c2..HEAD -- crates/nexa-platform/src/secrets.rs crates/nexa-tool-hssk/src/services/session.rs crates/nexa-tool-hssk/src/tool.rs crates/nexa-gui/src/tools/hssk/controllers/session.rs crates/nexa-gui/src/tools/hssk/mod.rs crates/nexa-platform/tests/platform_contracts_tests.rs crates/nexa-tool-hssk/tests/auth_tests.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1 (Release-Blocking — P0)
- **Effort**: M
- **Risk**: MED
- **Depends on**: none
- **Category**: security / bug
- **Planned at**: commit `461e4c2`, 2026-12-06

## Why this matters

Four credential and session integrity defects affect multi-provider storage, account switching, and sign-out:

1. **Windows Credential Manager target collision**: `OsKeyringStore` (`crates/nexa-platform/src/secrets.rs:263-265, 299-302, 315-319`) passes `HashMap::from([("target", service)])`, hardcoding Windows Credential Manager `TargetName = "nexa"` regardless of `user` (`"{provider_id}:{key}"`). Saving a second provider's or second key's secret overwrites HSSK's token, leaks credentials across tools, and deletes another tool's session.
2. **Token/profile split-brain on fallback write**: In `ProviderSecretVault::save_json_secret` (`secrets.rs:438-458`), if the keyring write fails transiently during an account switch, the new token goes to `<secrets_dir>/<provider_id>/<key>.json` while the previous account's token stays in the OS keyring and `profile.json` updates to the new account. On the next `load_json_secret` (`secrets.rs:466-475`), a succeeding keyring read returns the **stale** Account A token and **deletes** the newer Account B fallback file.
3. **Broken logout on fallback-only hosts vs silent GUI sign-out failure**: `ProviderSecretVault::clear_secret` (`secrets.rs:500-518`) returns `Err(AuthError::PersistenceFailed)` on any keyring error even on systems where the OS keyring is unavailable and the fallback file was deleted, causing `logout()` / `clear_session()` to abort before deleting `profile.json`. Conversely, in GUI `HsskSessionController::sign_out` (`session.rs:337-343`), any `logout()` error is logged and ignored while emitting `SessionEvent::SignedOut`, letting a surviving persisted token authenticate the next launch.
4. **Unchecked `refresh_profile` race**: `HsskSessionController::refresh_profile` (`session.rs:300-334`) lacks the `attempt_id` guard used by `initiate_signin`/`resend_signin`/`verify_otp`, allowing an in-flight profile response from Account A to overwrite Account B's facility profile or clear `busy` mid-OTP.

## Current state

- `crates/nexa-platform/src/secrets.rs:261-322` (`OsKeyringStore` Windows `get_secret`, `set_secret`, `delete_secret`):
  ```rust
        #[cfg(target_os = "windows")]
        let entry = {
            let mods = HashMap::from([("target", service)]);
            keyring_core::Entry::new_with_modifiers(service, user, &mods)
                .map_err(|e| e.to_string())?
        };
  ```
- `crates/nexa-platform/src/secrets.rs:464-519` (`load_json_secret` and `clear_secret`):
  ```rust
        match self.store.get_secret(KR_SERVICE, &kr_user) {
            Ok(Some(raw)) => {
                if let Ok(parsed) = serde_json::from_str::<T>(&raw) {
                    if let Ok(file_path) = self.item_file_path(key)
                        && file_path.exists()
                    {
                        let _ = fs::remove_file(&file_path);
                    }
                    return Some(parsed);
                }
            }
  ```
  ```rust
        match (kr_res, file_res) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(e1), Err(e2)) => Err(AuthError::PersistenceFailed {
                detail: format!("keyring: {e1}; file: {e2}"),
            }),
            (Err(e), Ok(())) | (Ok(()), Err(e)) => Err(AuthError::PersistenceFailed { detail: e }),
        }
  ```
- `crates/nexa-tool-hssk/src/services/session.rs:280-290` & `crates/nexa-tool-hssk/src/tool.rs:190-198` — call `vault.clear_secret(HSSK_TOKEN_SECRET_KEY)?;` before `vault.clear_metadata(HSSK_PROFILE_METADATA_KEY)?;`.
- `crates/nexa-gui/src/tools/hssk/controllers/session.rs:300-343`:
  ```rust
    pub fn refresh_profile(&mut self, cx: &mut Context<Self>) {
        let Some(token_str) = self.token().map(|t| t.token.clone()) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        // ... spawns svc.refresh_profile(&token_str) without attempt_id
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.clear_ephemeral_secrets();
        if let Err(err) = self.service.logout() {
            tracing::warn!(error = %err, "failed to clear session on sign-out");
        }
        self.mark_signed_out(cx);
    }
  ```
- **Repo conventions & security invariants**:
  - Never log or persist raw secret values; `Credentials`/`OtpCode` implement `Zeroize`.
  - Secrets never enter `nexa.db` or `ui-settings.json`.
  - Keep all shell isolation intact (`crates/nexa-gui/src/shell/` must never import `nexa_tool_hssk`).

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Platform tests | `cargo test -p nexa-platform --test platform_contracts_tests --locked` | all pass |
| HSSK auth tests | `cargo test -p nexa-tool-hssk --test auth_tests --locked` | all pass |
| GUI tests | `cargo test -p nexa-gui --locked` | all pass |
| Full lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |
| Full test suite | `cargo test --workspace --locked` | exit 0, all pass |
| Shell isolation | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-platform/src/secrets.rs`
- `crates/nexa-tool-hssk/src/services/session.rs`
- `crates/nexa-tool-hssk/src/tool.rs`
- `crates/nexa-gui/src/tools/hssk/controllers/session.rs`
- `crates/nexa-gui/src/tools/hssk/mod.rs` (only handling failed sign-out feedback if needed)
- `crates/nexa-platform/tests/platform_contracts_tests.rs`
- `crates/nexa-tool-hssk/tests/auth_tests.rs`
- `plans/README.md` (status row)

**Out of scope**:
- `crates/nexa-gui/src/shell/*`
- `crates/nexa-platform/src/storage/sqlite.rs`
- `crates/nexa-tool-hssk/src/auth/login.rs` (HTTPS validation is in Plan `026`)

## Git workflow

- Branch: `advisor/023-secret-vault-isolation-freshness-and-signout`
- Commit style: Conventional Commits, e.g. `fix(platform,hssk,gui): isolate Windows keyring targets and preserve newest vault secrets`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Isolate Windows Credential Manager targets by `(service, user)` (`secrets.rs:257-340`)

In `crates/nexa-platform/src/secrets.rs`:
1. In `OsKeyringStore::set_secret` on Windows (`#[cfg(target_os = "windows")]`): write using `keyring_core::Entry::new(service, user)` (no `"target"` modifier — `windows-native-keyring-store` keys this as `"{user}.{service}"`, e.g. `"hssk:token.nexa"`).
2. In `OsKeyringStore::get_secret` on Windows: read `keyring_core::Entry::new(service, user)` FIRST. Only if that returns `NoEntry` AND `user == "hssk:token"`, probe the legacy `("target", service)` (`"nexa"`) and `("target", "{user}@{service}")` entries; if found, return it and migrate-on-read in `ProviderSecretVault` / `set_secret` + delete legacy target.
3. In `OsKeyringStore::delete_secret` on Windows: always delete `keyring_core::Entry::new(service, user)`, and delete the legacy `"nexa"` / `"{user}@{service}"` targets ONLY when `user == "hssk:token"`.

**Verify**: `cargo check -p nexa-platform --locked` → exit 0.

### Step 2: Preserve newest secret across keyring and fallback file (`secrets.rs:423-497`)

In `crates/nexa-platform/src/secrets.rs`:
1. Introduce a private envelope wrapper `SecretEnvelope<T> { _nexa_vault_v: u8, saved_at_ms: u128, data: T }` (plus a monotonic process-local/timestamp helper so back-to-back saves in tests always get strictly increasing `saved_at_ms`). On deserialize, accept either `SecretEnvelope<T>` or legacy bare `T` (treating legacy bare entries from keyring as `saved_at_ms = 0`, and legacy bare fallback files as file mtime ms or `1` when comparing against bare keyring `0` if mtime unavailable).
2. In `save_json_secret`:
   - Serialize wrapped `SecretEnvelope`.
   - If `self.store.set_secret` succeeds, remove any fallback file as today.
   - If `self.store.set_secret` fails, write the fallback file atomically (`0o600`) AND best-effort call `let _ = self.store.delete_secret(KR_SERVICE, &kr_user);` so a stale keyring entry is less likely to linger.
3. In `load_json_secret`:
   - Read BOTH the keyring entry (if any) AND the fallback file (if any).
   - Pick whichever has the higher `saved_at_ms` (breaking ties in favor of the fallback file if keyring `saved_at_ms == 0`).
   - Reconcile cleanly: if fallback file is newer and `self.store.set_secret` succeeds with the serialized envelope, delete the fallback file; if keyring is newer (or sole copy), delete any older fallback file. Never delete a newer fallback file in favor of an older keyring entry!

**Verify**: `cargo test -p nexa-platform --test platform_contracts_tests --locked` → all pass.

### Step 3: Fix `clear_secret` fallback-host error handling and ensure `logout()`/`clear_session()` always clear `profile.json`

In `crates/nexa-platform/src/secrets.rs`, `crates/nexa-tool-hssk/src/services/session.rs`, and `crates/nexa-tool-hssk/src/tool.rs`:
1. In `ProviderSecretVault::clear_secret` (`secrets.rs:500-519`):
   - Check whether the fallback file existed (`existed = path.exists()`) before attempting `fs::remove_file(&path)`.
   - If `file_res` is `Err(e)` -> return `Err(AuthError::PersistenceFailed { detail: e })`.
   - If `kr_res` is `Err(e)` and `file_res` is `Ok(())`: probe `self.store.get_secret(KR_SERVICE, &kr_user)`. If `get_secret` returns `Ok(Some(_))` (secret actually survived in keyring!), return `Err(AuthError::PersistenceFailed { ... })`; if `get_secret` returns `Ok(None)` or `Err(_)` (keyring unavailable on a fallback-file host) AND `existed` (fallback file was just deleted), log a `tracing::warn!` and return `Ok(())`! Wait: what if neither keyring nor file had anything, AND keyring is completely broken (`get_secret` errors)? Check existing tests in `platform_contracts_tests.rs` — if keyring is unavailable and no file existed either, check whether returning `Ok(())` or `Err` is tested. In general, if `get_secret` returns `Err` (no working keyring) and no fallback file remains on disk, no secret remains readable on fallback-only hosts; if `get_secret` returns `Ok(Some(_))`, ALWAYS return `Err`.
2. In `HsskSessionService::logout` (`services/session.rs:282-287`) and `HsskTool::clear_session` (`tool.rs:192-197`): attempt BOTH `clear_secret` AND `clear_metadata` regardless of whether the first fails, returning the first error (or combined error) only after both have run.

**Verify**: `cargo test -p nexa-tool-hssk --test auth_tests --locked` → all pass.

### Step 4: Guard `refresh_profile` with `attempt_id` and surface `sign_out` failures in GUI (`controllers/session.rs`)

In `crates/nexa-gui/src/tools/hssk/controllers/session.rs`:
1. In `refresh_profile` (`:300-334`):
   - Increment `self.attempt_id = self.attempt_id.wrapping_add(1);` and capture `let req_attempt = self.attempt_id;` and `let expected_token = token_str.clone();`.
   - Extract a small pure helper `apply_refresh_profile_result(&mut self, req_attempt: u64, expected_token: &str, res: Result<ProfileOutcome, AuthError>) -> Option<SessionEvent>`:
     - Return `None` immediately (without touching `self.busy`, `self.state`, or emitting events!) if `self.attempt_id != req_attempt` or `self.token().map(|t| t.token.as_str()) != Some(expected_token)`.
2. In `sign_out` (`:337-343`):
   - Extract a pure helper `apply_sign_out_result(&mut self, res: Result<(), AuthError>) -> SessionEvent`:
     - On `Ok(())`: run `mark_signed_out` logic (`attempt_id += 1`, `busy = false`, `state = Offline`, `last_error = None`, return `SessionEvent::SignedOut`).
     - On `Err(err)`: do NOT transition to `Offline` / emit `SignedOut` as if deletion succeeded if persisted credentials survived! Set `self.last_error = Some(err.clone())`, keep state non-masked (or emit `SessionEvent::AuthFailed(err)` so `HsskToolCoordinator` surfaces an error banner and the user knows sign-out failed to clear storage). Check `crates/nexa-gui/src/tools/hssk/mod.rs` to make sure `SessionEvent::AuthFailed` displays a clear banner even outside the login modal.

**Verify**: `cargo test -p nexa-gui --locked && cargo clippy --workspace --locked --all-targets -- -D warnings` → all pass, 0 warnings.

## Test plan

1. **`crates/nexa-platform/tests/platform_contracts_tests.rs`**:
   - `vault_preserves_newer_fallback_secret_over_stale_keyring`: Account A saved to mock keyring; Account B fails `set_secret` -> writes fallback file; next `load_json_secret` with working keyring returns Account B and migrates it (never Account A).
   - `vault_reads_legacy_bare_json_and_handles_clear_secret_on_fallback_host`: verifies backward compatibility with un-enveloped JSON and `clear_secret` failing when secret remains readable via `get_secret` (`Ok(Some(_))`) vs succeeding when fallback file was removed on a keyring-less host.
2. **`crates/nexa-tool-hssk/tests/auth_tests.rs`**:
   - `logout_clears_profile_metadata_even_when_secret_deletion_fails`: verifies `profile.json` is deleted even if keyring deletion errors with surviving secret.
3. **`crates/nexa-gui/src/tools/hssk/controllers/session.rs` (`#[cfg(test)]`)**:
   - `stale_refresh_profile_ignored_after_sign_out_or_account_switch`: `apply_refresh_profile_result` with mismatched `attempt_id` or `expected_token` leaves `busy` and `state` untouched.
   - `sign_out_storage_failure_records_error_instead_of_silent_signed_out`: `apply_sign_out_result(Err(...))` returns `SessionEvent::AuthFailed` and sets `last_error`.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` exits 0 with all new tests passing
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row for `023` updated to `DONE`

## STOP conditions

Stop and report back (do not improvise) if:
- Any excerpt in "Current state" does not match live files at `461e4c2`.
- Existing tests in `platform_contracts_tests.rs` explicitly assert raw un-enveloped JSON inside the mock `SecretStore` and cannot accept `SecretEnvelope` without breaking a documented external format.
- A step's verification fails twice.

## Maintenance notes

- Windows `OsKeyringStore` keeps one-time legacy read/delete compatibility for `"hssk:token"` under `"nexa"` / `"hssk:token@nexa"`; no new provider should ever read those legacy targets.
- When `023` lands, any existing `profile.json` + stale-keyring mismatch on disk resolves automatically on next login or `load_json_secret` (fallback file has higher `saved_at_ms`).
