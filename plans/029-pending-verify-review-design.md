# Plan 029: Design an operator review workflow for PENDING_VERIFY creates before retry

> **Executor instructions**: This is a **design/spike plan**, not a build plan.
> The deliverable is a written design document plus answered/open questions —
> **no production code changes**. Follow the steps, honor the STOP conditions,
> and when done update the status row for `029` in `plans/README.md` —
> unless a reviewer dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat 461e4c2..HEAD -- crates/nexa-platform/src/storage/mod.rs crates/nexa-platform/src/storage/sqlite.rs crates/nexa-batch/src/runner.rs crates/nexa-tool-hssk/src/services/batch.rs crates/nexa-tool-hssk/src/services/autofill.rs crates/nexa-cli/src/tools/hssk.rs crates/nexa-gui/src/tools/hssk/batch_workspace.rs crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs`
> If any of these files changed (for example from Plans `022` or `025`), read the
> updated regions before designing on top of them.

## Status

- **Priority**: P2
- **Effort**: S–M (coarse — design/spike first; the build, if approved, becomes a separate numbered plan)
- **Risk**: LOW for this design step (`MED` for the eventual build because resolving pending entries affects duplicate-create prevention)
- **Depends on**: `plans/022-patient-matching-tx-safety-and-profile-guard.md` (conceptual — builds on Plan `022`'s `UncertainOutcome` -> `PendingVerify` contract; the design document can be written before or after `022` lands)
- **Category**: direction (design/spike)
- **Planned at**: commit `461e4c2`, 2026-12-06

## Why this matters

Nexa's write-ahead dedup ledger (`crates/nexa-platform/src/storage/sqlite.rs:24-35`, `crates/nexa-batch/src/runner.rs:605-688`) deliberately marks every live create `pending` in SQLite (`PRAGMA synchronous = FULL`) *before* `execute_send` and upgrades it to `done` *only* on confirmed success. Under Plan `022`, uncertain outcomes (read timeout, `resp.text()` failure, HTTP 5xx post-send, or HTTP 200 HTML) also stay `pending` instead of retrying blindly.

Today, operators only have a coarse all-or-nothing toggle to recover from `pending` rows: CLI `--retry-pending` (`crates/nexa-cli/src/tools/hssk.rs:886`) or the GUI *Retry pending* checkbox (`crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs:521-528`). Operators cannot inspect *which* rows are `pending`, when they were sent, or whether a matching checkup already exists on `hososuckhoe.com.vn`. If 1 of 3 pending rows actually committed before a network drop, enabling *Retry pending* creates a duplicate permanent health-checkup record on the portal.

## Current state

- `crates/nexa-platform/src/storage/mod.rs:124-155` & `sqlite.rs:24-35` — `ledger_entries` schema (`namespace, dedup_key, state, entity_id, record_id, updated_at` with `PRIMARY KEY (namespace, dedup_key) WITHOUT ROWID`) and `StateStore` methods (`get_state`, `has_pending`, `mark_pending`, `mark_done`, `lookup_record_id`, `lookup_unique_record_id_by_prefix`, `reset_namespace`). Currently there is no `list_pending(namespace)` or `clear_pending_entry(namespace, dedup_key)`.
- `crates/nexa-batch/src/runner.rs:475-484` — skips `LedgerState::Pending` rows with `RowStatus::PendingVerify` whenever `opts.retry_pending == false`.
- `crates/nexa-tool-hssk/src/services/batch.rs:514-519` — exposes only boolean `has_pending_ledger(&self, module_id)`.
- `crates/nexa-tool-hssk/src/services/autofill.rs:276-301` — already queries `resolve_patient` + `MEDICAL_RECORDS_GET_ALL_PATH` sequentially via `ThrottledApiClient` to check existing checkups by `patientId` + `examinationDate`.
- `crates/nexa-cli/src/tools/hssk.rs:886` & `crates/nexa-gui/src/tools/hssk/batch_workspace.rs` — expose `retry_pending` boolean only.
- **Safety & privacy constraints to preserve**:
  - Secrets and real patient PII must stay out of `nexa.db` (`SECURITY.md:59`, `AGENTS.md` Safety Invariant #6/#7). Note `dedup_key` is already stored as `<identifier>|<DD/MM/YYYY>`; avoid adding full names or clinical payloads to `ledger_entries`.
  - Any online portal cross-check MUST use sequential `ThrottledApiClient` (`&mut self`) and hold per-tool `RunLock` (`locks/hssk.lock`) during both online verification and ledger mutations.
  - Never auto-mark `done` or auto-retry without explicit operator confirmation.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Read-only exploration | `grep -rn "PendingVerify\|retry_pending\|has_pending" crates/` | inspect all touchpoints |
| Sanity check | `git status --short` | only files under `plans/` added/modified |

## Scope

**In scope** (files you may create/modify):
- `plans/designs/029-pending-verify-review.md` (create — the design deliverable)
- `plans/README.md` (update status row for `029`)

**Out of scope** (do NOT touch):
- ALL Rust source files, Cargo manifests, tests, docs outside `plans/`, or `tests/golden/` — this plan makes zero code changes.

## Git workflow

- Branch: `advisor/029-pending-verify-review-design` (or direct commit to `plans/` if preferred)
- Commit style: `docs: design operator review workflow for PENDING_VERIFY creates`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Read all pending-ledger touchpoints

Read in full or relevant ranges:
1. `crates/nexa-platform/src/storage/mod.rs:119-160` and `crates/nexa-platform/src/storage/sqlite.rs:20-268`
2. `crates/nexa-batch/src/runner.rs:460-500` and `:604-690`
3. `crates/nexa-tool-hssk/src/services/batch.rs:505-525` and `crates/nexa-tool-hssk/src/services/autofill.rs:275-305, 523-552`
4. `crates/nexa-gui/src/tools/hssk/controllers/batch_job.rs:520-560` and `batch_workspace.rs` (search `has_pending_verify` and `retry_pending` banners/controls)

**Verify**: You can cite exact `file:line` references for every existing pending-state producer, storage method, and UI banner/checkbox.

### Step 2: Write `plans/designs/029-pending-verify-review.md`

Start the document with:
`Status: awaiting maintainer decision — if approved, a build plan should be added to plans/ as the next number.`

Cover all 7 sections thoroughly:
1. **Failure Modes & Scope**: enumerate every path leaving `LedgerState::Pending` (mid-request crash/kill, Plan `022` `UncertainOutcome` from read timeout / `resp.text()` error / 5xx / HTTP 200 HTML, `AuthExpired` / `RateLimited` mid-send, deterministic HTTP 4xx/500 after `mark_pending`).
2. **Data Model & `StateStore` Contract**: evaluate whether `ledger_entries` v1 columns (`namespace, dedup_key, state, entity_id, record_id, updated_at`) suffice vs adding non-PII diagnostic metadata (e.g. `last_run_id`, `last_error_summary` via `PRAGMA user_version = 2`), keeping patient names/clinical data strictly out of SQLite; specify `list_pending(&self, namespace: &str)`, `resolve_pending_done(...)`, and `clear_pending_entry(...)`.
3. **Optional Read-Only Portal Cross-Check**: design an opt-in throttled check reusing `resolve_patient` + paginated `MEDICAL_RECORDS_GET_ALL_PATH` (matching `autofill.rs` + Plan `025`'s full-page safety) to report advisory status (*"Found 1 matching checkup on YYYY-MM-DD (ID …)"* / *"No matching checkup found"* / *"Ambiguous or incomplete"*). State clearly that portal checks are strictly **advisory** and never auto-mutate `ledger_entries`.
4. **Operator UX (GUI + CLI)**:
   - GUI: trigger from the existing `has_pending_verify` warning banner / checkbox area in `BatchWorkspaceView`; display pending `(dedup_key, updated_at, optional workbook row match, optional portal cross-check badge)` and per-row explicit actions (*Mark Done (Confirmed on portal)* vs *Clear Pending (Allow Retry)*), requiring a Cancel-focused confirmation modal and `RunLock` acquisition on commit.
   - CLI: `nexa hssk pending list [--verify-online] [--input <XLSX>]` and `nexa hssk pending resolve --key <KEY> (--mark-done [--record-id <ID>] | --allow-retry) [--yes]`.
5. **Safety Invariants & Interaction with `--retry-pending`**: explain how `RunLock` guards pending resolution, why `--retry-pending` should either warn when unreviewed `pending` rows exist or stay as an explicit override, and how `nexa tools reset` continues to preserve `ledger_entries`.
6. **Test Plan Sketch**: SQLite `user_version` migration + `list_pending` / `clear_pending_entry` tests (`storage_tests.rs`), `wiremock` online cross-check tests (`services_tests.rs`), and GUI state-machine tests.
7. **Open Questions for Maintainer**: list genuine product decisions (e.g. schema v2 migration vs v1-only columns; keep blind `--retry-pending` vs require review/confirmation; cross-check matching tolerance when `patient_id` isn't cached yet).

**Verify**: All 7 sections exist and every code citation matches a file you read.

### Step 3: Update `plans/README.md`

Update the status row for `029` in `plans/README.md` to `DONE (design delivered — awaiting decision)`.

**Verify**: `git status --short` shows only `plans/designs/029-pending-verify-review.md` and `plans/README.md`.

## Test plan

Not applicable — design/spike plan only, zero code changes.

## Done criteria

- [ ] `plans/designs/029-pending-verify-review.md` exists with header `Status: awaiting maintainer decision...` and all 7 Step-2 sections
- [ ] Every `file:line` reference in the design doc was directly verified from source files
- [ ] Zero files outside `plans/` were created or modified (`git status --short`)
- [ ] `plans/README.md` status row for `029` updated

## STOP conditions

Stop and report back if:
- Any in-scope file has already implemented `list_pending` or a pending-review UI since `461e4c2`.
- You are tempted to write Rust code or SQL migrations — STOP; this is strictly a design deliverable.

## Maintenance notes

- Even if deferred, `plans/designs/029-pending-verify-review.md` documents the exact `PendingVerify` recovery semantics behind `--retry-pending` and Plan `022`'s `UncertainOutcome` state.
