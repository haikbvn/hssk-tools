# Plan 003: Small-fixes bundle — profile-dir permissions, out_format-aware date check, repo hygiene

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 3443084..HEAD -- src/hssk/config.py src/hssk/excel/coerce.py .gitignore README.md tests/test_coerce.py tests/test_config.py`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P2
- **Effort**: S
- **Risk**: LOW
- **Depends on**: none
- **Category**: security + bug + dx + docs (bundle of four independent S-fixes)
- **Planned at**: commit `3443084`, 2026-07-10

## Why this matters

Four small, independent fixes bundled to amortize setup cost:

1. **Browser-profile permissions (security)**: the persistent Playwright Chromium profile at `data_dir()/browser-profile` holds the live site session and the JWT in localStorage — it's exactly what `auth/browser_login.py` sniffs the token from — yet unlike `secrets_dir()` it is created with default permissions. On a shared clinic machine, another local account could read the session, bypassing the keychain/`chmod 600` protection on the token file itself.
2. **Silently-disabled date validation (bug)**: `_check_dates` re-parses the already-formatted `examinationDate`/`finishExaminationDate` strings with a hardcoded `"%d/%m/%Y %H:%M:%S"` and silently `return`s on `ValueError`. `out_format` is a user-editable per-column mapping field — if an operator customizes it, the "finish before start" check silently disappears for the whole batch and invalid orderings flow to the live API.
3. **Repo hygiene (dx)**: `scripts/gui_smoke.py` writes `smoke_*.png` to the repo root by default, and an untracked `media/` video project sits at the root — both invite an accidental `git add .` of binaries; `.gitignore` covers neither.
4. **Stale README (docs)**: the Windows packaging example hardcodes `/DMyAppVersion=1.3.0` (current release: 1.15.0) while the adjacent macOS example derives the version from `hssk.__version__`.

## Current state

Relevant files:

- `src/hssk/config.py` — `secrets_dir()` (lines 77–84) chmods `0o700` best-effort; `auth_profile_dir()` (lines 95–98) does not.
- `src/hssk/excel/coerce.py` — `coerce_row` calls `_check_dates(result)` at line 163; `_check_dates` at lines 209–222. Datetime coercion (`_coerce_one`, line 130) formats with `spec.out_format`.
- `src/hssk/mapping.py` — `ColumnSpec.out_format: str = "%d/%m/%Y %H:%M:%S"` (line 29); `MappingConfig.columns` is a `dict[str, ColumnSpec]` keyed by Excel column header, each spec carrying `.target` and `.type`.
- `.gitignore` — no entry for `smoke_*.png` or `media/`.
- `README.md` — line 122: `& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" /DMyAppVersion=1.3.0 packaging\hssk_gui.iss`; the macOS block (~line 114) reads the version from `hssk.__version__`.
- `tests/test_coerce.py` — existing coercion tests (the pattern for new ones); `tests/test_config.py` — existing path-helper tests.

Excerpt — the pattern to copy, `src/hssk/config.py:77-84`:

```python
def secrets_dir() -> Path:
    d = data_dir() / "secrets"
    d.mkdir(parents=True, exist_ok=True)
    try:
        d.chmod(0o700)
    except OSError:
        pass  # best effort (e.g. Windows)
    return d
```

Excerpt — the target, `src/hssk/config.py:95-98`:

```python
def auth_profile_dir() -> Path:
    d = data_dir() / "browser-profile"
    d.mkdir(parents=True, exist_ok=True)
    return d
```

Excerpt — the silently-disabled check, `src/hssk/excel/coerce.py:209-222`:

```python
def _check_dates(result: RowResult) -> None:
    start = result.values.get("examinationDate")
    finish = result.values.get("finishExaminationDate")
    if not start or not finish:
        return
    try:
        s = dt.datetime.strptime(start, "%d/%m/%Y %H:%M:%S")
        f = dt.datetime.strptime(finish, "%d/%m/%Y %H:%M:%S")
    except ValueError:
        return
    if f < s:
        result.errors.append(
            Msg(MessageCode.COERCE_DATE_BEFORE, {"finish": finish, "start": start})
        )
```

Conventions that bind here: the engine (`src/hssk/`) never imports Qt or prints; errors/warnings are typed `Msg(MessageCode…)` objects — `COERCE_DATE_BEFORE` already exists, **no new MessageCode is needed**; comments state constraints, not narration.

## Commands you will need

| Purpose | Command | Expected on success |
|---------|---------|---------------------|
| Targeted tests | `.venv/bin/pytest tests/test_coerce.py tests/test_config.py -q` | all pass |
| Full suite | `.venv/bin/pytest -q` | 488+ passed (488 at baseline) |
| Lint | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | clean |
| Types | `.venv/bin/mypy` | clean |

## Scope

**In scope**:
- `src/hssk/config.py` (only `auth_profile_dir`)
- `src/hssk/excel/coerce.py` (only `_check_dates` and its call site in `coerce_row`)
- `.gitignore`, `README.md` (line 122 area only)
- `tests/test_config.py`, `tests/test_coerce.py` (add tests)

**Out of scope** (do NOT touch):
- `scripts/gui_smoke.py` — changing its default output dir could surprise whoever runs it; the `.gitignore` entry is the fix. (Noted as an option for the maintainer in Maintenance notes.)
- `src/hssk/mapping.py` — `out_format` semantics stay as-is.
- Deleting or committing the existing `media/`, `smoke_*.png` files — leave the working tree's untracked files alone; only ignore them.
- Windows ACLs for the profile dir — `chmod` is a no-op there, same accepted limitation as `secrets_dir` (its comment says so).

## Git workflow

- Branch: `advisor/003-small-fixes-bundle`
- One commit per fix; style: `fix: restrict browser-profile dir permissions`, `fix: date-order check honors mapping out_format`, `chore: gitignore smoke shots and media/`, `docs: unstale Windows packaging version example`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: chmod the browser-profile dir

In `src/hssk/config.py::auth_profile_dir`, mirror `secrets_dir` exactly — after `mkdir`, add the same `try: d.chmod(0o700) / except OSError: pass  # best effort (e.g. Windows)` block. Add a one-line comment stating *why*: the Chromium profile holds the live session + JWT (what browser_login sniffs), so it gets the same protection as `secrets/`.

Add to `tests/test_config.py` (follow the existing tests' pattern for pointing `HSSK_DATA_DIR` at `tmp_path` and clearing the `settings()` cache — see how `tests/test_update_download.py:118-137` does `cache_clear()` if `test_config.py` lacks an example): a test asserting `auth_profile_dir().stat().st_mode & 0o777 == 0o700`, marked `@pytest.mark.skipif(sys.platform == "win32", reason="POSIX permissions")`.

**Verify**: `.venv/bin/pytest tests/test_config.py -q` → all pass.

### Step 2: make `_check_dates` honor the mapping's out_format

Change `_check_dates` to take the mapping and look up the real format per target, and make the excerpt's silent `except ValueError: return` impossible to hit for the normal path (a string produced by `strftime(fmt)` always re-parses with `strptime(fmt)`):

```python
def _check_dates(result: RowResult, mapping: MappingConfig) -> None:
    formats = {
        spec.target: spec.out_format
        for spec in mapping.columns.values()
        if spec.type == "datetime"
    }
    start = result.values.get("examinationDate")
    finish = result.values.get("finishExaminationDate")
    if not start or not finish:
        return
    try:
        s = dt.datetime.strptime(start, formats.get("examinationDate", "%d/%m/%Y %H:%M:%S"))
        f = dt.datetime.strptime(finish, formats.get("finishExaminationDate", "%d/%m/%Y %H:%M:%S"))
    except ValueError:
        return  # value didn't come from the datetime coercion path (e.g. mapped as str)
    if f < s:
        result.errors.append(
            Msg(MessageCode.COERCE_DATE_BEFORE, {"finish": finish, "start": start})
        )
```

Update the call site in `coerce_row` (line 163) to `_check_dates(result, mapping)`.

Add to `tests/test_coerce.py`, following its existing style of building a `MappingConfig` and calling `coerce_row`:
- a test where both date columns use a **custom** `out_format` (e.g. `"%d/%m/%Y %H:%M"`) and finish < start → asserts a `COERCE_DATE_BEFORE` error IS emitted (this is the regression case — it passes silently before the fix);
- a test with the custom format and finish ≥ start → no error;
- confirm the existing default-format date-order test still passes unchanged.

**Verify**: `.venv/bin/pytest tests/test_coerce.py -q` → all pass, including the new custom-format case. Then check the fix actually changed behavior: `git stash && .venv/bin/pytest tests/test_coerce.py -q; git stash pop` → the new test FAILS on the stashed (pre-fix) code. (Skip this stash check if other steps' changes are already committed on the branch — verify via `git log --oneline` first, and only stash a clean single-step working tree.)

### Step 3: gitignore the cruft

Append to `.gitignore` under the `# OS` section (or a new `# Dev artifacts` section):

```
# Dev artifacts (smoke-test screenshots, promo-video workspace)
smoke_*.png
media/
```

**Verify**: `git status --short` no longer lists `smoke_busy.png`, `smoke_idle.png`, or `media/`; `git check-ignore smoke_idle.png media/` → prints both paths.

### Step 4: unstale the README version example

On `README.md` line 122, replace `1.3.0` with a placeholder consistent with the macOS block's auto-versioning, e.g.:

```powershell
# use the current app version (must match hssk.__version__):
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" /DMyAppVersion=<version> packaging\hssk_gui.iss
```

Keep the surrounding lines untouched.

**Verify**: `grep -n "MyAppVersion" README.md` → no hardcoded `1.3.0`.

### Step 5: full-suite gate

**Verify**: `.venv/bin/pytest -q` → all pass; `.venv/bin/ruff check . && .venv/bin/ruff format --check .` → clean; `.venv/bin/mypy` → clean.

## Test plan

- `tests/test_config.py`: `auth_profile_dir` permission test (POSIX-only skipif).
- `tests/test_coerce.py`: custom-`out_format` date-order violation → error (the regression test); custom-format happy path → no error.
- Patterns: existing tests in the same two files; env-override + `settings.cache_clear()` pattern from `tests/test_update_download.py:118-137`.
- Verification: `.venv/bin/pytest -q` → all pass, ≥3 new tests.

## Done criteria

- [ ] `.venv/bin/pytest -q` exits 0
- [ ] `grep -A4 "def auth_profile_dir" src/hssk/config.py | grep -c "0o700"` → 1
- [ ] `grep -n "formats.get" src/hssk/excel/coerce.py` matches (out_format-aware check)
- [ ] `git check-ignore smoke_idle.png media/` prints both
- [ ] `grep -c "MyAppVersion=1.3.0" README.md` → 0
- [ ] `.venv/bin/ruff check . && .venv/bin/ruff format --check .` exits 0; `.venv/bin/mypy` exits 0
- [ ] `git status` shows changes only in in-scope files
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back if:

- `_check_dates` or `auth_profile_dir` don't match the excerpts (drift).
- `tests/test_coerce.py` builds mappings in a way that can't express a custom `out_format` (would mean `ColumnSpec` drifted from the excerpt of `mapping.py:29`).
- Any existing test fails after Step 2 — the goldens pin `COERCE_DATE_BEFORE` wording; if wording-related tests break, you changed more than the parse format. Revert and report.
- The user's untracked `media/` or `smoke_*.png` files would be deleted by anything you're about to run — nothing in this plan deletes files; if you find yourself about to, stop.

## Maintenance notes

- Optional follow-up for the maintainer (deliberately out of scope): point `scripts/gui_smoke.py`'s default `HSSK_SMOKE_OUT` at the already-ignored `out/` dir, and decide whether `media/` should eventually be tracked (it's a promo-video workspace; gitignoring is reversible).
- If a third datetime target ever joins `examinationDate`/`finishExaminationDate` in a cross-field rule, extend the `formats` lookup — it already covers every `type: datetime` column.
- Reviewer focus: Step 2's `except ValueError: return` now only fires for values that didn't come from datetime coercion; confirm the new comment says exactly that.
