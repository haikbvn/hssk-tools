# Plan 006: Design an opt-in automatic retention purge for run reports (PII minimization)

> **Executor instructions**: This is a **design/spike plan**, not a build plan.
> The deliverable is a written design document plus answered/open questions —
> **no production code changes**. Follow the steps, honor the STOP conditions,
> and when done update the status row for this plan in `plans/README.md` —
> unless a reviewer dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat 3443084..HEAD -- src/hssk/maintenance.py src/hssk/config.py src/hssk_gui/main_window.py src/hssk_gui/preferences_dialog.py src/hssk_gui/settings.py src/hssk_gui/app.py`
> If these files changed since this plan was written, read the changed regions
> before designing on top of them.

## Status

- **Priority**: P3
- **Effort**: S–M (coarse — design first; the build, if approved, is a separate plan)
- **Risk**: MED for the eventual feature (automatic deletion of operator data), LOW for this design step
- **Depends on**: none
- **Category**: direction (design/spike)
- **Planned at**: commit `3443084`, 2026-07-10

## Why this matters

Every batch writes a `run-<stamp>/` folder containing patient PII (`results.xlsx`, raw `search_response_row_N.json` dumps, dry-run payloads). Retention exists — `Settings.output_retention_days`, default 90 — but is enforced **only** via the manual File → "Purge old reports…" action; non-technical clinic operators will never run it, so PII accumulates on clinic disks indefinitely. The machinery for a launch-time, opt-in purge already exists end to end; what's missing is a product decision and a small amount of wiring. **This deliberately revisits a documented decision**: CLAUDE.md and `maintenance.py`'s docstring both state deletion is "never automatic" — the design's job is to propose the safest way to change that stance (opt-in, default OFF, visible summary), not to sneak past it. The maintainer decides; this plan produces the decision document.

## Current state (all verified at the planned-at commit)

- `src/hssk/maintenance.py` (51 lines) — `find_old_runs(base, retention_days, *, now=None)` (non-positive days → returns nothing, i.e. retention disabled) and `purge_runs(paths) -> int` (best-effort rmtree, skips locked dirs). Docstring: "Deletion is **never automatic**…". Only touches `run-*` dirs directly under `base`.
- `src/hssk_gui/main_window.py:339-361` — `_purge_old_reports`: computes `base` the same way the runner does, calls `find_old_runs(base, s.output_retention_days)`, asks a Yes/No `QMessageBox` (No is default), then `purge_runs`, then shows a `msg_purge_done` banner. Existing i18n keys: `msg_purge_none`, `dlg_purge_title`, `msg_purge_confirm`, `msg_purge_done`.
- `src/hssk/config.py:46-48` — `output_retention_days: int = 90` with the comment "Retention is never enforced automatically — see maintenance.py."
- `src/hssk_gui/settings.py` — `UiSettings`, a QSettings wrapper holding GUI-only preferences (e.g. `language`, `dry_run`, `check_updates`, `delay`); the natural home for the opt-in flag (it's a GUI behavior, not an engine knob).
- `src/hssk_gui/preferences_dialog.py` (507 lines) — run-defaults + record-defaults tabs; where the toggle would live.
- `src/hssk_gui/app.py` — `main()`: consent gate → `MainWindow`; `main_window.py` `_start_update_check` shows how launch-time background work is kicked off today.
- CLAUDE.md (repo root) — states the manual-only invariant; must be updated if the feature ships.
- `tests/test_maintenance.py` — existing tests with injected `now` and touched mtimes; the pattern any new engine-side tests would follow.

## Commands you will need

| Purpose | Command | Expected on success |
|---------|---------|---------------------|
| Read-only exploration | `grep -rn "purge\|retention" src/ tests/ CLAUDE.md` | orient yourself |
| Sanity (nothing broken by you) | `git status` | only new files under `plans/` |

## Scope

**In scope** (files you may create):
- `plans/designs/006-auto-retention.md` (create — the deliverable)

**Out of scope** (do NOT touch):
- ALL source code, tests, CLAUDE.md, i18n tables — this plan changes no behavior. The build happens later, from the approved design, as a new numbered plan.

## Git workflow

- Branch: not required (single new markdown file); if the repo owner prefers, `advisor/006-auto-retention-design`.
- Commit style: `docs: design for opt-in automatic report retention`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Read the touchpoints

Read, in this order: `src/hssk/maintenance.py` (whole file), `src/hssk_gui/main_window.py:331-361`, `src/hssk/config.py:22-58`, `src/hssk_gui/settings.py` (whole file), the Preferences run-defaults tab in `preferences_dialog.py`, and `tests/test_maintenance.py`. Note how `_purge_old_reports` computes `base` (`(s.data_dir / "output") if s.data_dir else output_dir()`) — the design must reuse this exact computation, not reinvent it.

**Verify**: you can state, in the design doc, why the toggle belongs in `UiSettings` (GUI-owned, per-machine) rather than engine `Settings` (env-overridable engine knobs) — or argue the opposite with evidence.

### Step 2: Write the design document

Create `plans/designs/006-auto-retention.md` covering, at minimum:

1. **Behavior**: on GUI launch, if the opt-in flag is set, silently compute `find_old_runs(base, output_retention_days)`; if non-empty, `purge_runs` and show a **non-modal** one-line banner ("Removed N report folders older than D days" — new i18n keys, both languages). No confirmation dialog on the automatic path (that's what opt-in means), but the manual menu action stays untouched.
2. **Default**: OFF. Turning it ON happens in Preferences with explicit wording about what will be deleted; specify the exact vi/en strings.
3. **Safety rails**: never runs mid-batch (launch-time only, before any worker starts); reuses `find_old_runs`'s `run-*`-dirs-only guarantee; a `retention_days <= 0` setting disables it even when the flag is on (already `find_old_runs`' behavior); what happens on first-enable when 200 old folders exist (recommend: show the manual confirm dialog once at enable time, then silent thereafter — or argue otherwise).
4. **Where the code goes**: proposed call site (in `MainWindow.__init__` after UI construction vs `app.main` before window show — recommend one, with the threading implication: `purge_runs` does synchronous `rmtree`; decide whether that needs a worker given typical folder counts, referencing the `WorkerHandle` pattern in `worker_thread.py` if so).
5. **Docs to update**: the two "never automatic" statements (CLAUDE.md, `maintenance.py` docstring) and `config.py:46-48`'s comment — quote their current text and the proposed replacement ("never enforced automatically **unless the operator opts in via Preferences**").
6. **Test plan sketch**: launch-with-flag purges / launch-without-flag doesn't / mid-batch never; which existing test files they extend (`test_maintenance.py`, `test_gui_prefs.py`).
7. **Open questions for the maintainer**: enumerate anything genuinely undecidable from the code (e.g. should the CLI get the same behavior? should the summary banner link to the reports root?).

**Verify**: every section above exists in the doc; every code reference in it carries a `file:line` that you confirmed by reading.

### Step 3: Record the decision hook

Add one line to the design doc's header: "Status: awaiting maintainer decision — if approved, a build plan should be added to `plans/` as the next number." Update `plans/README.md`: this plan's status → `DONE (design delivered — awaiting decision)`.

**Verify**: `git status` shows only `plans/designs/006-auto-retention.md` and `plans/README.md` changed/added.

## Test plan

Not applicable — no code changes. The design itself contains the test-plan sketch (Step 2.6).

## Done criteria

- [ ] `plans/designs/006-auto-retention.md` exists and covers all 7 Step-2 sections
- [ ] It quotes the current "never automatic" text from all three locations (CLAUDE.md, `maintenance.py`, `config.py`) with proposed replacements
- [ ] No file outside `plans/` was modified (`git status`)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back if:

- `maintenance.py` or `_purge_old_reports` has materially changed since the planned-at commit (someone may already be building this).
- You find an existing setting or hidden flag that already enables automatic purging (search `HSSK_` env handling and `UiSettings`) — the premise would be wrong.
- You are tempted to "just implement it since it's small" — that is explicitly out of scope; the maintainer has a documented contrary decision on record.

## Maintenance notes

- The design should age well even if rejected: it doubles as the written rationale for *why* deletion stays manual, closing the loop on the audit finding either way.
- If approved and built, `support_bundle.py` needs no change (it never includes run dirs), but the CHANGELOG entry must call out the new deletion behavior prominently — operators must not be surprised by disappearing reports.
