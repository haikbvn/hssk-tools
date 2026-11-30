# Plan 004: Close the duplicate-create window with a write-ahead "pending" ledger marker

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 3443084..HEAD -- src/hssk/pipeline/ledger.py src/hssk/pipeline/runner.py src/hssk/pipeline/results.py src/hssk/events.py src/hssk/cli.py src/hssk_gui/i18n.py src/hssk_gui/results_panel.py tests/test_ledger.py tests/test_pipeline.py tests/test_cli.py tests/test_events.py tests/test_gui_i18n.py`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P2
- **Effort**: L
- **Risk**: MED — touches the resumability invariant; the mitigations are the golden/byte-stability tests and the STOP conditions below
- **Depends on**: none (but land plans 001–003 first if convenient; they don't overlap these files except trivially)
- **Category**: bug (correctness of the dedup guarantee)
- **Planned at**: commit `3443084`, 2026-07-10

## Why this matters

Create mode's dedup guarantee has a hole. The runner sends the create request, and only after the response returns does it write the ledger entry. If the server persists the record but the response never arrives (read timeout, connection drop, crash, power loss), there is no ledger entry — and the next run re-searches the same patient and **creates a duplicate medical record** on the production national health-record system. The ledger docstring claims a crash "never … double-sends", which today is false for exactly this window. The fix is a write-ahead marker: write `pending` before sending, upgrade to `done` on success, and on a later run treat a lone `pending` as "a previous run may have sent this row — operator must verify on the website", never silently re-create. An explicit `--retry-pending` CLI flag lets the operator re-send after verifying the record does *not* exist.

This plan follows the repo's safety stance: when in doubt, don't send. A pending row is *skipped with a warning*, and re-sending is an explicit, operator-confirmed choice.

## Current state

Relevant files:

- `src/hssk/pipeline/ledger.py` (84 lines, full excerpt-worthy) — `Ledger` with `_done: dict[str, Any]`, `make_key`, `load` (parses JSONL lines with a `"key"` field; unparseable lines counted in `corrupt_lines`), `done()`, `record_id()`, `mark_done()` (appends `{"key", "recordId", "ts"}` + flush + fsync), `reset()`. Docstring lines 1–5 overclaims "never … double-sends".
- `src/hssk/pipeline/runner.py` — `_Proceed` dataclass (lines 61–78, excerpt below); `_run_batch_locked` shared tail: dry-run write at lines 294–310, `step.send(client)` at line 313, `step.on_commit(rid)` at lines 338–339. Create mode's `process_row` (lines 401–481): ledger `done()` check at 409–418, `_Proceed` return at 473–481 with `on_commit=lambda rid: led.mark_done(key, rid)`. `run()` signature at lines 375–387.
- `src/hssk/pipeline/results.py` — `Status(StrEnum)` (lines 17–28); `RunSummary.failed` sums `FAILED/NO_PATIENT/MULTI_MATCH/INVALID` (lines 78–83).
- `src/hssk/events.py` — `MessageCode` enum (lines 21–58) and `render_en` (lines 89–182). Every new engine message needs: a `MessageCode`, a `render_en` branch, and GUI `msg_<CODE>` keys (CLAUDE.md rule).
- `src/hssk/cli.py` — `cmd_run` (lines 98–137) passes kwargs to `runner.run`; parser for `run` at lines 250–258 (has `--reset-ledger`).
- `src/hssk_gui/i18n.py` — `status_<NAME>` keys at lines 322–332 (one per `Status` member); `msg_<CODE>` keys throughout.
- `src/hssk_gui/results_panel.py` — problem-status set at lines 69–74; summary tallies at lines 489–500.
- Tests that pin behavior: `tests/test_ledger.py`, `tests/test_pipeline.py`, `tests/test_cli.py`, `tests/test_events.py`, `tests/test_gui_i18n.py` (`test_status_every_enum_value_translates` iterates every `Status`; `test_every_code_has_a_golden_case_or_is_explicitly_exempt` at line 127 requires every `MessageCode` to have a golden case **or** be listed in `_CODES_WITHOUT_GOLDEN_CASE` at lines 118–124).

Excerpt — `src/hssk/pipeline/runner.py:61-78` (`_Proceed`):

```python
@dataclass
class _Proceed:
    """A row that passed validation and is ready to dry-run-write or send. ..."""

    payload: dict[str, Any]
    patient_id: Any
    who: str
    success_status: Status  # CREATED / UPDATED / DELETED
    success_code: MessageCode  # ROW_CREATED / ROW_UPDATED / ROW_DELETED
    send: Callable[[ApiClient], tuple[Any, Any]]
    on_commit: Callable[[Any], None] | None = None  # create: ledger mark_done; update/delete: None
    dryrun_record_id: str | None = None  # create: None; update/delete: medicalRecordId
```

Excerpt — the send/commit tail, `src/hssk/pipeline/runner.py:312-339` (abridged):

```python
            try:
                rid, _resp = step.send(client)
            except BatchCancelled: ...
            except AuthExpired as exc: ...
            except RateLimited as exc: ...
            except ApiError as exc: ...   # emits FAILED, continue

            if step.on_commit is not None:
                step.on_commit(rid)
```

Excerpt — create-mode ledger consult + proceed, `src/hssk/pipeline/runner.py:409-418` and `473-481`:

```python
        key = Ledger.make_key(identifier, coerced.exam_date)
        if led.done(key):
            return RowOutcome(row_index, identifier, Status.SKIPPED_ALREADY,
                              record_id=led.record_id(key),
                              msgs=[Msg(MessageCode.ROW_ALREADY_PROCESSED)], ...)
        ...
        return _Proceed(
            payload=payload, patient_id=pid, who=resolved.fullname or "",
            success_status=Status.CREATED, success_code=MessageCode.ROW_CREATED,
            send=lambda c: exams.create(c, payload),
            on_commit=lambda rid: led.mark_done(key, rid),
        )
```

Binding conventions (from CLAUDE.md, quoted so you don't need it):
- "The engine never authors a human sentence: it emits `events.MessageCode` + a params dict … When you add an engine message, add a `MessageCode` + a `render_en` branch + `msg_<CODE>` vi/en keys."
- `render_en` output "must not drift" for existing codes — new branches only, no edits to existing wording.
- Update/delete modes "never consult or write the ledger" — this plan must not change that.
- All ledger writes stay append-only JSONL, `ensure_ascii=False`, flush+fsync (match `mark_done`).

## Commands you will need

| Purpose | Command | Expected on success |
|---------|---------|---------------------|
| Targeted | `.venv/bin/pytest tests/test_ledger.py tests/test_pipeline.py tests/test_cli.py tests/test_events.py tests/test_gui_i18n.py -q` | all pass |
| Full suite | `.venv/bin/pytest -q` | 488+ passed (488 at baseline) |
| Lint | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | clean |
| Types | `.venv/bin/mypy` | clean |

## Scope

**In scope**:
- `src/hssk/pipeline/ledger.py`, `src/hssk/pipeline/runner.py`, `src/hssk/pipeline/results.py`
- `src/hssk/events.py` (additive only)
- `src/hssk/cli.py` (the `run` command + parser only)
- `src/hssk_gui/i18n.py` (two new keys), `src/hssk_gui/results_panel.py` (status classification only)
- `tests/test_ledger.py`, `tests/test_pipeline.py`, `tests/test_cli.py`, `tests/test_events.py`, `tests/test_gui_i18n.py`

**Out of scope** (do NOT touch):
- `run_update` / `run_delete` and their `process_row` closures — ledger-free by documented design.
- Any existing `render_en` branch, any existing i18n string, `tests/golden/` contents.
- A GUI control for retry-pending — deferred (see Maintenance notes). The GUI only needs to *display* the new status.
- The API client, ledger key format (`make_key`), and `RunLock`.

## Git workflow

- Branch: `advisor/004-ledger-pending-marker`
- Commits per step; style: `feat: write-ahead pending ledger marker closes duplicate-create window`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Ledger — pending records

In `src/hssk/pipeline/ledger.py`:

1. Add `self._pending: set[str] = set()` in `__init__`.
2. In `load()`, where `"key" in rec`: route on the record shape —
   `if rec.get("pending"): led._pending.add(rec["key"])` else the existing `_done` assignment. (A `done` line written later in the file overrides naturally because `pending()` is defined as below.)
3. Add:
   ```python
   def pending(self, key: str) -> bool:
       """A previous commit run wrote the write-ahead marker but never confirmed success."""
       return key in self._pending and key not in self._done

   def mark_pending(self, key: str) -> None:
       self._pending.add(key)
       # same append/flush/fsync discipline as mark_done
   ```
   with the append writing `{"key": key, "pending": True, "ts": time.time()}` — factor the shared open/append/flush/fsync into a private `_append(self, rec: dict)` used by both `mark_pending` and `mark_done`.
4. `reset()` also clears `_pending`.
5. Rewrite the module docstring to state the real guarantee: done-entries are written after a confirmed create; pending-entries are written before sending, so an interrupted send is flagged for manual verification instead of silently re-sent.

**Verify**: `.venv/bin/pytest tests/test_ledger.py -q` → existing tests pass (they don't know about pending yet; if any fail, the loader change broke `done` parsing — fix before proceeding).

### Step 2: New Status + MessageCode

1. `src/hssk/pipeline/results.py` — add `PENDING_VERIFY = "PENDING_VERIFY"` to `Status`, and include it in the `RunSummary.failed` tuple (lines 78–83) so summaries surface it as needs-attention.
2. `src/hssk/events.py` — add `ROW_PENDING_VERIFY = "ROW_PENDING_VERIFY"` to `MessageCode` (in the per-row block, after `ROW_ALREADY_PROCESSED`), and a `render_en` branch (place it next to the `ROW_ALREADY_PROCESSED` branch):
   ```python
   if c == MessageCode.ROW_PENDING_VERIFY:
       return (
           "a previous run was interrupted while sending this row — verify on the website "
           "whether the record exists, then re-run with --retry-pending to send it"
       )
   ```
3. `src/hssk_gui/i18n.py` — add both keys (match neighboring entries' tone; Vietnamese first-class):
   - `"status_PENDING_VERIFY": {"en": "Needs verification", "vi": "Cần kiểm tra lại"}`
   - `"msg_ROW_PENDING_VERIFY": {"en": "Interrupted while sending previously — check on the website whether the record exists before re-sending", "vi": "Lần gửi trước bị gián đoạn — kiểm tra trên website xem hồ sơ đã tồn tại chưa trước khi gửi lại"}`
4. `src/hssk_gui/results_panel.py` — add `Status.PENDING_VERIFY` to the problem-status set (lines 69–74) and to the failed-cluster tally at line 497 (keep the tuple order readable).
5. `tests/test_gui_i18n.py` — add `MessageCode.ROW_PENDING_VERIFY` to `_CODES_WITHOUT_GOLDEN_CASE` (lines 118–124) with the comment `# Plan 004, no pre-refactor golden — tested in test_pipeline/test_events`, and confirm `test_status_every_enum_value_translates` passes with the new key.

**Verify**: `.venv/bin/pytest tests/test_gui_i18n.py tests/test_events.py -q` → all pass (the exemption + i18n keys satisfy the coverage pins).

### Step 3: Runner — write-ahead + skip-on-pending

1. `_Proceed` gains `on_pending: Callable[[], None] | None = None` (comment: `# create: ledger mark_pending before send; update/delete: None`).
2. In `_run_batch_locked`, immediately before `rid, _resp = step.send(client)` (line 313 — inside the non-dry-run path, so dry-run never writes markers):
   ```python
            if step.on_pending is not None:
                step.on_pending()
   ```
3. `run()` gains keyword-only `retry_pending: bool = False`; its `process_row` adds, right after the `led.done(key)` block:
   ```python
        if not retry_pending and led.pending(key):
            return RowOutcome(
                row_index,
                identifier,
                Status.PENDING_VERIFY,
                msgs=[Msg(MessageCode.ROW_PENDING_VERIFY)],
                warnings=coerced.warnings,
            )
   ```
   and the `_Proceed` return gains `on_pending=lambda: led.mark_pending(key)`.

**Verify**: `.venv/bin/pytest tests/test_pipeline.py -q` → existing tests pass (no pending markers exist in their fresh ledgers, and dry-run paths never call `on_pending`).

### Step 4: CLI flag

In `src/hssk/cli.py`: add to the `run` parser (next to `--reset-ledger`):

```python
    r.add_argument(
        "--retry-pending",
        action="store_true",
        help="Re-send rows a previous interrupted run left in 'pending' state "
        "(only after verifying on the website that they were NOT created)",
    )
```

and pass `retry_pending=args.retry_pending` in `cmd_run`'s `runner.run(...)` call. Touch nothing else in `cmd_run` — its printed output is byte-pinned by `tests/test_cli.py`.

**Verify**: `.venv/bin/pytest tests/test_cli.py -q` → all pass.

### Step 5: Tests

- `tests/test_ledger.py` (model on its existing round-trip tests):
  - `mark_pending` → reload → `pending(key)` is True, `done(key)` is False.
  - `mark_pending` then `mark_done` → reload → `pending(key)` False, `done(key)` True (upgrade path).
  - a pending line for key A + done line for key B → only A pending; corrupt-line counting unchanged.
- `tests/test_pipeline.py` (model on the existing commit-mode create tests — they already fake/mock `exams.create` and the search; reuse that machinery):
  - **The regression case**: commit run where `send` raises `ApiError` → ledger file contains a pending line for the key; a second run over the same file yields `Status.PENDING_VERIFY` for that row and — critically — **makes no create call** (assert on the mock's call count).
  - Second run with `retry_pending=True` → create IS called, row `CREATED`, ledger upgraded to done; a third run → `SKIPPED_ALREADY`.
  - Successful commit run → ledger contains pending *and* done lines for the key, `done()` True (write-ahead then upgrade).
  - Dry-run over a fresh ledger → **zero** ledger lines written.
- `tests/test_events.py`: `render_en(Msg(MessageCode.ROW_PENDING_VERIFY))` returns the Step-2 wording exactly.
- `tests/test_cli.py`: `hssk run --retry-pending ...` reaches `runner.run` with `retry_pending=True` (follow the file's existing monkeypatch-runner pattern).

**Verify**: `.venv/bin/pytest tests/test_ledger.py tests/test_pipeline.py tests/test_events.py tests/test_cli.py -q` → all pass, ≥8 new tests.

### Step 6: Full gate

**Verify**: `.venv/bin/pytest -q` → all pass; `.venv/bin/ruff check . && .venv/bin/ruff format --check .` → clean; `.venv/bin/mypy` → clean.

## Test plan

See Step 5 — the regression test (interrupted send → no silent re-create) is the reason this plan exists; it must fail on the pre-change code (spot-check with `git stash` as in plan 003 Step 2 if the working tree is a single uncommitted step).

## Done criteria

- [ ] `.venv/bin/pytest -q` exits 0; ruff/format/mypy clean
- [ ] `grep -n "PENDING_VERIFY" src/hssk/pipeline/results.py src/hssk/events.py src/hssk_gui/i18n.py src/hssk_gui/results_panel.py` — all four files match
- [ ] `grep -n "mark_pending" src/hssk/pipeline/ledger.py src/hssk/pipeline/runner.py` — both match
- [ ] `grep -n "retry-pending" src/hssk/cli.py` matches
- [ ] `grep -cn "never" src/hssk/pipeline/ledger.py` — the docstring no longer promises "never double-sends" (read it; the claim must be gone)
- [ ] The pipeline regression test asserting *no create call on pending* exists and passes
- [ ] `git status` shows changes only in in-scope files
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back if:

- The send/commit tail in `_run_batch_locked` doesn't match the excerpt (drift — this plan's placement of `on_pending` depends on it).
- Any **existing** golden/byte-stability test fails (`tests/golden/`, `test_events.py`, `test_cli.py` output pins) — you changed existing wording somewhere; revert that hunk and re-check rather than updating a golden.
- `tests/test_pipeline.py`'s existing machinery can't simulate a failing `send` without modifying engine code — report the gap instead of adding test hooks to `runner.py`.
- You find `led.pending`/`mark_pending` need to consult anything outside the ledger file (they must not — the RunLock already serializes batches).
- Implementing the GUI display requires more than the two i18n keys + the two `results_panel.py` sets (e.g. a hardcoded status→color map you didn't expect) — report what you found first.

## Maintenance notes

- **Deferred follow-up**: a GUI affordance for retry-pending (today: operator verifies on the website, then uses the CLI flag, or File → reset ledger as the blunt instrument). Also deferred: per-key ledger clearing.
- Old ledgers (pre-change) contain only done-lines and load unchanged; new ledgers read by an **old** app version: unknown `pending` lines have a `"key"` field, so an old loader would treat them as *done* — harmless in the dangerous direction (it would skip, never duplicate), but note it in the CHANGELOG entry.
- Anyone adding a new send mode later: wire `on_pending` only if the mode has create-like non-idempotency; update/delete deliberately re-run.
- Reviewer focus: `on_pending` must be unreachable in dry-run; `pending()`'s `not in _done` guard is what makes the upgrade path work; `RunSummary.failed` and the results-panel tallies stay in sync.
