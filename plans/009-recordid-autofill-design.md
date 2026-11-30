# Plan 009: Design — auto-fill "Mã hồ sơ" (medicalRecordId) for update/delete workbooks

> **Executor instructions**: This is a **design/spike plan — you must not modify any
> source code**. Your only deliverable is a design document at
> `plans/designs/009-recordid-autofill.md` (plus the status row update in
> `plans/README.md`). Follow the investigation steps, answer every open question with
> evidence (`file:line`), and end with a single recommendation. If anything in "STOP
> conditions" occurs, stop and report — do not improvise.
>
> **Drift check (run first)**: `git diff --stat 8b467af..HEAD -- src/hssk/pipeline/ledger.py src/hssk/excel src/hssk/report.py src/hssk_gui/guide_dialog.py`
> If any of these changed since this plan was written, compare the "Current state"
> excerpts against the live code before proceeding; on a mismatch, treat it as a STOP
> condition.

## Status

- **Priority**: P2
- **Effort**: S (design only — the build it specifies is likely M and becomes a later plan)
- **Risk**: LOW (no code changes)
- **Depends on**: none
- **Category**: direction
- **Planned at**: commit `8b467af`, 2026-07-11

## Why this matters

The app has three run modes — Create, Update, Delete — but Update and Delete both
require a `medicalRecordId` ("Mã hồ sơ") column that the operator must fill **by hand,
one record at a time**. The in-app user guide says so explicitly: *"You still fill in
each record's id in Excel"*. Yet the tool already knows most of these ids: every
successful create is recorded in the local ledger **with its record id**, and every
run report (`results.xlsx`) carries a `recordId` column. Auto-filling the column from
data the tool already holds would remove the highest-friction manual step in the
update/delete workflow for the target users (clinic staff who are not comfortable
cross-referencing spreadsheets). This plan produces the design: which mechanism, what
UX, what the edge cases are — not the implementation.

## Current state

Repo: a Python 3.12 desktop app (PySide6 GUI + CLI) that bulk-pushes health-checkup
Excel rows to hososuckhoe.com.vn. Engine in `src/hssk/` (pure, no UI imports), GUI in
`src/hssk_gui/`. All user-facing GUI strings go through `i18n.tr(key)` (flat VI/EN
dict in `src/hssk_gui/i18n.py`, Vietnamese default). Engine messages are typed
(`MessageCode` in `src/hssk/events.py`), never bare English strings.

Relevant files:

- `src/hssk_gui/guide_dialog.py` — bilingual user guide. Lines 135–141 (EN) document
  the manual step this design would remove:

  ```
  guide_dialog.py:137  Update mode reads
  <code>medicalRecordId</code> (the <b>Mã hồ sơ</b> column) from a small extra mapping file,
  <code>mapping.update.yaml</code>, that the tool creates and merges automatically — so update
  templates already include the column. You still fill in each record's id in Excel; ...
  ```

  The Vietnamese mirror is around lines 298–305 ("Bạn vẫn cần điền mã hồ sơ của từng
  bản ghi vào Excel").

- `src/hssk/pipeline/ledger.py` — append-only JSONL ledger of processed rows, keyed by
  `(identifier, exam-date)`. **Crucially it stores the created record id**:

  ```python
  # ledger.py:72
  def record_id(self, key: str) -> Any:
      return self._done.get(key)

  # ledger.py:86
  def mark_done(self, key: str, record_id: Any) -> None:
      self._done[key] = record_id
      self._append({"key": key, "recordId": record_id, "ts": time.time()})
  ```

  The key is built from the **Excel identifier value** (the "Mã định danh" CCCD /
  insurance number as typed in the sheet, not the server-side
  `medicalIdentifierCode`) plus the coerced exam date — see
  `src/hssk/pipeline/runner.py:414`:

  ```python
  key = Ledger.make_key(identifier, coerced.exam_date)
  ```

  where `identifier`/`exam_date` come from `coerce_row` in `src/hssk/excel/coerce.py`
  (`RowResult.identifier`, `RowResult.exam_date` property at `coerce.py:66`). This
  means: **re-reading the same workbook through `read_rows` + `coerce_row` reproduces
  the exact ledger keys**, so a ledger-based fill is deterministic.

- `src/hssk/report.py` — writes `results.xlsx` / `results.csv` / `events.jsonl` per
  run; row columns include `recordId` (`_COLUMNS` at `report.py:17`). An alternative
  data source to the ledger, but scoped to one run.

- `src/hssk/excel/template.py` — generates blank templates; `hssk template --update`
  adds the "Mã hồ sơ" column. The update overlay mapping is
  `config/mapping.update.example.yaml` (seeded to the user's
  `mapping.update.yaml`); delete mode reuses the same column via
  `filter_for_delete` in `src/hssk/mapping.py`.

- `src/hssk/api/records.py` — the only record APIs implemented are
  `fetch_detail(client, medical_record_id)` (needs the id already), `update`, and
  `delete`. **There is no known "list records for a patient" endpoint in the
  codebase** — a server-side lookup would require discovering an undocumented
  endpoint first.

Safety invariants that constrain any design (from `CLAUDE.md`, treat as product
requirements): all HTTP goes through the throttled sequential `ApiClient`; never add
concurrency or extra server load lightly; dry-run defaults; PII never committed —
generated workbooks contain patient data and must live where the user chooses or
under the platformdirs data dir, never in the repo.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Tests (read-only sanity while investigating) | `.venv/bin/pytest -q` | all pass |
| Search | `grep -rn <pattern> src/` | n/a |

No build/lint gates — this plan changes no source code.

## Scope

**In scope** (the only files you may create/modify):
- `plans/designs/009-recordid-autofill.md` (create)
- `plans/README.md` (status row only)

**Out of scope**: every file under `src/`, `tests/`, `config/`. Do not prototype in
the tree. Do not call the production API.

## Git workflow

- Branch: none needed (design doc only) — or `advisor/009-recordid-autofill-design`
  if the operator prefers PR review of designs; previous design plan 006 was
  delivered as a doc in `plans/designs/`.
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Verify the key-reproducibility claim

Read `src/hssk/pipeline/runner.py` (the `process_row` closure inside `run`, ~lines
407–433) and `src/hssk/excel/coerce.py` (`coerce_row`, `RowResult.identifier`,
`RowResult.exam_date`). Confirm in writing (with line numbers) that feeding the same
workbook row through `read_rows` + `coerce_row` yields the same
`Ledger.make_key(...)` the create run used. Note anything that could break the match
(e.g. a row whose exam date cell was since edited → different key → no ledger hit).

**Verify**: your design doc's "Feasibility" section cites the exact lines.

### Step 2: Evaluate the three candidate mechanisms

Compare, with honest trade-offs:

- **Option A — ledger-based fill (expected winner).** A new engine helper (sketch:
  `hssk/excel/fill_ids.py`) that reads an update/delete workbook, coerces each row,
  looks up `ledger.record_id(key)`, and writes a copy with "Mã hồ sơ" filled;
  unmatched rows left blank and reported per-row. Offline, zero server load, covers
  every record this machine ever created. Weaknesses to analyze: ledger is
  per-machine (records created elsewhere or via the website won't match); rows
  whose identifier/exam-date was edited won't match; delete-mode's minimal 2-column
  workbook has **no exam-date column**, so keys can't be computed from it — the
  design must say how delete workbooks get ids (likely: fill an *update-shaped*
  workbook, or generate the delete workbook *from* the ledger/report instead of
  filling one).
- **Option B — post-run export.** After a create run, offer "Save an update-ready
  workbook" built from `RunSummary.outcomes` (`row_index` → `record_id`) plus the
  source file. Simpler, but only covers the latest run and requires the operator to
  act at the right moment.
- **Option C — server lookup.** Requires discovering an undocumented
  list-records-by-patient endpoint and adds real API traffic. Given the safety
  invariants and that A needs no network at all, C should almost certainly be
  **rejected** in the design — say so explicitly with reasoning.

**Verify**: doc contains a comparison table + a single recommendation.

### Step 3: Specify the recommended option

For the recommendation (presumably A, possibly A+B): where the code lives (engine
module, UI-free, mirroring how `maintenance.py` backs the GUI purge action); the GUI
entry point (menu placement, i18n key names following the `btn_*`/`msg_*`/`dlg_*`
conventions in `src/hssk_gui/i18n.py`); CLI parity (a `hssk fill-ids` subcommand or
`hssk template` flag — the CLI exists for debugging the same engine); how unmatched
rows are reported (typed `MessageCode`, per CLAUDE.md's "never a bare English
string" rule); PII handling (output goes where the input file lives or a
user-chosen path — never the repo); and a test outline (which existing test files
the build plan should pattern on, e.g. `tests/test_template.py`,
`tests/test_ledger.py`).

**Verify**: doc has sections Feasibility / Options / Recommendation / UX & i18n /
Edge cases / Open questions / Build-plan outline.

### Step 4: Update the index

Set plan 009's status in `plans/README.md` to
`DONE — design delivered (plans/designs/009-recordid-autofill.md), awaiting approval`.

## Test plan

None — no code. The design must instead contain the *build plan's* test outline.

## Done criteria

- [ ] `plans/designs/009-recordid-autofill.md` exists with all sections from Step 3
- [ ] Every factual claim in it carries a `file:line` citation
- [ ] Option C's rejection (or acceptance) is explicit and reasoned
- [ ] The delete-workbook (no exam-date column) problem has a stated answer
- [ ] `git status` shows no modified files outside `plans/`
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:

- `ledger.py` no longer stores record ids (`mark_done` signature changed) — the
  design's core premise is gone.
- You find an existing implementation of id auto-fill anywhere in `src/` (search
  `grep -rn "fill" src/hssk` first) — the finding is stale.
- You are tempted to write prototype code under `src/` — that is the next plan's
  job, not this one's.

## Maintenance notes

- The eventual build interacts with plan 010 (failed-rows workbook) — both write
  operator-facing Excel derived from run data; the design should name a shared home
  if one emerges naturally, but must not require 010.
- The ledger is currently create-mode-only; updates/deletes never write it
  (intentional — re-running an update with corrected data must work). The design
  must not propose ledger writes from update/delete mode.
