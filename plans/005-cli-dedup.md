# Plan 005: Deduplicate the three copy-paste CLI batch commands

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 3443084..HEAD -- src/hssk/cli.py tests/test_cli.py`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition. **If plan 004 landed first, `cmd_run`
> has an extra `--retry-pending` flag and `retry_pending=` kwarg — that is
> expected drift; fold it into the run-mode spec below, not a STOP.**

## Status

- **Priority**: P3
- **Effort**: S
- **Risk**: LOW — pure refactor; `tests/test_cli.py` pins the output byte-for-byte
- **Depends on**: none (coordinate with plans/004 — see drift note above; whichever lands second adapts)
- **Category**: tech-debt
- **Planned at**: commit `3443084`, 2026-07-10

## Why this matters

`cmd_run`, `cmd_update`, and `cmd_delete` in `src/hssk/cli.py` are ~90% identical: token load, settings `--delay` copy, dry-run derivation, `_confirm_production` gate, identical `on_row`/`Callbacks` wiring, identical 7-line summary print, identical exit-code logic. The engine already consolidated the equivalent duplication into one `_run_batch` skeleton (see `runner.py`'s module docstring); the CLI never followed. Every change to the summary output or confirmation flow must currently be hand-copied to three places — plan 004, for example, touches only `cmd_run` and immediately makes the three diverge further. One helper ends that.

## Current state

- `src/hssk/cli.py` — `cmd_run` (lines 98–137), `cmd_update` (140–174), `cmd_delete` (177–211). The **only differences** between them:

| | `cmd_run` | `cmd_update` | `cmd_delete` |
|---|---|---|---|
| `_resolve_mapping` kwargs | none | `update=True` | `delete=True` |
| Ledger | `Ledger.load()` + `--reset-ledger` handling | none | none |
| Confirm verb | `"create"` | `"update"` | `"PERMANENTLY DELETE"` |
| Runner call | `runner.run(..., ledger=led)` | `runner.run_update(...)` | `runner.run_delete(...)` |

Everything else — token load, `settings()`+delay copy, `dry_run = not args.commit`, the confirm gate, `on_row`, `Callbacks`, the summary print block, `return 0 if not summary.aborted else 2` — is byte-identical across the three.

Excerpt — the shared tail as it appears in all three (from `cmd_run`, `src/hssk/cli.py:116-137`):

```python
    def on_row(o: runner.RowOutcome) -> None:
        print(f"  row {o.row_index:<4} {o.status.value:<16} {o.identifier or '':<14} {o.message}")

    cb = runner.Callbacks(on_row=on_row, on_log=lambda e: print(f"  · {render_en(e)}"))
    summary = runner.run(
        args.input, mapping, token=token, dry_run=dry_run,
        limit=args.limit, settings=s, callbacks=cb, ledger=led,
    )

    print(f"\n{'DRY-RUN ' if dry_run else ''}done — {summary.total} rows")
    for status, count in sorted(summary.counts.items(), key=lambda kv: kv[0].value):
        print(f"  {status.value:<16} {count}")
    if summary.aborted:
        print(f"⚠️  Aborted: {summary.abort_reason}")
    print(f"Report: {summary.run_dir}")
    return 0 if not summary.aborted else 2
```

- `tests/test_cli.py` — the safety net; pins printed output and exit codes for the subcommands. Read it before refactoring to see exactly which strings are asserted.
- Convention: CLI/report wording is byte-stable (`events.render_en` doctrine) — this refactor must not change a single printed byte.

## Commands you will need

| Purpose | Command | Expected on success |
|---------|---------|---------------------|
| Targeted | `.venv/bin/pytest tests/test_cli.py -q` | all pass |
| Full suite | `.venv/bin/pytest -q` | 488+ passed (488 at baseline) |
| Lint/format | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | clean |
| Types | `.venv/bin/mypy` | clean |

## Scope

**In scope**:
- `src/hssk/cli.py` (the three `cmd_*` batch functions + one new private helper)
- `tests/test_cli.py` (only if a test hardcodes a monkeypatch target that moves — prefer not touching it at all)

**Out of scope** (do NOT touch):
- `build_parser()` and every argparse definition — flags and help text stay identical.
- `cmd_login` / `cmd_template` / `cmd_validate` — not part of the duplication.
- Any printed string. The refactor is structural only.
- `src/hssk/pipeline/runner.py` — the engine side is already consolidated.

## Git workflow

- Branch: `advisor/005-cli-dedup`
- Single commit; style: `refactor: extract shared CLI batch-command skeleton`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Extract the helper

In `src/hssk/cli.py`, add one private function capturing the shared skeleton. Target shape (adjust only if plan 004's `retry_pending` kwarg exists — then thread it through `run_kwargs`):

```python
def _cmd_batch(
    args: argparse.Namespace,
    *,
    confirm_action: str,
    resolve_kwargs: dict[str, bool],
    run_fn: Callable[..., runner.RunSummary],
    run_kwargs: dict[str, Any] | None = None,
) -> int:
    from .auth.token_store import load_valid_token

    token = load_valid_token()
    mapping = _resolve_mapping(args.mapping, **resolve_kwargs)
    dry_run = not args.commit

    s = settings()
    if args.delay is not None:
        s = s.model_copy(update={"request_delay": args.delay})

    if not dry_run and not args.yes and not _confirm_production(confirm_action):
        return 1

    def on_row(o: runner.RowOutcome) -> None:
        print(f"  row {o.row_index:<4} {o.status.value:<16} {o.identifier or '':<14} {o.message}")

    cb = runner.Callbacks(on_row=on_row, on_log=lambda e: print(f"  · {render_en(e)}"))
    summary = run_fn(
        args.input, mapping, token=token, dry_run=dry_run,
        limit=args.limit, settings=s, callbacks=cb, **(run_kwargs or {}),
    )

    print(f"\n{'DRY-RUN ' if dry_run else ''}done — {summary.total} rows")
    for status, count in sorted(summary.counts.items(), key=lambda kv: kv[0].value):
        print(f"  {status.value:<16} {count}")
    if summary.aborted:
        print(f"⚠️  Aborted: {summary.abort_reason}")
    print(f"Report: {summary.run_dir}")
    return 0 if not summary.aborted else 2
```

Add the needed `typing`/`collections.abc` imports at the top with the existing ones (`Callable` from `collections.abc`, `Any` from `typing`).

### Step 2: Collapse the three commands

Rewrite the three as thin wrappers — `cmd_run` keeps its ledger prelude (mode-specific, stays outside the helper):

```python
def cmd_run(args: argparse.Namespace) -> int:
    led = Ledger.load()
    if args.reset_ledger:
        led.reset()
    return _cmd_batch(
        args, confirm_action="create", resolve_kwargs={},
        run_fn=runner.run, run_kwargs={"ledger": led},
    )


def cmd_update(args: argparse.Namespace) -> int:
    return _cmd_batch(
        args, confirm_action="update", resolve_kwargs={"update": True},
        run_fn=runner.run_update,
    )


def cmd_delete(args: argparse.Namespace) -> int:
    return _cmd_batch(
        args, confirm_action="PERMANENTLY DELETE", resolve_kwargs={"delete": True},
        run_fn=runner.run_delete,
    )
```

Note one deliberate behavior nuance to preserve: today `cmd_run` loads the ledger **before** the production confirmation. Keeping the ledger prelude in the wrapper (as above) preserves that ordering.

**Verify**: `.venv/bin/pytest tests/test_cli.py -q` → all pass with zero test edits. If a test monkeypatches something this moved (e.g. patches `cli.cmd_run` internals), STOP and report rather than adjusting assertions.

### Step 3: Full gate

**Verify**: `.venv/bin/pytest -q` → all pass; `.venv/bin/ruff check . && .venv/bin/ruff format --check .` → clean; `.venv/bin/mypy` → clean.

## Test plan

No new tests required — this is a behavior-preserving refactor and `tests/test_cli.py` is the characterization suite. If you find the three commands' printed output is NOT pinned by `test_cli.py` (check before Step 1), add one characterization test per command first (capture `capsys` output of a dry-run over a fixture file, following the file's existing style), then refactor.

## Done criteria

- [ ] `.venv/bin/pytest -q` exits 0 with **no changes** to `tests/test_cli.py` assertions
- [ ] `src/hssk/cli.py` contains exactly one copy of the summary-print block (`grep -c "DRY-RUN ' if dry_run" src/hssk/cli.py` → 1)
- [ ] `grep -c "def cmd_run\|def cmd_update\|def cmd_delete" src/hssk/cli.py` → 3 (wrappers remain, argparse wiring untouched)
- [ ] ruff/format/mypy clean
- [ ] `git status` shows changes only in `src/hssk/cli.py` (and `tests/test_cli.py` only if characterization tests were added per the Test plan)
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back if:

- The three functions differ anywhere beyond the four-row table in "Current state" (drift — someone changed one copy).
- Any `tests/test_cli.py` assertion fails — output changed; diff the captured output byte-by-byte and report, don't tweak the assertion.
- Plan 004 landed with a shape that doesn't fit `run_kwargs` threading (e.g. `retry_pending` consulted outside `runner.run`).

## Maintenance notes

- Future CLI-summary/confirm changes now happen once in `_cmd_batch`. If a fourth batch mode arrives, it should be a fourth thin wrapper.
- Reviewer focus: byte-identical output (the easiest review is `pytest tests/test_cli.py` passing untouched) and the preserved ledger-before-confirm ordering in `cmd_run`.
