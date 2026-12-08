# Plan 027: Correct v2.0.0 CHANGELOG migration claims, clarify unsupported CLI update flags, and add .env.example

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `027`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 461e4c2..HEAD -- CHANGELOG.md README.md AGENTS.md`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1 (Release-Blocking — Docs)
- **Effort**: S
- **Risk**: LOW
- **Depends on**: none
- **Category**: docs / dx
- **Planned at**: commit `461e4c2`, 2026-12-06

## Why this matters

`CHANGELOG.md:3-25` still describes an obsolete 3-crate `hssk-*` draft and **falsely promises** a "Seamless `v1.x` upgrade" that automatically migrates `QSettings`, `ledger.jsonl`, `mapping.yaml`, and keychain tokens and cleans up `_internal\` / `ms-playwright\`. Per `plans/README.md:22`, `v2.0.0` explicitly drops `v1.x` backward compatibility—none of that migration code exists (`crates/nexa-gui/src/i18n/mod.rs:622` even bans `ledger.jsonl` strings). Clinics upgrading from `v1.x` who trust `CHANGELOG.md` risk duplicate live pushes because `ledger.jsonl` is NOT migrated into `nexa.db`. Meanwhile, `README.md:119,123` and `AGENTS.md:57,61` advertise `nexa hssk update` / `template --update` without noting `health-checkup` sets `supports_update: false`, and there is no `.env.example` documenting the 24 `NEXA_*` / `NEXA_HSSK_*` env vars.

## Current state

- `CHANGELOG.md:3-25`:
  ```markdown
  ## v2.0.0 — Unreleased

  ### Native Rust & GPUI desktop rewrite

  - **Rebuilt natively in Rust + GPUI (`gpui-kit`)** across three workspace crates (`hssk-core`,
    `hssk-cli`, `hssk-gui`), replacing PySide6, Python, and PyInstaller.
  ...
  - **Seamless `v1.x` upgrade** — automatically migrates legacy `QSettings` preferences (macOS plist
    and Windows `HKCU` registry) into `ui-settings.json`, preserves existing `mapping.yaml`,
    `mapping.update.yaml`, `ledger.jsonl`, `output/` reports, and OS keychain tokens, and removes
    obsolete `_internal\` and `ms-playwright\` directories during Windows installer upgrades.
  ```
- `README.md:119, 123, 127-129` & `AGENTS.md:57, 61`: list `nexa hssk template ... [--update]` and `nexa hssk update -i data/input.xlsx` as active commands, even though `HealthCheckupModule` sets `supports_update: false` (`crates/nexa-tool-hssk/src/health_checkup/mod.rs:92`).
- Verified env vars across the workspace (24 total, zero `.env.example` file exists):
  - `crates/nexa-platform/src/config.rs:57-68`: `NEXA_OUTPUT_RETENTION_DAYS` (`90`), `NEXA_DATA_DIR`, `NEXA_CONFIG_DIR`, `NEXA_SECRETS_DIR`.
  - `crates/nexa-platform/src/http.rs:25-37, 46-69`: `NEXA_HTTP_REQUEST_DELAY` (`1.0`), `NEXA_HTTP_JITTER` (`0.3`), `NEXA_HTTP_MAX_RETRIES` (`4`), `NEXA_HTTP_BACKOFF_BASE` (`2.0`), `NEXA_HTTP_BACKOFF_CAP` (`30.0`), `NEXA_HTTP_CIRCUIT_BREAKER_THRESHOLD` (`5`), `NEXA_HTTP_CONNECT_TIMEOUT` (`10.0`), `NEXA_HTTP_READ_TIMEOUT` (`30.0`).
  - `crates/nexa-tool-hssk/src/config.rs:13-15, 45-77`: `NEXA_HSSK_BASE_URL` (`https://api.hososuckhoe.com.vn`), `NEXA_HSSK_LOGIN_URL` (`https://hososuckhoe.com.vn`), `NEXA_HSSK_TOKEN_EXP_SKEW` (`120`), `NEXA_HSSK_AUTH_HEADER_PROFILE` (`native`), plus 8 `NEXA_HSSK_*` overrides (`NEXA_HSSK_REQUEST_DELAY`, `NEXA_HSSK_JITTER`, `NEXA_HSSK_MAX_RETRIES`, `NEXA_HSSK_BACKOFF_BASE`, `NEXA_HSSK_BACKOFF_CAP`, `NEXA_HSSK_CIRCUIT_BREAKER_THRESHOLD`, `NEXA_HSSK_CONNECT_TIMEOUT`, `NEXA_HSSK_READ_TIMEOUT`).

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Verify no false v1 migration claims remain in v2.0 section | `awk '/^## v2\.0\.0/,/^## v1\.18\.0/' CHANGELOG.md \| grep -E "QSettings\|ledger\.jsonl\|ms-playwright\|_internal\|hssk-core"` | exit 1 (0 matches) |
| Verify `.env.example` has all 24 vars | `grep -cE '^#?[[:space:]]*NEXA_' .env.example` | `>= 24` |
| Verify no Rust files touched | `git status --short` | only `CHANGELOG.md`, `README.md`, `AGENTS.md`, `.env.example`, `plans/README.md` |

## Scope

**In scope**:
- `CHANGELOG.md` (lines `1–26` ONLY — preserve `## v1.18.0` and all older sections verbatim)
- `README.md` (lines `115–131` CLI/env section)
- `AGENTS.md` (lines `54–65` CLI section)
- `.env.example` (create)
- `plans/README.md` (status row)

**Out of scope**:
- All `crates/*` source & test files
- `docs/index.html` (handled in post-release Plan `031`)
- `CHANGELOG.md` lines `27..` (historical entries)

## Git workflow

- Branch: `advisor/027-release-docs-changelog-and-env-example`
- Commit style: Conventional Commits, e.g. `docs: rewrite v2.0.0 changelog, clarify unsupported update flags, and add .env.example`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Rewrite `CHANGELOG.md:3-25` for Nexa `v2.0.0`

Replace lines `3–25` of `CHANGELOG.md` while keeping `## v1.18.0 — 2026-07-17` and everything below it untouched:
- Document **Nexa `v2.0.0`** accurately: 8-crate Rust + GPUI workspace (`nexa-platform`, `nexa-sdk`, `nexa-tabular`, `nexa-batch`, `nexa-tool-hssk`, `nexa-app`, `nexa-cli`, `nexa-gui`), workspace-first UI (no mandatory startup login), Manage Tools (`nexa tools` + `ToolManagerView`), SQLite WAL state engine (`nexa.db`), Run History browser, `failed_rows.xlsx`, offline/online `Mã hồ sơ` autofill, 2-step SMS OTP (`signin_v2` -> `check-otp`), and removal of Polar licensing.
- Include a clear **Breaking Changes (v1.x → v2.0.0)** section stating explicitly that `v2.0.0` drops backward compatibility with `v1.x`: `QSettings` preferences, `ledger.jsonl`, `mapping*.yaml`, and `v1.x` keychain entries are **not** automatically migrated into `nexa.db` / `ui-settings.json` / `ProviderSecretVault`; operators upgrading from `v1.x` should re-sign in, re-seed/customize `mapping.yaml`, and use `nexa hssk autofill --online` or avoid re-pushing previously submitted workbooks without checking.

**Verify**: `awk '/^## v2\.0\.0/,/^## v1\.18\.0/' CHANGELOG.md | grep -E "QSettings|ledger\.jsonl|ms-playwright|_internal|hssk-core"` → no output (exit 1).

### Step 2: Clarify unsupported `update` flags in `README.md` and `AGENTS.md`

1. In `README.md:119, 123`: annotate `--update` and `nexa hssk update` clearly (e.g. `# reserved for future modules with supports_update: true; health-checkup rejects update`).
2. In `AGENTS.md:57, 61`: add the same concise clarification on `nexa hssk template ... [--update]` and `nexa hssk update`.

**Verify**: `grep -n "hssk update" README.md AGENTS.md` → shows the updated annotations.

### Step 3: Add `.env.example` and link it in `README.md`

1. Create `.env.example` at the repository root containing commented defaults for all **24** `NEXA_*` / `NEXA_HTTP_*` / `NEXA_HSSK_*` variables matching `crates/nexa-platform/src/{config.rs, http.rs}` and `crates/nexa-tool-hssk/src/config.rs` (zero real secrets or clinic URLs/usernames!).
2. Reference `.env.example` in `README.md:127-130`.

**Verify**: `grep -cE '^#?[[:space:]]*NEXA_' .env.example` → `24` (or `>= 24`), and `git status --short` shows only the 5 in-scope files.

## Test plan

Not applicable — documentation/config-template only. Verify exact variable names against `config.rs`/`http.rs` and confirm no secret values appear anywhere.

## Done criteria

- [ ] `CHANGELOG.md` `v2.0.0` section accurately describes Nexa v2.0.0 and explicitly states `v1.x` files/ledgers/settings are NOT auto-migrated
- [ ] `CHANGELOG.md` lines `27..` (`v1.18.0` and earlier) are byte-identical (`git diff CHANGELOG.md`)
- [ ] `README.md` and `AGENTS.md` clarify that `health-checkup` does not support `update`
- [ ] `.env.example` exists at repo root documenting all 24 `NEXA_*` / `NEXA_HSSK_*` variables with zero real secrets
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row for `027` updated to `DONE`

## STOP conditions

Stop and report back (do not improvise) if:
- Any excerpt in "Current state" does not match live files at `461e4c2`.
- You find an additional `NEXA_*` env var in `crates/` not listed above — verify via `grep -rn "NEXA_" crates/` and include it accurately in `.env.example`.

## Maintenance notes

- Whenever a new `NEXA_*` env var or a new tool's `NEXA_<TOOL>_*` prefix is added, update `.env.example` in the same PR.
- If a future HSSK module adds `supports_update: true`, update `README.md` and `AGENTS.md` to name that module.
