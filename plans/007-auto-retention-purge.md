# Plan 007: Opt-in launch-time purge of old report folders (PII retention)

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat a8b4fb6..HEAD -- src/hssk_gui/settings.py src/hssk_gui/preferences_dialog.py src/hssk_gui/main_window.py src/hssk/maintenance.py src/hssk/config.py src/hssk_gui/i18n.py CLAUDE.md tests/test_gui_prefs.py`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P3
- **Effort**: M
- **Risk**: MED — this permanently deletes patient-PII folders; the mitigations are default-OFF, an enable-time confirmation, and reuse of the already-tested `run-*`-only scanner
- **Depends on**: none (builds the design in `plans/designs/006-auto-retention.md`, which is approved)
- **Category**: direction (feature)
- **Planned at**: commit `a8b4fb6` (v1.16.0), 2026-07-10

## Why this matters

Every batch writes an `output/run-<stamp>/` folder containing patient PII (`results.xlsx`, raw
`search_response_row_N.json` dumps, dry-run payloads). Retention (`Settings.output_retention_days`,
default 90) exists but is enforced **only** via a manual File → "Purge old reports…" action that
non-technical clinic operators will never run — so PII accumulates on disk indefinitely. This adds an
**opt-in** (default OFF) preference that, when enabled, deletes report folders older than the
retention window at launch. It deliberately softens a documented "never automatic" stance to "never
automatic **unless the operator opts in**" — the safety comes from default-OFF, an explicit
confirmation the moment it's enabled, and reusing the existing scanner that only ever touches
`run-*` directories.

## Decisions already made (do not re-litigate — from the approved design)

1. **GUI-only.** No CLI flag / env var. Do not touch `src/hssk/cli.py` or engine `run*` signatures.
2. **The on/off flag lives in `UiSettings`** (GUI, per-machine), next to `check_updates`. The
   retention *window* stays in engine `Settings.output_retention_days` — do not move it.
3. **Default OFF.**
4. **Launch-time behavior**: if enabled, silently purge and show a **non-modal** info banner with the
   count. No per-launch confirmation (opt-in already gave consent). Silent no-op when nothing
   qualifies.
5. **Enable-time confirmation**: when the user ticks the box ON in Preferences, a one-time
   `QMessageBox` explains it permanently deletes old reports on each launch; declining reverts the
   checkbox. This is the informed-consent gate.
6. **Summary banner is a plain notice** (no link).

## Current state (verified at `a8b4fb6`)

### `src/hssk/maintenance.py` — reuse verbatim, do not modify
`find_old_runs(base, retention_days, *, now=None) -> list[Path]` returns `run-*` dirs older than the
window (`<= 0` → `[]`, disabled); `purge_runs(paths) -> int` best-effort `rmtree`, returns count.
Only ever touches `run-*` dirs directly under `base` (proven by `tests/test_maintenance.py`).

### `src/hssk_gui/main_window.py` — the launch hook + the base-computation to copy
`MainWindow.__init__` ([main_window.py:151-194](../src/hssk_gui/main_window.py)) ends with:
```python
        self._token_timer = QTimer(self)
        self._token_timer.setInterval(1000)
        self._token_timer.timeout.connect(self._tick_token)
        self._token_timer.start()

        if self._ui.check_updates:
            self._start_update_check()
```
`_purge_old_reports` ([main_window.py:339-361](../src/hssk_gui/main_window.py)) shows the exact
`base` computation to reuse and the manual-purge pattern:
```python
    def _purge_old_reports(self) -> None:
        # Report folders hold patient PII (results.xlsx, search_response_*.json). Deletion is only
        # ever operator-initiated + confirmed here — nothing is ever purged automatically.
        from hssk.maintenance import find_old_runs, purge_runs

        s = engine_settings()
        base = (s.data_dir / "output") if s.data_dir else output_dir()
        days = s.output_retention_days
        old = find_old_runs(base, days)
        if not old:
            self.error_banner.show_message(tr("msg_purge_none").format(days=days), severity="info")
            return
        confirmed = QMessageBox.question(...)  # Yes/No, No default
        if confirmed != QMessageBox.StandardButton.Yes:
            return
        removed = purge_runs(old)
        self.error_banner.show_message(tr("msg_purge_done").format(n=removed), severity="info")
```
`engine_settings` is imported at [main_window.py:47](../src/hssk_gui/main_window.py) (`from hssk.config
import settings as engine_settings`); `output_dir` is already imported in this module (used at
`:335`). `self.error_banner` (a `NoticeBanner`) exists after `_build_ui()`, so it is available by the
end of `__init__`. `QMessageBox` is already imported here (used in `_purge_old_reports`).

### `src/hssk_gui/settings.py` — where the flag goes
`UiSettings` ([settings.py:21-103](../src/hssk_gui/settings.py)) holds factory-default class constants
(`DELAY_DEFAULT`, `CHECK_UPDATES_DEFAULT = True`, …) and one property+setter per key. The
`check_updates` property ([settings.py:97-103](../src/hssk_gui/settings.py)) is the exact pattern to
copy:
```python
    CHECK_UPDATES_DEFAULT = True
    ...
    @property
    def check_updates(self) -> bool:
        return bool(self._s.value("check_updates", self.CHECK_UPDATES_DEFAULT, type=bool))

    @check_updates.setter
    def check_updates(self, value: bool) -> None:
        self._s.setValue("check_updates", value)
```

### `src/hssk_gui/preferences_dialog.py` — the checkbox + dirty-tracking wiring
- The "Application" group `_app_grp` is built at [preferences_dialog.py:171-186](../src/hssk_gui/preferences_dialog.py);
  the `_updates_check` checkbox there is the pattern to copy (created, tooltip, `setChecked(self._ui.check_updates)`,
  `app_form.addRow("", self._updates_check)`).
- `_run_values()` ([preferences_dialog.py:301-308](../src/hssk_gui/preferences_dialog.py)) returns the
  dict of current widget values (keys: `delay`, `limit`, `dry_run`, `check_updates`, `language`) — used
  for dirty-tracking snapshots.
- `_save_run_defaults()` ([preferences_dialog.py:404-420](../src/hssk_gui/preferences_dialog.py)) writes
  only changed keys: `if cur["check_updates"] != snap.get("check_updates"): self._ui.check_updates = cur["check_updates"]`.
- `_restore_run_defaults()` ([preferences_dialog.py:442-449](../src/hssk_gui/preferences_dialog.py))
  stages factory values: `self._updates_check.setChecked(UiSettings.CHECK_UPDATES_DEFAULT)`.
- `_connect_run_watchers` / `_watch` (around [preferences_dialog.py:285-299](../src/hssk_gui/preferences_dialog.py))
  connect each widget's change signal to the dirty-UI refresh — new checkbox must be watched too.

### i18n — where the keys go
`src/hssk_gui/i18n.py` `_STRINGS`: manual-purge keys at [i18n.py:197-207](../src/hssk_gui/i18n.py)
(`menu_purge_reports`, `dlg_purge_title`, `msg_purge_confirm`, `msg_purge_none`, `msg_purge_done`);
the app-settings keys at [i18n.py:536-556](../src/hssk_gui/i18n.py) (`grp_app_settings`,
`chk_check_updates`, `tip_check_updates`). Every key needs both `vi` and `en` (enforced by
`tests/test_gui_i18n.py::test_every_ui_key_has_both_languages_nonempty`).

### Docs stating "never automatic" (all three must change — §5 of the design)
- `CLAUDE.md:281-282`, `src/hssk/maintenance.py:7-9` (docstring), `src/hssk/config.py:47` (comment).

### Conventions
Engine boundary: no Qt in `src/hssk/` (this plan touches only GUI + docs there — `config.py`/
`maintenance.py` edits are comment/docstring only). Every user-facing string via `tr(key)`. Match the
surrounding widget-wiring idiom in `preferences_dialog.py`.

## Commands you will need

| Purpose | Command | Expected on success |
|---------|---------|---------------------|
| Targeted | `.venv/bin/pytest tests/test_gui_prefs.py tests/test_gui_i18n.py tests/test_maintenance.py -q` | all pass |
| New GUI tests | `.venv/bin/pytest tests/test_gui_auto_purge.py -q` | all pass |
| Full suite | `.venv/bin/pytest -q` | 509+ passed (509 at baseline) |
| Lint | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | clean |
| Types | `.venv/bin/mypy` | clean |

(509 is the v1.16.0 baseline; this plan adds tests, so the count rises.)

## Scope

**In scope**:
- `src/hssk_gui/settings.py` — one property + `AUTO_PURGE_DEFAULT`
- `src/hssk_gui/preferences_dialog.py` — checkbox + wiring + enable-time confirm
- `src/hssk_gui/main_window.py` — one launch-purge method + its call in `__init__`
- `src/hssk_gui/i18n.py` — new keys (both languages)
- `src/hssk/maintenance.py`, `src/hssk/config.py`, `CLAUDE.md` — docstring/comment edits only (§5)
- `tests/test_gui_prefs.py` — factory-constant assertion + prefs-key coverage
- `tests/test_gui_auto_purge.py` (create) — launch-purge behavior tests

**Out of scope** (do NOT touch):
- `src/hssk/cli.py` and any engine `run*` signature — GUI-only feature (Decision 1).
- `src/hssk/maintenance.py` **logic** — only its module docstring changes; the functions are reused
  as-is.
- The manual `_purge_old_reports` action — leave it exactly as-is.
- `Settings.output_retention_days` location/type — stays in engine `Settings`.
- Any `WorkerHandle`/threading — the purge runs inline (see Maintenance notes).

## Git workflow
- You are already in an isolated worktree; commit on whatever branch it is on.
- Commits per logical step; style: `feat: opt-in launch-time purge of old report folders`
- Do NOT push or open a PR.

## Steps

### Step 1: `UiSettings.auto_purge`
In `src/hssk_gui/settings.py`, add `AUTO_PURGE_DEFAULT = False` next to `CHECK_UPDATES_DEFAULT`, and an
`auto_purge` property+setter mirroring `check_updates` exactly (QSettings key `"auto_purge"`, `type=bool`).

**Verify**: `.venv/bin/python -c "from hssk_gui.settings import UiSettings; print(UiSettings.AUTO_PURGE_DEFAULT)"` → `False`.

### Step 2: i18n keys (both languages)
Add to `src/hssk_gui/i18n.py` `_STRINGS`:
- near the app-settings keys (`:536`): `chk_auto_purge`, `tip_auto_purge`
- near the purge keys (`:197`): `msg_auto_purge_done`, `dlg_auto_purge_enable_title`, `msg_auto_purge_enable_confirm`

Proposed strings (adjust the Vietnamese only for fluency, keep meaning; **the label must make
"permanently deletes" unmissable**):
```python
"chk_auto_purge": {
    "en": "Delete reports older than the retention window on launch",
    "vi": "Xoá báo cáo cũ hơn thời hạn lưu trữ khi khởi động",
},
"tip_auto_purge": {
    "en": "When on, each launch permanently deletes run-report folders older than the retention window (default 90 days). Off by default.",
    "vi": "Khi bật, mỗi lần khởi động sẽ xoá vĩnh viễn các thư mục báo cáo cũ hơn thời hạn lưu trữ (mặc định 90 ngày). Mặc định tắt.",
},
"msg_auto_purge_done": {
    "en": "Removed {n} old report folder(s) on launch.",
    "vi": "Đã xoá {n} thư mục báo cáo cũ khi khởi động.",
},
"dlg_auto_purge_enable_title": {
    "en": "Enable automatic cleanup?",
    "vi": "Bật tự động dọn dẹp?",
},
"msg_auto_purge_enable_confirm": {
    "en": "When enabled, each launch permanently deletes report folders older than {days} days. These contain patient data and cannot be recovered. Enable?",
    "vi": "Khi bật, mỗi lần khởi động sẽ xoá vĩnh viễn các thư mục báo cáo cũ hơn {days} ngày. Chúng chứa dữ liệu bệnh nhân và không thể khôi phục. Bật?",
},
```

**Verify**: `.venv/bin/pytest tests/test_gui_i18n.py::test_every_ui_key_has_both_languages_nonempty -q` → passes.
If `tests/test_gui_prefs.py` has a `_LABEL_KEYS`/`test_all_prefs_keys_translate` list that enumerates
prefs keys, add `chk_auto_purge`/`tip_auto_purge` there too (check first).

### Step 3: Preferences checkbox + wiring
In `src/hssk_gui/preferences_dialog.py`:
1. In `_build_general_tab` `_app_grp` block, add `self._auto_purge_check = QCheckBox(tr("chk_auto_purge"))`
   with `setToolTip(tr("tip_auto_purge"))`, `setChecked(self._ui.auto_purge)`, `app_form.addRow("", self._auto_purge_check)`
   — directly below `_updates_check`.
2. Add `"auto_purge": self._auto_purge_check.isChecked()` to `_run_values()`.
3. In `_save_run_defaults()`, add the changed-key write mirroring `check_updates`.
4. In `_restore_run_defaults()`, add `self._auto_purge_check.setChecked(UiSettings.AUTO_PURGE_DEFAULT)`.
5. Ensure the new checkbox is watched for dirty-tracking (whatever `_connect_run_watchers`/`_watch`
   does for `_updates_check`, do the same — likely `self._watch(self._auto_purge_check)`).
6. **Enable-time confirm**: connect `self._auto_purge_check.toggled` to a handler that, when the box goes
   **on**, pops `QMessageBox.question(self, tr("dlg_auto_purge_enable_title"),
   tr("msg_auto_purge_enable_confirm").format(days=engine_settings().output_retention_days), Yes|No, No)`;
   if not Yes, revert with `self._auto_purge_check.setChecked(False)` **guarded against re-entrancy**
   (block the checkbox's signals with `QSignalBlocker(self._auto_purge_check)` around the revert, or a
   re-entrancy flag) so the revert does not re-invoke the handler or corrupt dirty-tracking. Import
   `engine_settings` (`from hssk.config import settings as engine_settings`) if not already imported.

**STOP** if the dialog's dirty-tracking or Apply flow fights the `toggled`-revert in a way that needs
more than a `QSignalBlocker` (e.g. it double-counts dirty state or the revert doesn't stick) — report
what you observed rather than restructuring the dialog.

**Verify**: `.venv/bin/pytest tests/test_gui_prefs.py -q` → passes.

### Step 4: Launch-time purge in `MainWindow`
In `src/hssk_gui/main_window.py`, add a method near `_purge_old_reports`:
```python
    def _auto_purge_on_launch(self) -> None:
        # Opt-in (Preferences, default off): silently delete run-report folders older than the
        # retention window at startup, then report the count. Reuses the same run-*-only scanner as
        # the manual "Purge old reports" action; never runs mid-batch (this is __init__, before any
        # worker starts).
        if not self._ui.auto_purge:
            return
        from hssk.maintenance import find_old_runs, purge_runs

        s = engine_settings()
        base = (s.data_dir / "output") if s.data_dir else output_dir()
        old = find_old_runs(base, s.output_retention_days)
        if not old:
            return
        removed = purge_runs(old)
        if removed:
            self.error_banner.show_message(
                tr("msg_auto_purge_done").format(n=removed), severity="info"
            )
```
Call it once in `__init__`, immediately **before** the `if self._ui.check_updates:` block (so it runs
before any background job starts):
```python
        self._auto_purge_on_launch()

        if self._ui.check_updates:
            self._start_update_check()
```

**Verify**: `.venv/bin/ruff check src/hssk_gui/main_window.py` → passes.

### Step 5: Update the three "never automatic" docs (§5)
Edit the three statements so they are not stale-and-wrong. Keep edits minimal:
- `src/hssk/config.py:47` comment → mention the opt-in launch purge (GUI, default off).
- `src/hssk/maintenance.py:7-9` docstring → "never automatic **by default**; … only when the operator
  has opted in, from a launch-time purge. The engine helpers themselves never delete on their own."
- `CLAUDE.md:281-282` → retention "is **not** enforced automatically **by default**; an operator may
  opt in via Preferences to a launch-time purge (default off)…".

(Exact replacement wording is in `plans/designs/006-auto-retention.md` §5 — match its intent.)

**Verify**: `grep -rn "never.*enforced automatically\b" src/hssk/config.py CLAUDE.md` shows the softened
wording (no bare "never … automatically" without the opt-in caveat).

### Step 6: Tests
1. `tests/test_gui_prefs.py::test_ui_settings_factory_constants` — add `assert UiSettings.AUTO_PURGE_DEFAULT is False`.
2. Create `tests/test_gui_auto_purge.py` modeled on `tests/test_gui_threads.py`'s window construction
   (copy its `make_window` fixture shape — it builds a `MainWindow` with a stub mapping and a persisted
   fake token; do not import fixtures across files, duplicate the few lines, matching the repo
   convention). Tests, monkeypatching `hssk_gui.main_window.find_old_runs` / `purge_runs` (or the
   `hssk.maintenance` names as imported):
   - **flag off** → neither `find_old_runs` nor `purge_runs` called at launch.
   - **flag on + 2 stale dirs** → `purge_runs` called with those dirs; banner shows the count (assert
     via a recording stub on `window.error_banner.show_message`, `severity="info"`).
   - **flag on + none stale** → `purge_runs` not called, no banner.
   - **mid-batch safety** → the purge runs during `__init__`, before any `_*_handle` worker exists
     (assert `find_old_runs` was called and all `_run_handle`/`_validate_handle`/… are `None` at the
     point it fires — simplest: assert the purge happened and no worker handle is set after construction).

   To set `auto_purge` on for a test: `UiSettings().auto_purge = True` before constructing the window
   (QSettings is process-global; the `make_window` pattern already manipulates `UiSettings` — reset it
   in a fixture/teardown so tests don't leak state).

**Verify**: `.venv/bin/pytest tests/test_gui_auto_purge.py tests/test_gui_prefs.py -q` → all pass.

### Step 7: Full gate
**Verify**: `.venv/bin/pytest -q` → all pass; `.venv/bin/ruff check . && .venv/bin/ruff format --check .` → clean; `.venv/bin/mypy` → clean.

## Test plan
See Step 6. Engine side needs no new tests (`find_old_runs`/`purge_runs` unchanged, already covered by
`tests/test_maintenance.py`). The i18n sweep auto-covers the new keys. Model the window tests on
`tests/test_gui_threads.py`; model the factory-constant assertion on the existing
`test_ui_settings_factory_constants`.

## Done criteria
- [ ] `.venv/bin/pytest -q` exits 0; ruff/format/mypy clean
- [ ] `grep -n "auto_purge" src/hssk_gui/settings.py src/hssk_gui/preferences_dialog.py src/hssk_gui/main_window.py` — all three match
- [ ] `grep -n "AUTO_PURGE_DEFAULT" src/hssk_gui/settings.py` matches; default is `False`
- [ ] `tests/test_gui_auto_purge.py` exists with the 4 named behaviors and passes
- [ ] The three docs no longer claim retention is unconditionally "never automatic" (Step 5 grep)
- [ ] `src/hssk/cli.py` is unchanged (`git status` — GUI-only feature)
- [ ] `git status` shows changes only in in-scope files
- [ ] `plans/README.md` status row updated

## STOP conditions
Stop and report back if:
- The `MainWindow.__init__` tail or `_purge_old_reports` no longer match the excerpts (drift).
- The Preferences dirty-tracking / Apply flow fights the enable-time `toggled`-revert beyond a
  `QSignalBlocker` guard (Step 3).
- Constructing `MainWindow` in the new test file needs machinery beyond what `tests/test_gui_threads.py`
  shows.
- You find a per-status or per-widget registry that a new checkbox/label must also be added to and it
  isn't obvious from the patterns above — report rather than guessing.
- Implementing this cleanly appears to require touching `src/hssk/cli.py`, engine `run*` signatures, or
  `maintenance.py` logic (it must not).

## Maintenance notes
- **Threading**: `purge_runs` is synchronous `rmtree`. Inline in `__init__` is fine for the
  steady-state trickle (a few aged dirs). If a huge first-enable backlog ever blocks launch
  perceptibly, move just the `purge_runs` call to a one-shot worker (`run_in_thread`, `worker_thread.py`)
  — deferred, not needed now.
- The enable-time confirm is the informed-consent gate; the launch banner is the after-the-fact
  receipt. Reviewer should confirm the checkbox label itself says "permanently deletes … on launch"
  (a user who never opens the tooltip must still understand it).
- Retention keys on directory **mtime** (`find_old_runs`); acceptable for today's write-once run dirs.
- Any future third "batch mode" that writes run dirs is already covered — the scanner is mode-agnostic.
