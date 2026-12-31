# AGENTS.md

Guidance for coding agents working in this repository.

## What this is

**Nexa** (`v2.0.0`) is a cross-platform (Windows + macOS) native Rust (`1.100.0`, edition `2024`) +
GPUI (`gpui-kit 0.11`) multi-tool desktop application (`nexa-gui`) and CLI (`nexa`). Its 8-crate
compiler-enforced layered workspace and embedded SQLite WAL state engine (`nexa.db`) support:

1. **Standalone offline/local utilities** requiring zero login, portal credentials, or clinical schemas.
2. **External portal integrations**, each owning its own authentication flow, endpoints, headers, and
   provider-scoped secret vault while sharing Nexa's throttled HTTP engine, SQLite WAL store, run
   history, and locking.
3. **HSSK (`nexa-tool-hssk`)**, the first built-in tool, which bulk-pushes health-checkup
   ("khám sức khỏe") data from Excel workbooks into **hososuckhoe.com.vn** via that site's
   **internal/undocumented** API using the operator's own authorized account.

> The 7 hard safety constraints below (throttling, dry-run default, write-ahead ledger, locking,
> exact-match + Column DC guard, zero-PII validation, secret hygiene) are product requirements
> locked with the project owner — treat them as invariants, not implementation details to be
> optimized away.

## Commands

Rust toolchain is pinned in `rust-toolchain.toml` (`1.100.0`, edition `2024`).

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings   # Linux CI subset
cargo clippy --workspace --locked --all-targets -- -D warnings                      # macOS / Windows full lint
cargo test --workspace --locked
cargo build --release --locked --workspace

cargo run -p nexa-gui                      # launch the GPUI desktop app
cargo run -p nexa-cli -- --help            # run CLI subcommands
```

## Local iteration

Start with the smallest test target that exercises the change. For example,

```bash
cargo test --locked -q -p nexa-tabular --lib excel::reader
cargo test --locked -q -p nexa-tool-hssk --test services_tests validation_service_
```

Check that the intended tests ran. Expand to affected consumers when changing shared code.
Use the full checks above before submitting. Keep test failures and their exit status visible.

- Within one checkout, run Cargo commands sharing a target directory in sequence. Combine
  compatible packages with repeated `-p` flags. Reuse artifacts with the same profile and features.
- Keep separate worktrees on separate target directories. With a shared target, a checkout
  with older source timestamps can silently run the other checkout's test binary.
- On a busy machine, try `-j 2` to bound compiler jobs. Cap test parallelism separately
  with `-- --test-threads=2` when needed. Run timing-sensitive smoke tests after compilation.
- After an interruption, check for a running process and read its last result before restarting.

## Project boundaries

- Keep `crates/nexa-gui/src/shell/` independent of `nexa_tool_hssk` and `hososuckhoe`.
  Keep tool-specific code in the tool and its adapters.
- Enforce the disabled-tool guard across CLI and GUI. Reset must preserve ledger entries,
  run history, export presets and user mappings. Keep offline tools independent of login.
- For task-specific details, read the relevant section of the [engineering reference](AGENT_REFERENCE.md).
  It covers [commands and configuration](AGENT_REFERENCE.md#commands-and-configuration),
  [crate boundaries, SQLite, tool registration, batch processing, auth and desktop](AGENT_REFERENCE.md#architecture),
  and [packaging and CI](AGENT_REFERENCE.md#packaging--ci).

### Safety invariants (do not weaken)

1. **Never overload servers.** All portal API calls traverse
   `crates/nexa-platform/src/api/client.rs:ThrottledApiClient` via `DynTransport`: strictly
   sequential (`&mut self`), `request_delay` + `jitter`, exponential backoff on `429`/`5xx` and
   transient errors honoring `Retry-After`, circuit breaker after N consecutive failures, and
   `CancellationToken`-aware waits.
2. **Dry-run is the default.** `ExecutionMode::DryRun` is the default in `nexa-batch`.
   `ExecutionMode::Live(LiveConfirmation)` (`crates/nexa-batch/src/mode.rs`) has a private field
   `LiveConfirmation(())`, constructible only after explicit CLI `--commit` confirmation or the
   Cancel-focused GUI `confirm_production` modal.
3. **Write-ahead dedup ledger.** Before any live `create`, `StateStore::mark_pending` commits
   `pending` under `PRAGMA synchronous = FULL`, and `mark_done` runs only on confirmed API success
   (rejecting HSSK business errors like `code = 10000` even on HTTP 200).
4. **Single-instance & per-tool run locks.** `SingleInstanceLock` (`<data_dir>/nexa-gui.lock`)
   prevents concurrent GUI windows; per-tool `RunLock` (`<data_dir>/locks/<tool_id>.lock`) guards
   batch execution and tool disable/reset across CLI & GUI without blocking unrelated tools.
5. **Exact patient matching & Column DC guard.** `crates/nexa-tool-hssk/src/patient.rs:resolve_patient`
   defaults to `allow_create_patient: false` and refuses ambiguous multi-matches unless configured
   via `search.multi_match`. Column DC (`Mã Cơ sở KCB thực hiện khám*`) rejects mismatched facility
   codes before any API call.
6. **Zero-PII validation & exact Vietnamese constants.** `RecordSchema::validate_payload` rejects
   unknown keys without mutating wire bytes or logging cell PII; `DriftTracker` emits one-time
   `MessageCode::LogDrift` warnings on unrecognized non-empty server payloads. Keep Vietnamese
   constants in `health_checkup` and the 33-case `tests/golden/vi_messages_golden.json` intact.
7. **Secret hygiene.** `Credentials` and `OtpCode` implement `Zeroize` on drop/error (preserving
   leading zeros in OTP). `ProviderSecretVault` (`crates/nexa-platform/src/secrets.rs`) stores
   secrets in the OS keychain (`service = "nexa"`, `user = "<provider_id>:<key>"`) with atomic
   `0o600` file fallback under `<secrets_dir>/<provider_id>/` (`0o700` dir) — secrets **never**
   enter `nexa.db`.

## Notes

- **Permanent Rust integration fixture**: `tests/golden/vi_messages_golden.json` (33 cases) is a
  permanent test fixture consumed by workspace integration tests.
- Excel files, reports, tokens, `secrets/`, `*.db`, `*.db-wal`, `*.db-shm`, and user
  `config/**/mapping.yaml` / `config/**/mapping.update.yaml` contain PII or secrets and are
  gitignored — never commit them.
- `crates/nexa-platform/src/support_bundle.rs` zips redacted `snapshot.json`, double-redacted logs
  (`logs/*.log*`), tool YAML configs (`config/...`), and (only when opted in) the newest run's
  `events.jsonl`, while strictly excluding `secrets/`, `nexa.db`, `nexa.db-wal`, `nexa.db-shm`,
  `payloads/`, and `search_response_*.json`.
- Keep Vietnamese diacritics and exact constant strings in
  `crates/nexa-tool-hssk/src/health_checkup/{schema.rs, builder.rs, api.rs, mod.rs}` unchanged.
