# Plan 011: Give the GUI parity with `--retry-pending` (and a real PENDING_VERIFY pill color)

> **Executor instructions**: Follow this plan step by step. Run every verification
> command and confirm the expected result before moving to the next step. If anything
> in the "STOP conditions" section occurs, stop and report — do not improvise. When
> done, update the status row for this plan in `plans/README.md` — unless a reviewer
> dispatched you and told you they maintain the index.
>
> **Drift check (run first)**: `git diff --stat 8b467af..HEAD -- src/hssk/pipeline/ledger.py src/hssk_gui/workers.py src/hssk_gui/main_window.py src/hssk_gui/theme.py src/hssk_gui/i18n.py tests/test_ledger.py`
> If any in-scope file changed since this plan was written, compare the "Current
> state" excerpts against the live code before proceeding; on a mismatch, treat it as
> a STOP condition. (Known: `main_window.py` and `i18n.py` carry uncommitted local
> edits for an About-dialog enhancement — `_show_about` and the `about_body` key.
> Those regions are unrelated to this plan; only stop if the regions *you* touch
> differ from the excerpts below.)

## Status

- **Priority**: P2
- **Effort**: M
- **Risk**: MED (touches the live-push start path; a wrong default could re-send a
  possibly-created record — the design below keeps "skip" as the only default)
- **Depends on**: none
- **Category**: direction (GUI/CLI surface asymmetry)
- **Planned at**: commit `8b467af`, 2026-07-11

## Why this matters

When a commit run is interrupted between sending a create request and hearing the
answer, the write-ahead ledger marker leaves that row **pending**: the next run
flags it `PENDING_VERIFY` instead of silently re-creating a duplicate. The CLI has
the recovery valve — `hssk run --retry-pending`, documented as "only after verifying
on the website that they were NOT created". The GUI has **no equivalent**: a clinic
operator (the actual audience; the CLI exists only for debugging) who hits this
state sees rows stuck at PENDING_VERIFY forever with no in-app way to resolve them.
Bonus paper cut: `theme.py`'s status→color map has no entry for `PENDING_VERIFY`,
so its table pill renders in the muted fallback color, visually identical to
"skipped" — the one status demanding operator attention is the least conspicuous.

## Current state

Repo: Python 3.12 desktop app; engine `src/hssk/` (pure, no Qt), GUI `src/hssk_gui/`
(PySide6). GUI strings go through `i18n.tr(key)` (flat vi/en dict, Vietnamese
default; parity enforced by `tests/test_gui_i18n.py`). GUI jobs run on
`QThread`+worker via `worker_thread.run_in_thread` — do not alter that lifecycle.

- Engine already supports retry; only create-mode accepts it
  (`src/hssk/pipeline/runner.py:392,425`):

  ```python
  def run(..., retry_pending: bool = False) -> RunSummary:
      ...
      if not retry_pending and led.pending(key):
          return RowOutcome(row_index, identifier, Status.PENDING_VERIFY, ...)
  ```

  `run_update` / `run_delete` have no such parameter — never pass it to them.

- CLI wiring to mirror (`src/hssk/cli.py:154,220`):

  ```python
  run_kwargs={"ledger": led, "retry_pending": args.retry_pending},
  ...
  r.add_argument("--retry-pending", action="store_true",
      help="Re-send rows a previous interrupted run left in 'pending' state "
           "(only after verifying on the website that they were NOT created)")
  ```

- Ledger (`src/hssk/pipeline/ledger.py:65-72`) tracks pending keys internally but
  exposes only per-key lookups:

  ```python
  def pending(self, key: str) -> bool:
      return key in self._pending and key not in self._done
  ```

  There is no "are any rows pending?" accessor — Step 1 adds one.

- GUI worker (`src/hssk_gui/workers.py:233-301`): `RunWorker.__init__` takes
  `input_path, mapping, token, *, dry_run, limit, settings, mode`; `run()` picks
  `engine_fn = {"create": runner.run, "update": runner.run_update, "delete": runner.run_delete}[self._mode]`
  and calls it with a fixed kwarg set (no `retry_pending`, no `ledger` — the engine
  defaults `Ledger.load()` internally).

- `MainWindow` (`src/hssk_gui/main_window.py`): the run-start path constructs
  `RunWorker` (search for `RunWorker(` — it is in the `# -- run --` section after
  `_refresh_run_controls`, ~line 1010+); mode comes from `self._mode()`
  (`_MODES = ("create", "update", "delete")`, line 74); the PRODUCTION confirmation
  for non-dry runs uses `confirm_dialog.ConfirmProductionDialog`. Locate the exact
  start method and read it fully before editing.

- Theme (`src/hssk_gui/theme.py:69-77`):

  ```python
  STATUS_COLOR_TOKENS: dict[Status, str] = {
      Status.CREATED: "success",
      ...
      Status.INVALID: "warning",
      Status.NO_PATIENT: "warning",
      Status.MULTI_MATCH: "warning",
      # (no PENDING_VERIFY entry — falls back to muted via .get())
  ```

- `results_panel.py` already treats `PENDING_VERIFY` as a problem status (lines 75,
  503) — no change needed there.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| All tests | `.venv/bin/pytest -q` | exit 0 |
| GUI tests only | `.venv/bin/pytest tests/test_gui_threads.py tests/test_gui_i18n.py -q` | pass |
| Lint | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | exit 0 |
| Types | `.venv/bin/mypy` | exit 0 |

## Scope

**In scope** (the only files you should modify/create):
- `src/hssk/pipeline/ledger.py` — add `has_pending()` (and its test)
- `src/hssk_gui/workers.py` — thread `retry_pending` through `RunWorker`
- `src/hssk_gui/main_window.py` — the pre-start pending prompt (run section only)
- `src/hssk_gui/theme.py` — one `STATUS_COLOR_TOKENS` entry
- `src/hssk_gui/i18n.py` — new `dlg_pending_*` keys (vi+en)
- `tests/test_ledger.py`, `tests/test_gui_pending.py` (create) — tests

**Out of scope** (do NOT touch):
- `src/hssk/pipeline/runner.py`, `src/hssk/cli.py` — engine/CLI already correct.
- `src/hssk_gui/worker_thread.py` — the hardened thread lifecycle; regression-
  sensitive (see its module docs about the deleteLater segfault).
- `_show_about` / `about_body` in `main_window.py`/`i18n.py` — unrelated
  uncommitted work in flight; leave those hunks alone.
- `src/hssk_gui/confirm_dialog.py` — do not merge the pending prompt into the
  PRODUCTION dialog; they answer different questions and the PRODUCTION dialog's
  Cancel-focused design is a locked safety behavior.

## Git workflow

- Branch: `advisor/011-gui-pending-retry`.
- Conventional commits, e.g. `feat: GUI prompt to retry pending rows after an interrupted run`.
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: `Ledger.has_pending()`

In `src/hssk/pipeline/ledger.py`, next to `pending()`:

```python
def has_pending(self) -> bool:
    """Any write-ahead markers without a matching done entry (interrupted sends)."""
    return any(k not in self._done for k in self._pending)
```

Test in `tests/test_ledger.py` (pattern on its existing tests): fresh ledger →
False; after `mark_pending` → True; after `mark_pending` + `mark_done` same key →
False; survives a save/load round-trip.

**Verify**: `.venv/bin/pytest tests/test_ledger.py -q` → pass.

### Step 2: Thread `retry_pending` through `RunWorker`

In `src/hssk_gui/workers.py`: add keyword-only `retry_pending: bool = False` to
`RunWorker.__init__`, store as `self._retry_pending`. In `run()`, pass it **only in
create mode**:

```python
extra = {"retry_pending": self._retry_pending} if self._mode == "create" else {}
summary = engine_fn(..., **extra)
```

(`run_update`/`run_delete` would raise `TypeError` on the kwarg — that is why the
conditional exists, keep it.)

**Verify**: `.venv/bin/pytest tests/test_gui_validate_worker.py tests/test_gui_threads.py -q` → pass (no behavior change yet).

### Step 3: The pre-start prompt in `MainWindow`

In the run-start method (where `RunWorker(` is constructed): when — and only when —
`mode == "create"` **and** the run is **not** dry-run, load the ledger
(`from hssk.pipeline.ledger import Ledger; led = Ledger.load()` — cheap JSONL read;
do it right there, do not cache) and if `led.has_pending()`, show a `QMessageBox`
question **before** the existing PRODUCTION confirmation:

- Title: `tr("dlg_pending_title")`; text: `tr("dlg_pending_body")` — body must state
  that a previous interrupted run left rows awaiting verification, that they will be
  **skipped** (shown as PENDING_VERIFY), and that re-sending is only safe after
  checking on the website that the records were NOT created.
- Buttons: `tr("dlg_pending_skip")` (the **default and Escape** button) and
  `tr("dlg_pending_retry")`. Skip → `retry_pending=False`; Retry →
  `retry_pending=True`. Closing the dialog = Skip.
- Pass the result into `RunWorker(...)`. Dry-run and update/delete runs never
  prompt and always pass `False` (dry-run's pending skip is harmless and the prompt
  would be noise before the PRODUCTION dialog even appears).

Suggested key texts (adjust VN phrasing to match the guide's tone in
`guide_dialog.py`): en body ~"A previous interrupted run left N/some rows pending
verification. Skip them (safe default), or re-send them — only choose this after
verifying on hososuckhoe.com.vn that those records were NOT created."; provide
`dlg_pending_title`, `dlg_pending_body`, `dlg_pending_skip`, `dlg_pending_retry` in
**both** `"vi"` and `"en"` in `src/hssk_gui/i18n.py`, following the file's existing
`dlg_*` key style.

**Verify**: `.venv/bin/pytest tests/test_gui_i18n.py -q` → pass (parity check).

### Step 4: PENDING_VERIFY pill color

In `src/hssk_gui/theme.py`, add to `STATUS_COLOR_TOKENS`:
`Status.PENDING_VERIFY: "warning",` — warning (amber), matching the other
needs-operator-attention statuses (`INVALID`/`NO_PATIENT`/`MULTI_MATCH`), and
distinct from muted `SKIPPED_ALREADY`. Do not invent a new token.

**Verify**: `.venv/bin/pytest tests/test_gui_stepper.py -q && grep -n "PENDING_VERIFY" src/hssk_gui/theme.py` → test pass + one hit.

### Step 5: GUI tests

Create `tests/test_gui_pending.py`. Use an existing GUI test as the structural
pattern for building a `MainWindow` with isolated settings/data dirs — open
`tests/test_gui_recent.py` and `tests/conftest.py` first and copy their fixture
approach (conftest already isolates `HSSK_DATA_DIR` and installs an in-memory
keyring). Cases:

1. Create-mode commit start with a pending ledger entry shows the prompt (monkeypatch
   the QMessageBox/dialog exec to record it was invoked and return "skip"); the
   constructed `RunWorker` got `retry_pending=False`. (Intercept `RunWorker` via
   monkeypatch on the `main_window` module attribute rather than letting a real run
   start — no network in tests.)
2. Same but answering "retry" → `retry_pending=True`.
3. Dry-run create with pending entries → no prompt.
4. Update-mode commit with pending entries → no prompt.
5. `RunWorker` unit: mode="update" never passes `retry_pending` to the engine fn
   (monkeypatch `runner.run_update` with a spy that rejects unexpected kwargs).

**Verify**: `.venv/bin/pytest tests/test_gui_pending.py -q` → 5 tests pass.

## Test plan

Covered in Steps 1 and 5. Full-suite gate:
`.venv/bin/pytest -q && .venv/bin/ruff check . && .venv/bin/ruff format --check . && .venv/bin/mypy` → all clean.
Also run the thread-safety regression net a few times:
`for i in 1 2 3; do .venv/bin/pytest tests/test_gui_threads.py -q || break; done` → crash-free every time.

## Done criteria

Machine-checkable. ALL must hold:

- [ ] `.venv/bin/pytest -q` exits 0 including ≥5 new tests in `tests/test_gui_pending.py` and the new ledger tests
- [ ] `.venv/bin/ruff check .`, `ruff format --check .`, `.venv/bin/mypy` exit 0
- [ ] `grep -n "has_pending" src/hssk/pipeline/ledger.py` → defined
- [ ] `grep -n "retry_pending" src/hssk_gui/workers.py src/hssk_gui/main_window.py` → threaded through both
- [ ] `grep -n "PENDING_VERIFY" src/hssk_gui/theme.py` → one `STATUS_COLOR_TOKENS` entry
- [ ] `grep -c "dlg_pending" src/hssk_gui/i18n.py` → ≥8 (4 keys × 2 languages)
- [ ] No modifications outside the in-scope list (`git status` — the pre-existing About-dialog hunks in `main_window.py`/`i18n.py` may be present; your diff must not touch those regions)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:

- `runner.run` no longer has a `retry_pending` parameter, or `run_update`/`run_delete`
  gained one — the asymmetry this plan encodes has changed; re-assess.
- The run-start method already prompts about pending rows (feature landed since
  planning).
- You cannot construct `MainWindow` in tests without real network/keychain access —
  the conftest isolation has changed; report instead of weakening it.
- Making the prompt work seems to require editing `worker_thread.py` or
  `confirm_dialog.py` — both out of scope for safety reasons.

## Maintenance notes

- The prompt fires only on create+commit. If a future change makes update/delete
  runs consult the ledger (currently intentional that they don't), revisit the
  mode gate in Step 3.
- Reviewer should scrutinize: the default button really is Skip (a stray Enter must
  not re-send), and the dialog appears *before* the PRODUCTION confirmation so the
  operator's last click before a live push remains the existing locked flow.
- Deferred: showing the pending *count* per row identifier in the prompt (needs a
  ledger accessor returning keys; add only if operators ask), and any per-row
  "mark verified" UI — the whole-batch semantics mirror the CLI flag on purpose.
