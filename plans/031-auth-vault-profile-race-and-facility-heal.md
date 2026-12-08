# Plan 031: Harden Locked-Keychain Sign-Out, In-Flight `refresh_profile` Race, and Facility Auto-Healing

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat c637f96..HEAD -- crates/nexa-platform/src/secrets.rs crates/nexa-platform/tests/platform_contracts_tests.rs crates/nexa-tool-hssk/src/auth/login.rs crates/nexa-tool-hssk/src/services/session.rs crates/nexa-tool-hssk/src/tool.rs crates/nexa-tool-hssk/src/services/batch.rs crates/nexa-tool-hssk/tests/auth_tests.rs crates/nexa-tool-hssk/tests/batch_e2e_tests.rs crates/nexa-tool-hssk/tests/services_tests.rs crates/nexa-gui/src/tools/hssk/batch_workspace.rs`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1
- **Effort**: M
- **Risk**: LOW–MED
- **Depends on**: [plans/022-patient-matching-tx-safety-and-profile-guard.md](022-patient-matching-tx-safety-and-profile-guard.md), [plans/023-secret-vault-isolation-freshness-and-signout.md](023-secret-vault-isolation-freshness-and-signout.md)
- **Category**: security
- **Planned at**: commit `c637f96`, 2026-12-07 (reconciled from `dfa8b47` after Plan `030` merged)

## Why this matters

Three edge cases remain in Nexa's auth and facility lifecycle after Plans `022` and `023`:
1. `ProviderSecretVault::clear_secret` cannot tell a **locked / access-denied** OS keychain from an unavailable headless keyring daemon, so `clear_secret` can return `Ok(())` on sign-out while a live token stays readable once the keychain unlocks.
2. `HsskAuthClient::refresh_profile` writes `profile.json` unconditionally after an async network response, so signing out or switching accounts while `refresh_profile` is in flight can overwrite or recreate `profile.json` with the previous account's facility metadata.
3. `HsskBatchService::run_batch` only calls `refresh_profile` when cached `profile.json` is completely `None` — if cached `profile.json` exists with `healthfacilities_id: None`, Live mode fails without auto-healing from the portal, while the GUI Live banner misleadingly offers a *Config* button even though mapping defaults cannot satisfy Live Column DC account lock.

## Current state

- `crates/nexa-platform/src/secrets.rs:244-248, 351-422`: `SecretStore` flattens all `keyring_core::Error` variants other than `NoEntry` into `Err(String)`.
- `crates/nexa-platform/src/secrets.rs:641-666`:
  ```rust
  (Err(kr_err), Ok(())) => match self.store.get_secret(KR_SERVICE, &kr_user) {
      Ok(Some(_)) => Err(AuthError::PersistenceFailed { ... }),
      Ok(None) => { tracing::warn!(...); Ok(()) }
      Err(read_err) => {
          tracing::warn!(..., "keyring unavailable during clear_secret; no fallback secret file remains");
          Ok(())
      }
  }
  ```
- `crates/nexa-tool-hssk/src/auth/login.rs:406-458`:
  ```rust
  pub async fn refresh_profile<S: SecretStore>(
      &self,
      vault: &ProviderSecretVault<S>,
      token: &str,
  ) -> Result<ProfileOutcome, AuthError> {
      let headers = self.build_headers()?;
      match fetch_profile(&self.config, token, headers, Some(&self.http)).await? {
          Some(profile_data) => {
              vault.save_metadata(HSSK_PROFILE_METADATA_KEY, &profile_data)?;
              Ok(ProfileOutcome::Loaded(profile_data))
          }
          ...
      }
  }
  ```
- `crates/nexa-tool-hssk/src/services/session.rs:282-293` and `crates/nexa-tool-hssk/src/tool.rs:192-203`: `HsskSessionService::logout` and `HsskTool::clear_session` duplicate unguarded `vault.clear_secret` + `vault.clear_metadata` calls.
- `crates/nexa-tool-hssk/src/services/batch.rs:651-668` (profile hydration in `run_batch`) and `:723-745` (fail-closed Column DC guard in `run_batch_internal`):
  ```rust
  let profile = match req
      .profile
      .clone()
      .or_else(|| session_svc.load_cached_profile())
  {
      Some(p) => Some(p),
      None => match session_svc.refresh_profile(token.as_str()).await { ... }
  };
  ```
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:2548-2581`: when `show_facility_prompt` is true in Live mode (`!dry_run`), `.action(bw-open-config)` is added alongside `bw-retry-profile`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Platform contract tests | `cargo test -p nexa-platform --locked` | all pass |
| HSSK auth & service tests | `NO_PROXY=127.0.0.1,localhost cargo test -p nexa-tool-hssk --tests --locked` | all pass |
| GUI tests | `cargo test -p nexa-gui --locked` | all pass |
| Full clippy | `cargo clippy --workspace --locked --all-targets -- -D warnings` | exit 0, 0 warnings |

## Scope

**In scope**:
- `crates/nexa-platform/src/secrets.rs`
- `crates/nexa-platform/tests/platform_contracts_tests.rs`
- `crates/nexa-tool-hssk/src/auth/login.rs`
- `crates/nexa-tool-hssk/src/services/session.rs`
- `crates/nexa-tool-hssk/src/tool.rs`
- `crates/nexa-tool-hssk/src/services/batch.rs`
- `crates/nexa-tool-hssk/tests/auth_tests.rs`
- `crates/nexa-tool-hssk/tests/batch_e2e_tests.rs`
- `crates/nexa-tool-hssk/tests/services_tests.rs`
- `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`

**Out of scope**:
- `crates/nexa-gui/src/shell/` (shell isolation invariant).
- `crates/nexa-platform/src/storage/` and `crates/nexa-batch/` (owned by Plan `030`).
- `crates/nexa-tool-hssk/src/services/autofill.rs` (`autofill.rs:219-225` stays fast/local-first unless offline cached profile is missing).

## Git workflow

- Branch: `advisor/031-auth-vault-profile-race-and-facility-heal`
- Commit message style: `fix(platform,hssk,gui): harden locked-keyring clear, profile race, and facility heal`
- Do NOT push or open a PR unless instructed.

## Steps

### Step 1: Fail closed on locked/access-denied keychains in `clear_secret` (`crates/nexa-platform/src/secrets.rs`, `crates/nexa-platform/tests/platform_contracts_tests.rs`)

1. Verified against locked `keyring-core 1.1.0`, `keyring 4.2.0`, `apple-native-keyring-store 1.0.3`, and `zbus-secret-service-keyring-store 1.0.1`:
   - **`Unavailable` (`unavailable: true`)**: ONLY `keyring_core::Error::NoDefaultStore` (returned when `keyring::Entry::store_status()` failed to initialize any OS credential store, e.g. headless Linux with no D-Bus/Secret Service) and `keyring_core::Error::NotSupportedByStore(_)`.
   - **Fail-closed (`unavailable: false`)**: ALL other variants — explicitly including `keyring_core::Error::NoStorageAccess(_)` (used on macOS for `-61`/`-25244`/`-25292`/`-25299` and on Linux for `ServiceError::Locked`/`Prompt`/`NoResult`), `PlatformFailure(_)` (used on macOS for `-25308` `errSecInteractionNotAllowed`), `Ambiguous(_)`, etc.
2. Add `#[derive(Debug, Clone, PartialEq, Eq)] pub struct SecretStoreError { pub unavailable: bool, pub message: String }` with `unavailable(impl Into<String>)`, `other(impl Into<String>)`, and `Display`.
3. Add object-safe default methods on `pub trait SecretStore: Send + Sync`:
   - `fn get_secret_detailed(&self, service: &str, user: &str) -> Result<Option<String>, SecretStoreError>` (default delegates to `self.get_secret(service, user).map_err(SecretStoreError::other)`).
   - `fn delete_secret_detailed(&self, service: &str, user: &str) -> Result<(), SecretStoreError>` (default delegates to `self.delete_secret(service, user).map_err(SecretStoreError::other)`).
   - **CRITICAL**: Forward BOTH `get_secret_detailed` and `delete_secret_detailed` in `impl<T: SecretStore + ?Sized> SecretStore for Arc<T>` (`secrets.rs:250-262`), otherwise `Arc<dyn SecretStore>` silently loses `unavailable: true`.
4. On `InMemorySecretStore`: add `unavailable: Mutex<bool>` (default `false`) and `pub fn set_unavailable(&self, unavailable: bool)`. When `unavailable == true`, `get_secret`/`set_secret`/`delete_secret` return `Err("simulated secret store unavailable".to_string())`, and `get_secret_detailed`/`delete_secret_detailed` return `Err(SecretStoreError::unavailable("simulated secret store unavailable"))`.
5. On `OsKeyringStore`: implement `classify_keyring_error(err: &keyring_core::Error) -> SecretStoreError`, implement `get_secret_detailed` and `delete_secret_detailed` (including `#[cfg(target_os = "windows")]` legacy entries), and delegate `get_secret`/`delete_secret` to them via `.map_err(|e| e.message)`. Add a unit test inside `secrets.rs` verifying `NoDefaultStore` and `NotSupportedByStore` classify as `unavailable: true`, while `NoStorageAccess` and `PlatformFailure` classify as `unavailable: false`.
6. Update `ProviderSecretVault::clear_secret` (`secrets.rs:619-668`):
   - Call `self.store.delete_secret_detailed(KR_SERVICE, &kr_user)` and `self.store.get_secret_detailed(KR_SERVICE, &kr_user)`.
   - When `(Err(kr_err), Ok(()))`:
     - `Ok(Some(_))` → `Err(AuthError::PersistenceFailed { .. })`
     - `Ok(None)` → warn and return `Ok(())` (affirmatively no keyring entry remains)
     - `Err(read_err)` if `kr_err.unavailable && read_err.unavailable` → warn and return `Ok(())`
     - `Err(read_err)` otherwise → return `Err(AuthError::PersistenceFailed { detail: format!("keyring locked or inaccessible during clear_secret (delete: {}; read: {})", kr_err.message, read_err.message) })`.
7. Update and expand `crates/nexa-platform/tests/platform_contracts_tests.rs`:
   - Update the existing fallback-only host test (`:270-291`) to use `fallback_mem.set_unavailable(true)` (instead of `set_fail_reads(true); set_fail_writes(true);`) AND verify through `Arc<dyn SecretStore>` as well as concrete `Arc<InMemorySecretStore>`.
   - Add explicit tests proving a locked/failing `InMemorySecretStore` (`set_fail_reads(true); set_fail_writes(true);` with `unavailable == false`) returns `Err(AuthError::PersistenceFailed)` on `clear_secret` BOTH when a fallback file exists (removing the fallback file while still returning `Err`) and when no fallback file exists.

**Verify**: `cargo test -p nexa-platform --locked` → all pass.

### Step 2: Guard `refresh_profile` against concurrent logout / account switch (`login.rs`, `session.rs`, `tool.rs`, `batch_e2e_tests.rs`, `auth_tests.rs`)

1. In `crates/nexa-tool-hssk/src/auth/login.rs`:
   - Add `static SESSION_METADATA_LOCK: Mutex<()> = Mutex::new(());` (never held across `.await`, poison-safe via `.unwrap_or_else(|p| p.into_inner())`).
   - Add `pub fn clear_hssk_session<S: SecretStore>(vault: &ProviderSecretVault<S>) -> Result<(), AuthError>` performing `vault.clear_secret(HSSK_TOKEN_SECRET_KEY)` + `vault.clear_metadata(HSSK_PROFILE_METADATA_KEY)` under `SESSION_METADATA_LOCK`.
   - Add helper `fn save_profile_if_token_matches<S: SecretStore>(vault: &ProviderSecretVault<S>, expected_token: &str, profile_data: &ProfileData) -> Result<bool, AuthError>` that acquires `SESSION_METADATA_LOCK`, reloads `vault.load_json_secret::<TokenData>(HSSK_TOKEN_SECRET_KEY)`, returns `Ok(false)` if `current_token.as_ref().map(|t| t.token.as_str()) != Some(expected_token)`, otherwise calls `vault.save_metadata(HSSK_PROFILE_METADATA_KEY, profile_data)?` and returns `Ok(true)`.
   - Update `commit_authenticated_session`: acquire `SESSION_METADATA_LOCK` in a short sync block for `save_json_secret` + `clear_metadata`, drop the guard BEFORE `fetch_profile(...).await`, then on `Ok(Some(profile_data))` call `save_profile_if_token_matches(vault, &token.token, &profile_data)` (returning `ProfileOutcome::Unavailable { reason: "session changed during profile refresh".to_string() }` on `Ok(false)`, warning and returning `Loaded(profile_data)` on disk `Err`).
   - Update `refresh_profile`: await `fetch_profile(...)` without holding any lock; on `Some(profile_data)`, call `save_profile_if_token_matches(vault, token, &profile_data)?`: `true` → `Ok(ProfileOutcome::Loaded(profile_data))`, `false` → `Ok(ProfileOutcome::Unavailable { reason: "session changed during profile refresh".to_string() })`.
2. In `crates/nexa-tool-hssk/src/services/session.rs`: have `HsskSessionService::logout` (`:282-293`) call `crate::auth::login::clear_hssk_session(&self.vault())`.
3. In `crates/nexa-tool-hssk/src/tool.rs`: have `HsskTool::clear_session` (`:192-203`) call `crate::auth::login::clear_hssk_session(&hssk_vault(&ctx.settings, ctx.secrets.clone())).map_err(Into::into)`.
4. In `crates/nexa-tool-hssk/tests/batch_e2e_tests.rs`: update `make_batch_service` (`:93-102`) to construct an `Arc<InMemorySecretStore>` pre-seeded with `TokenData::from_token("tok-test", None)` via `hssk_vault(&settings, Arc::clone(&secrets)).save_json_secret(HSSK_TOKEN_SECRET_KEY, ...)` and pass it to `HsskBatchService::with_backends(...)` so tests never touch the real OS Keychain and satisfy the strict token-match guard in `refresh_profile`.
5. Add integration tests in `crates/nexa-tool-hssk/tests/auth_tests.rs` using `wiremock` with a delayed `/api/v1/resource/sys-users/` response:
   - Concurrent `session_svc.logout()` while `refresh_profile(token_a)` is in flight returns `ProfileOutcome::Unavailable` and leaves `profile.json` absent (`load_cached_profile() == None`).
   - Concurrent `commit_authenticated_session(..., token_b)` while `refresh_profile(token_a)` is in flight returns `ProfileOutcome::Unavailable` for Account A and leaves Account B's `profile.json` intact (never overwritten by Account A).

**Verify**: `NO_PROXY=127.0.0.1,localhost cargo test -p nexa-tool-hssk --test auth_tests --test batch_e2e_tests --locked` → all pass.

### Step 3: Auto-heal missing `healthfacilities_id` and fix Live facility banner (`batch.rs`, `batch_workspace.rs`, `services_tests.rs`)

1. In `crates/nexa-tool-hssk/src/services/batch.rs:651-668`:
   - Add helper `fn profile_has_facility(p: &ProfileData) -> bool` checking `p.healthfacilities_id.as_deref().map(str::trim).is_some_and(|s| !s.is_empty())`.
   - When resolving `profile`:
     - If `req.profile` is `Some(p)` and `profile_has_facility(&p)` → use `Some(p)`.
     - Otherwise load cached `session_svc.load_cached_profile()`. If `Some(p)` and `profile_has_facility(&p)` → use `Some(p)`.
     - If missing or `!profile_has_facility(&p)`, call `session_svc.refresh_profile(token.as_str()).await`:
       - On `Ok(ProfileOutcome::Loaded(refreshed))` if `profile_has_facility(&refreshed)` → use `Some(refreshed)`.
       - Otherwise preserve `fallback_profile` (`req.profile.or_else(|| session_svc.load_cached_profile())`) so `run_batch_internal`'s fail-closed Column DC guard (`:723-745`) still blocks Live Create when the portal omits `healthfacilities_id`.
2. In `crates/nexa-gui/src/tools/hssk/batch_workspace.rs:2548-2581`:
   - Add pure helper `pub enum FacilityBannerActionKind { RetryProfile, OpenConfig, SignIn }` and `pub fn facility_banner_actions(dry_run: bool) -> [FacilityBannerActionKind; 2]` returning `[RetryProfile, OpenConfig]` for `dry_run == true` and `[RetryProfile, SignIn]` for `dry_run == false`.
   - Drive the missing-facility banner actions in `render_unified_contextual_banner` from `facility_banner_actions(dry_run)`:
     - `RetryProfile` → `"bw-retry-profile"`, `TextKey::RetryProfileCta`, `IconName::RefreshCw`, `BatchWorkspaceEvent::RetryProfile`.
     - `OpenConfig` → `"bw-open-config"`, `TextKey::BtnOpenConfig`, `IconName::SlidersHorizontal`, opens `WorkspaceTab::Config`.
     - `SignIn` → `"bw-re-signin"`, `TextKey::BtnSignInNow`, `IconName::User`, `BatchWorkspaceEvent::RequestSignIn`.
3. Add tests:
   - `crates/nexa-tool-hssk/tests/services_tests.rs`: `wiremock` integration test verifying that cached `profile.json` with `healthfacilities_id: None` auto-heals via `/api/v1/resource/sys-users/` (`healthfacilitiesId: "27084"`) during `run_batch` in Live Create mode, persists the healed `profile.json`, and enforces Column DC against `"27084"`; and when `/api/v1/resource/sys-users/` still returns `healthfacilitiesId: null`, Live Create still fails closed with `NexaError::Config` mentioning `Column DC`.
   - `crates/nexa-gui/src/tools/hssk/batch_workspace.rs`: unit test asserting `facility_banner_actions(true)` includes `RetryProfile` + `OpenConfig` (not `SignIn`) and `facility_banner_actions(false)` includes `RetryProfile` + `SignIn` (not `OpenConfig`).

**Verify**: `cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && NO_PROXY=127.0.0.1,localhost cargo test -p nexa-tool-hssk --tests --locked && cargo test -p nexa-gui --locked` → all pass, 0 warnings.

## Test plan

- `secrets.rs` unit test + `platform_contracts_tests.rs`: `NoDefaultStore`/`NotSupportedByStore` classify as `unavailable: true`; `NoStorageAccess`/`PlatformFailure` classify as `unavailable: false`; locked keychain fails closed in `clear_secret` (with and without fallback file); unavailable keyring backend via `Arc<dyn SecretStore>` removes fallback and succeeds.
- `auth_tests.rs`: delayed `refresh_profile` concurrent with `logout()` or `commit_authenticated_session()` never resurrects/overwrites `profile.json`.
- `services_tests.rs`: cached `ProfileData { healthfacilities_id: None, .. }` auto-heals via `refresh_profile` in `run_batch`, while persistent `None` still fails closed in Live Create.
- `batch_workspace.rs`: pure banner helper test confirming `bw-open-config` is dry-run-only and Live mode offers retry + sign-in.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test -p nexa-platform --locked` exits 0
- [ ] `NO_PROXY=127.0.0.1,localhost cargo test -p nexa-tool-hssk --tests --locked` exits 0
- [ ] `cargo test -p nexa-gui --locked` exits 0
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:
- `keyring_core::Error` in the locked `Cargo.lock` cannot distinguish unavailable daemon errors from locked keychain errors cleanly.
- Holding a `std::sync::Mutex` across `.await` would be required (never hold sync mutex across `.await`).
- `BatchWorkspaceEvent` lacks `RequestSignIn` or `services/batch.rs` drifted due to concurrent edits without resolving cleanly.
- Any verification command fails twice.

## Maintenance notes

- Ensure `make_batch_service` in `batch_e2e_tests.rs` continues to inject `InMemorySecretStore` (with `"tok-test"` pre-seeded) so `refresh_profile` never touches real OS Keychains in CI.
