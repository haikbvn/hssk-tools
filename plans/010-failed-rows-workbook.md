# Plan 010: Write a fix-and-rerun `failed_rows.xlsx` alongside every run report

> **Executor instructions**: Follow this plan step by step. Run every verification
> command and confirm the expected result before moving to the next step. If anything
> in the "STOP conditions" section occurs, stop and report — do not improvise. When
> done, update the status row for this plan in `plans/README.md` — unless a reviewer
> dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat 8b467af..HEAD -- src/hssk/report.py src/hssk/pipeline/runner.py src/hssk/events.py src/hssk_gui/i18n.py src/hssk_gui/render.py tests/test_report.py`
> If any in-scope file changed since this plan was written, compare the "Current
> state" excerpts against the live code before proceeding; on a mismatch, treat it as
> a STOP condition. (Note: `src/hssk_gui/i18n.py` has known uncommitted local edits
> around the `about_body` key — those are unrelated; only stop if the *message-key
> regions you touch* differ.)

## Status

- **Priority**: P2
- **Effort**: M
- **Risk**: LOW-MED (adds a file to run output; must not disturb the byte-stable
  existing reports or the engine/GUI boundary)
- **Depends on**: none
- **Category**: direction
- **Planned at**: commit `8b467af`, 2026-07-11

## Why this matters

After a batch, rows that failed (`INVALID`, `NO_PATIENT`, `MULTI_MATCH`, `FAILED`)
must be fixed in the **source** Excel and re-run — the in-app guide's recovery story
is "fix the issue and Start again" (the ledger skips already-sent rows). But the run
report (`results.xlsx`) contains only row number, identifier, status and message —
**not the row's data** — so a clinic operator must cross-reference row numbers
between two spreadsheets by hand to find and fix each failure. This plan makes every
run that has fixable failures also write `failed_rows.xlsx`: the failed rows'
**original columns** (same headers, ready to fix and feed straight back into the
tool) plus `status` / `message` / `warnings` columns explaining each failure. The
project owner has previously asked for problem-focused surfaces (the validation
table shows only problem rows), so this matches established product direction.

## Current state

Repo: Python 3.12 desktop app; engine `src/hssk/` (pure, **no Qt/print**), GUI
`src/hssk_gui/` (PySide6), CLI `src/hssk/cli.py`. Engine→frontend messages are typed:
a new engine message needs a `MessageCode` in `src/hssk/events.py`, a `render_en`
branch there, and `msg_<CODE>` vi+en keys in `src/hssk_gui/i18n.py` — never a bare
English string. `tests/test_gui_i18n.py` enforces vi/en key parity.

- `src/hssk/report.py` — writes the per-run reports. Current shape:

  ```python
  # report.py:17
  _COLUMNS = ["row", "identifier", "status", "patientId", "recordId",
              "message", "warnings", "timestamp"]

  # report.py:51
  def write_report(run_dir: Path, outcomes: Iterable[RowOutcome], *, dry_run: bool) -> Path:
  ```

  It writes `results.csv` (utf-8-sig), `results.xlsx` (openpyxl `Workbook`), and
  `events.jsonl`. Follow its style for the new writer.

- `src/hssk/pipeline/runner.py:376` — the single call site, at the end of the shared
  batch skeleton `_run_batch` (which serves create/update/delete):

  ```python
  report_mod.write_report(run_dir, outcomes, dry_run=dry_run)
  return summary
  ```

  `_run_batch` reads the workbook once near its top via
  `rows = read_rows(input_path, mapping)` — `read_rows`
  (`src/hssk/excel/reader.py:25`) returns `list[tuple[int, dict[str, Any]]]` of
  `(excel_row_number, {header: value})`, and those `excel_row_number`s are exactly
  the `RowOutcome.row_index` values. So the raw data for every outcome is already
  in memory at the call site — **do not re-read the file**.
  ⚠️ Locate the actual `read_rows` call and the local variable name inside
  `_run_batch` yourself before editing (it is above line 376; the variable may not
  be literally `rows`).

- `src/hssk/pipeline/results.py:17` — the `Status` enum. The "fixable failure" set
  for this plan is exactly:
  `{Status.INVALID, Status.NO_PATIENT, Status.MULTI_MATCH, Status.FAILED}`.
  Excluded on purpose: `PENDING_VERIFY` (its recovery is verify-then-retry, not
  edit-the-row — see plan 011), `SKIPPED_ALREADY`, `AUTH_EXPIRED` / `RATE_LIMITED`
  (batch-level aborts), and all success statuses.

- `RowOutcome` (`results.py:30`) fields you need: `row_index`, `status`,
  `.message` property (byte-stable English), `.warning_texts`.

- `src/hssk/excel/reader.py:56` — note `zip(headers, values, strict=False)`: row
  dicts can be *ragged* (a short row omits trailing headers). The new writer must
  therefore build its header row as the **union of keys across included rows,
  preserving first-seen order** — not assume every row dict has every header.

- Vietnamese data is pervasive: any JSON written must keep `ensure_ascii=False`;
  cell values are written as-is (openpyxl handles unicode).

- PII: run dirs already hold patient PII (`results.xlsx`, `search_response_*.json`)
  and are gitignored, covered by the retention purge, and excluded from support
  bundles — `failed_rows.xlsx` inherits all of that by living in `run_dir`. Do not
  add it to `support_bundle.py`'s collection.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Tests | `.venv/bin/pytest -q` | all pass (≈490+, exit 0) |
| One file | `.venv/bin/pytest tests/test_report.py -q` | all pass |
| Lint | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | exit 0 |
| Types | `.venv/bin/mypy` | exit 0, no errors |

## Scope

**In scope** (the only files you should modify/create):
- `src/hssk/report.py` — new `write_failed_rows(...)` function
- `src/hssk/pipeline/runner.py` — one call after `write_report` + one log event
- `src/hssk/events.py` — new `MessageCode.LOG_FAILED_ROWS` + `render_en` branch
- `src/hssk_gui/i18n.py` — `msg_LOG_FAILED_ROWS` vi+en keys
- `tests/test_report.py`, `tests/test_pipeline.py`, `tests/test_events.py` — tests

**Out of scope** (do NOT touch, even though they look related):
- `src/hssk_gui/main_window.py` / `results_panel.py` — the GUI already surfaces
  `LogEvent`s in its log pane and the report path in the end-of-run message; no new
  UI is needed and `main_window.py` has unrelated uncommitted local edits.
- `src/hssk/support_bundle.py` — its exclusions must stay as they are.
- The existing `results.xlsx`/`results.csv`/`events.jsonl` formats — byte-stable,
  pinned by tests; do not change `_COLUMNS` or `write_report`'s output.
- `src/hssk/excel/reader.py` — do not "fix" the ragged-row zip here.

## Git workflow

- Branch: `advisor/010-failed-rows-workbook` (matches prior advisor branches, e.g.
  `advisor/008-stepper-separator-theming`).
- Conventional-commit style, e.g. `feat: write fix-and-rerun failed_rows.xlsx per run`
  (repo examples: `feat: opt-in launch-time purge of old report folders (#38)`).
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Add `write_failed_rows` to `src/hssk/report.py`

Signature:

```python
FIXABLE_STATUSES = frozenset({Status.INVALID, Status.NO_PATIENT,
                              Status.MULTI_MATCH, Status.FAILED})

def write_failed_rows(
    run_dir: Path,
    outcomes: Iterable[RowOutcome],
    raw_rows: dict[int, dict[str, Any]],   # excel_row_number -> {header: value}
) -> Path | None:
```

Behavior: select outcomes whose `status` is in `FIXABLE_STATUSES` and whose
`row_index` is in `raw_rows`; if none, return `None` and write nothing. Otherwise
write `run_dir / "failed_rows.xlsx"` with openpyxl (match `write_report`'s xlsx
block style): header row = union of the included raw rows' keys in first-seen order,
then three trailing columns `status`, `message`, `warnings` (values:
`outcome.status.value`, `outcome.message`, `"; ".join(outcome.warning_texts)`).
Rows in ascending `row_index`. Import `Status` under `TYPE_CHECKING`? No —
`Status` is needed at runtime for the frozenset; import it normally from
`.pipeline.results` (check for import cycles: `report.py` currently imports
`RowOutcome` only under `TYPE_CHECKING`; `results.py` does not import `report.py`,
so a runtime import is safe — verify with the test run).

**Verify**: `.venv/bin/pytest tests/test_report.py -q` → existing tests still pass
(new tests come in Step 4).

### Step 2: Add the typed message

In `src/hssk/events.py`: add `LOG_FAILED_ROWS` to `MessageCode` (match the naming of
existing `LOG_*` codes) and a `render_en` branch producing exactly:
`f"{n} failed row(s) written to failed_rows.xlsx for fix-and-rerun"` with param
`{"n": n}` (follow the existing `render_en` branch style precisely — open the file
and copy an adjacent `LOG_*` branch's structure). In `src/hssk_gui/i18n.py`: add
`msg_LOG_FAILED_ROWS` with an English string matching the intent and a Vietnamese
translation, e.g. vi: `"Đã ghi {n} hàng lỗi vào failed_rows.xlsx để sửa và chạy lại"`,
en: `"{n} failed row(s) written to failed_rows.xlsx — fix and re-run"`. Check how
other `msg_LOG_*` keys are formatted in `i18n.py` and `src/hssk_gui/render.py`
(param interpolation) and match them.

**Verify**: `.venv/bin/pytest tests/test_gui_i18n.py tests/test_events.py -q` → pass
(the i18n parity test will fail if you add only one language — that's the gate).

### Step 3: Call it from `_run_batch`

In `src/hssk/pipeline/runner.py`, immediately after the existing
`report_mod.write_report(run_dir, outcomes, dry_run=dry_run)` (line ~376): build
`raw_by_index = dict(rows)` from the rows list `_run_batch` already read (find its
real variable name), call `write_failed_rows`, and when it returns a path emit
`cb.on_log(LogEvent(MessageCode.LOG_FAILED_ROWS, {"n": <count>}, level="warning"))`
— compute the count as the number of fixable outcomes (have `write_failed_rows`
return `tuple[Path, int] | None`, or count at the call site; pick one and keep the
signature in Step 1 consistent with your choice). This runs for dry-run and commit,
and for all three modes — that is intended (a dry-run's INVALID rows are exactly
what operators fix before committing).

**Verify**: `.venv/bin/pytest tests/test_pipeline.py -q` → pass.

### Step 4: Tests

See Test plan.

**Verify**: `.venv/bin/pytest -q && .venv/bin/ruff check . && .venv/bin/ruff format --check . && .venv/bin/mypy` → all clean.

## Test plan

- In `tests/test_report.py` (pattern on its existing `write_report` tests):
  - happy path: two fixable outcomes + one success → file exists, header union
    correct, 2 data rows, trailing status/message/warnings columns populated;
  - no failures → returns `None`, no file created;
  - ragged rows: one raw row missing a header another has → union header row, blank
    cell for the missing value;
  - Vietnamese content round-trips (diacritics in a cell value).
- In `tests/test_pipeline.py` (pattern on an existing end-to-end dry-run test): a
  batch with an invalid row produces `failed_rows.xlsx` in the run dir and a
  `LOG_FAILED_ROWS` LogEvent; a fully-valid batch produces neither.
- In `tests/test_events.py`: `render_en` branch for the new code (match how other
  codes are pinned; if `tests/golden/vi_messages_golden.json` pins message keys,
  regenerate/extend it the way its header comment instructs — read that file first).

## Done criteria

Machine-checkable. ALL must hold:

- [ ] `.venv/bin/pytest -q` exits 0, including the new tests above
- [ ] `.venv/bin/ruff check .`, `ruff format --check .`, `.venv/bin/mypy` all exit 0
- [ ] `grep -n "LOG_FAILED_ROWS" src/hssk/events.py src/hssk_gui/i18n.py` → hits in both
- [ ] `write_report` output unchanged: `git diff src/hssk/report.py` shows only additions around it (no edits inside `write_report` / `_COLUMNS`)
- [ ] No files outside the in-scope list modified (`git status`)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:

- `_run_batch` does **not** hold the `read_rows` result in a variable that is still
  in scope at the `write_report` call site — the zero-cost data source this plan
  relies on doesn't exist; report what `_run_batch` actually does.
- Importing `Status` into `report.py` at runtime creates an import cycle.
- `tests/golden/vi_messages_golden.json` fails in a way its own instructions don't
  cover — the golden workflow has changed.
- The i18n parity test's expectations conflict with the uncommitted local
  `i18n.py` edits (about-dialog work in flight) — report rather than "fixing" that
  unrelated diff.

## Maintenance notes

- If plan 009's record-id auto-fill ships an "export update workbook" feature, it
  and `write_failed_rows` are siblings (operator-facing xlsx derived from run data);
  consider a shared helper for the header-union logic then, not now.
- Reviewer should scrutinize: the fixable-status set (product decision — is FAILED
  always operator-fixable?), and that `failed_rows.xlsx` never lands in the support
  bundle.
- Deferred on purpose: a GUI button to open `failed_rows.xlsx` directly (the run-dir
  message already gets operators there; add the button only if operators ask).
