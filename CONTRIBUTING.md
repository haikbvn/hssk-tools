# Contributing to Nexa

Thank you for your interest in improving **Nexa** (`v2.0.0`). Please read this guide before opening
issues or pull requests.

## Scope & Ethics

Nexa is a modular desktop & CLI toolkit whose built-in **HSSK** tool processes patient **personally
identifiable information (PII)** and writes permanent records into the national health-record system
(`hososuckhoe.com.vn`). Contributions must respect that context:

- Use and test only with **synthetic / anonymised data**. Never commit real patient records, Excel
  files, API tokens, `config/**/mapping.yaml`, `config/**/mapping.update.yaml`, `nexa.db*`,
  `secrets/`, `payloads/`, or run reports — these are gitignored for a reason.
- Do not add features that bypass, weaken, or circumvent the safety invariants below. Such PRs will
  be closed.
- Contributions tested against a live external portal must use your **own authorized account** for
  your own facility only.

## Dev Setup

Nexa is a pure-Rust workspace pinned to toolchain **`1.100.0`** (edition `2024`) in
[`rust-toolchain.toml`](rust-toolchain.toml).

1. Install [`rustup`](https://rustup.rs/). Running any `cargo` command inside the repository
   automatically installs and selects Rust `1.100.0` (with `rustfmt` and `clippy`).
2. **macOS**: Xcode Command Line Tools (`xcode-select --install`).
3. **Windows**: Visual Studio Build Tools with the C++ desktop workload (for `x86_64-pc-windows-msvc`).

Run from source:

```bash
cargo run -p nexa-gui                 # launch the GPUI desktop app
cargo run -p nexa-cli -- --help       # inspect CLI subcommands
```

Dev and test builds keep source locations for Nexa backtraces and omit dependency debug
information. To inspect local variables or step through dependencies, use the full
`debugging` profile for the affected target. For example,

```bash
cargo test --profile debugging --locked -p nexa-tabular
cargo run --profile debugging --locked -p nexa-cli -- --help
```

The first full-debug build recompiles dependencies in `target/debugging`. Debug assertions, overflow checks,
incremental compilation and the release profile are unchanged.

## Before You Push

All workspace checks must pass cleanly:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --exclude nexa-gui --locked --all-targets -- -D warnings   # matches Linux CI lint job
cargo clippy --workspace --locked --all-targets -- -D warnings                      # full lint (macOS / Windows)
cargo test --workspace --locked
```

Also verify the GUI shell isolation boundary (the portal-agnostic shell must never reference HSSK):

```bash
! grep -rniE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/
```

GitHub Actions runs formatting, clippy, `cargo-deny`, and tests on Linux, macOS Apple Silicon, and
Windows ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)), plus 3-target release verification
and native packaging on `v*` tags and manual dispatch
([`.github/workflows/release.yml`](.github/workflows/release.yml)).

## 8-Crate Architecture & Dependency Boundaries

Layering is compiler-enforced via Cargo manifests. Respect these boundaries when adding code or
dependencies:

| Crate | Allowed Workspace Deps | Must NOT Depend On |
|---|---|---|
| `nexa-platform` | *(none)* | `calamine`, `rust_xlsxwriter`, `serde-saphyr`, `gpui-kit`, `clap`, or any portal-specific URL/auth/header |
| `nexa-sdk` | `nexa-platform` | `reqwest`, `rusqlite`, `calamine`, `rust_xlsxwriter`, `gpui-kit`, `clap`, or concrete tools |
| `nexa-tabular` | `nexa-platform` | `reqwest`, `rusqlite`, `gpui-kit`, `clap`, or portal schemas |
| `nexa-batch` | `nexa-platform`, `nexa-tabular` | `nexa-tool-*`, `gpui-kit`, `clap`, `reqwest` |
| `nexa-tool-hssk` | `nexa-platform`, `nexa-sdk`, `nexa-tabular`, `nexa-batch` | `gpui-kit`, `clap`, unthrottled batch HTTP calls |
| `nexa-app` | `nexa-platform`, `nexa-sdk`, `nexa-tool-*` | `gpui-kit`, `clap`, `reqwest`, `calamine`, `rust_xlsxwriter` (non-test) |
| `nexa-cli` | `nexa-app`, `nexa-sdk`, `nexa-platform`, `nexa-tool-*` | `rusqlite`, `calamine`, `rust_xlsxwriter`, `reqwest`, `serde-saphyr` |
| `nexa-gui` | `nexa-app`, `nexa-sdk`, `nexa-platform`, `nexa-tool-*` *(confined to `src/tools/<id>/`)* | `rusqlite`, `calamine`, `rust_xlsxwriter`, `reqwest`, `serde-saphyr`; `src/shell/` must never import tool crates |

## Adding a New Tool

Nexa supports both **offline local utilities** and **external portal integrations**:

1. Create `crates/nexa-tool-<id>/` and add it to root `Cargo.toml` `[workspace].members`.
2. Implement `nexa_sdk::NexaTool`:
   - **Offline tool**: declare `AuthRequirement::None`, `ToolCategory::LocalUtilities` (or
     `DataAndReports`), and use `NoopTransport` if reusing `nexa-batch`. Persist non-secret settings
     in `UiSettings::tool_settings` or `StateStore::set_kv`.
   - **Portal tool**: declare `AuthRequirement::Provider { provider_id, provider_name, supports_offline_work }`,
     store secrets in `ProviderSecretVault` (never in `nexa.db`), and send all API calls through
     `ThrottledApiClient`.
3. Register the tool in `ToolRegistry::with_builtin_tools()` (`crates/nexa-app/src/registry.rs`).
4. Add a CLI subcommand under `crates/nexa-cli/src/tools/` guarded by `ensure_tool_enabled`.
5. Implement `GuiToolPlugin` + object-safe `GuiToolInstance` under
   `crates/nexa-gui/src/tools/<id>/` and register it in `AppServices::build_gui_tools()`
   (`crates/nexa-gui/src/shell/root.rs`).

## Safety Invariants — Non-Negotiable

These are locked product requirements. PRs that weaken any of them will be rejected:

| Invariant | Where It Lives |
|---|---|
| All portal API HTTP goes through `ThrottledApiClient` (`&mut self`) — strictly sequential, delayed + jittered, `Retry-After`-aware exponential backoff, circuit breaker, cancellation-aware. No added request concurrency. | `crates/nexa-platform/src/api/client.rs` |
| Dry-run (`ExecutionMode::DryRun`) is the default. `ExecutionMode::Live(LiveConfirmation)` requires explicit CLI `--commit` confirmation or the Cancel-focused GUI confirmation modal. | `crates/nexa-batch/src/mode.rs`, `crates/nexa-batch/src/runner.rs` |
| Write-ahead dedup ledger in `nexa.db` (`PRAGMA synchronous = FULL`) writes `pending` before live creates and `done` only on confirmed success (rejecting HSSK `code = 10000` even on HTTP 200). | `crates/nexa-platform/src/storage/sqlite.rs`, `crates/nexa-tool-hssk/src/health_checkup/ops.rs` |
| Single-instance GUI lock (`nexa-gui.lock`) and per-tool `RunLock` (`locks/<tool_id>.lock`) prevent concurrent runs and unsafe disable/reset races. | `crates/nexa-platform/src/lock.rs`, `crates/nexa-app/src/tool_management.rs` |
| Never guess between ambiguous patient matches (`allow_create_patient: false` default), and enforce the Column DC facility guard before making any API call. | `crates/nexa-tool-hssk/src/patient.rs`, `crates/nexa-tool-hssk/src/health_checkup/ops.rs` |
| Zero-PII payload validation (`validate_payload`) and exact Vietnamese constants preserved; 33-case golden fixture passes untouched. | `crates/nexa-tool-hssk/src/health_checkup/`, `tests/golden/vi_messages_golden.json` |
| Secrets stay in `ProviderSecretVault` (OS keychain + atomic `0o600` fallback) and `Zeroize` in memory — never written to `nexa.db`, `ui-settings.json`, logs, or support bundles. | `crates/nexa-platform/src/secrets.rs`, `logging.rs`, `support_bundle.rs` |

## i18n & Exact Clinical Strings

- Every user-facing string in `nexa-gui` goes through `crate::i18n::tr(lang, TextKey::...)`
  (Vietnamese `Language::Vi` is the default, switching live to English `Language::En`). When adding
  a key in `crates/nexa-gui/src/i18n/keys.rs`, add both VI (`vi.rs`) and EN (`en.rs`) translations
  so i18n parity tests pass.
- Do **not** alter Vietnamese diacritics or exact API constant strings in
  `crates/nexa-tool-hssk/src/health_checkup/{schema.rs, builder.rs, api.rs, mod.rs}`, and keep
  `tests/golden/vi_messages_golden.json` passing.

## Dependencies & Lockfile

- Workspace dependencies are centralized in root [`Cargo.toml`](Cargo.toml) under
  `[workspace.dependencies]`.
- [`Cargo.lock`](Cargo.lock) is committed for reproducible `--locked` builds. If you add or update a
  dependency, commit the updated `Cargo.lock` and verify `cargo test --workspace --locked`.

## Commit & PR Conventions

Follow [Conventional Commits](https://www.conventionalcommits.org/):

```text
feat(gui): add category filter pill in Manage Tools
fix(hssk): preserve leading zeros in SMS OTP verification
docs: update tool plugin guide in AGENTS.md
chore: release v2.0.0
```

Useful scopes: `platform`, `sdk`, `tabular`, `batch`, `hssk`, `app`, `cli`, `gui`, `packaging`,
`docs`.

Keep one logical change per commit, keep PRs focused, and reference related issues (`Closes #N`).
