# Design: opt-in automatic retention purge for run reports

**Status: awaiting maintainer decision** — if approved, a build plan should be added to `plans/` as
the next number (007). This document changes no code; it is the decision artifact for the
audit finding "retention is manual-only, so patient-PII run folders accumulate forever on clinic
disks." Grounded against HEAD `3443084` (all `file:line` references confirmed by direct read).

This deliberately revisits a **documented decision**: `CLAUDE.md`, `maintenance.py`, and `config.py`
all state deletion is "never automatic." The proposal is the *safest* way to soften that to
"never automatic **unless the operator opts in**" — opt-in, default OFF, visible summary. The
maintainer decides; §7 lists what only they can settle.

---

## 0. Where the enablement flag belongs (UiSettings vs engine Settings)

**Recommendation: the on/off flag lives in `UiSettings` (GUI, per-machine); the retention *window*
stays in engine `Settings`.** Rationale, from the code:

- `output_retention_days` already lives in engine `Settings` ([config.py:46-48](../../src/hssk/config.py)),
  is `HSSK_*`-env-overridable, and is *shared* with the existing manual purge. "How old is old" is an
  engine policy knob — leave it there.
- Whether the **GUI auto-purges at launch** is a GUI behavior: it drives a GUI action, wants to be
  per-user/per-machine, and belongs next to `check_updates` — itself a launch-time GUI toggle already
  in `UiSettings` ([settings.py:97-103](../../src/hssk_gui/settings.py)). Putting it in engine
  `Settings` would wrongly imply the CLI honors it (it must not — see §7 Q1).

So: engine owns the *threshold*; GUI owns the *"act on it automatically"* switch. This mirrors the
existing split where `check_updates` (GUI) gates whether the update-check *runs*, independent of any
engine config.

## 1. Behavior

On GUI launch, **if** `UiSettings.auto_purge` is true:

1. Compute `base` exactly as the existing code does — do not reinvent it:
   `base = (s.data_dir / "output") if s.data_dir else output_dir()` where `s = engine_settings()`
   (verbatim from [main_window.py:334-335](../../src/hssk_gui/main_window.py) `_open_reports_root` /
   `:344-345` `_purge_old_reports`).
2. `old = find_old_runs(base, s.output_retention_days)`
   ([maintenance.py:23](../../src/hssk/maintenance.py)).
3. If `old` is non-empty: `removed = purge_runs(old)`
   ([maintenance.py:37](../../src/hssk/maintenance.py)), then show a **non-modal** one-line banner
   ("Removed N report folder(s) older than D days"). **No confirmation dialog on the automatic path**
   — that is what "opt-in" buys; the user already consented by enabling it. New i18n key(s), vi+en.
4. If `old` is empty: do nothing, show nothing (silent no-op).

The manual **File → "Purge old reports…"** action ([main_window.py:339-361](../../src/hssk_gui/main_window.py))
stays exactly as-is, keeping its Yes/No confirm — it remains the way to purge on demand regardless of
the toggle.

## 2. Default: OFF

`UiSettings.AUTO_PURGE_DEFAULT = False` (mirroring the `CHECK_UPDATES_DEFAULT` / `DRY_RUN_DEFAULT`
class-constant pattern at [settings.py:24-28](../../src/hssk_gui/settings.py)). The feature does
nothing until the operator explicitly turns it on.

Turning it on happens in **Preferences → General → "Application settings"** group (`_app_grp`,
[preferences_dialog.py:171-177](../../src/hssk_gui/preferences_dialog.py)), a new `QCheckBox` directly
below the existing "Check for updates" box. Wire it through the existing dirty-tracking plumbing:
add `"auto_purge": self._auto_purge_check.isChecked()` to `_run_values()`
([preferences_dialog.py:301-308](../../src/hssk_gui/preferences_dialog.py)), persist in
`_save_run_defaults()`, reset in `_restore_run_defaults()`
([preferences_dialog.py:442-448](../../src/hssk_gui/preferences_dialog.py)).

**Exact proposed strings** (add to `i18n.py` `_STRINGS`, both languages — the sweep test from plan 002
will enforce parity):

| key | en | vi |
|---|---|---|
| `chk_auto_purge` | `Delete reports older than the retention window on launch` | `Xoá báo cáo cũ hơn thời hạn lưu trữ khi khởi động` |
| `tip_auto_purge` | `When on, each launch permanently deletes run-report folders older than the retention window (default 90 days). Off by default.` | `Khi bật, mỗi lần khởi động sẽ xoá vĩnh viễn các thư mục báo cáo cũ hơn thời hạn lưu trữ (mặc định 90 ngày). Mặc định tắt.` |
| `msg_auto_purge_done` | `Removed {n} old report folder(s) on launch.` | `Đã xoá {n} thư mục báo cáo cũ khi khởi động.` |

(Wording is a proposal; the checkbox label must make "permanently deletes" unmissable because this is
patient PII. Final copy is a maintainer call — §7 Q3.)

## 3. Safety rails

- **Never mid-batch.** Runs at launch only, before any worker starts. The `QLockFile` single-instance
  guard ([app.py:46-50](../../src/hssk_gui/app.py)) means no other HSSK instance is mid-run, and the
  RunLock is not held at launch — so a launch purge cannot race a batch.
- **Only `run-*` dirs.** `find_old_runs` already refuses to touch anything but `run-*` directories
  directly under `base` — `test_find_old_runs_selects_only_stale_dirs`
  ([test_maintenance.py:23-37](../../tests/test_maintenance.py)) proves a `browser-profile/` dir and a
  `ledger.jsonl` file at the same level are ignored even when ancient. Reuse it verbatim; do not write
  a second scanner.
- **Retention-window kill switch.** `output_retention_days <= 0` makes `find_old_runs` return `[]`
  ([maintenance.py:30](../../src/hssk/maintenance.py), `test_find_old_runs_retention_zero_disables`) —
  so setting the window to 0 disables purging even with the toggle on. Keep that; it's a useful escape
  hatch.
- **First-enable is explicit (recommended).** The dangerous moment is the *first* launch after enabling
  on a machine with a large backlog (potentially hundreds of PII folders vanishing silently). Proposal:
  when the user ticks the box in Preferences and applies, immediately run the **existing confirmed**
  `_purge_old_reports` flow once (Yes/No, count shown) so the initial cleanup is seen and approved;
  every subsequent *launch* is then silent. This front-loads the one moment that deserves a
  confirmation without nagging on every launch. (Alternative in §7 Q2.)

## 4. Where the code goes

**Recommendation: a small private method on `MainWindow`, called from `MainWindow.__init__` after UI
construction, not from `app.main`.** Reasons:

- The summary needs a banner to display in; `MainWindow` owns `update_banner`/`error_banner`. `app.main`
  ([app.py:34-57](../../src/hssk_gui/app.py)) is deliberately thin and delegates all UI to `MainWindow`.
- It already reads `engine_settings()` and computes `base` the same way in `_purge_old_reports`, so the
  new method sits naturally beside it and reuses that helper logic.

**Threading:** `purge_runs` is synchronous `shutil.rmtree`. For the common steady-state case (a handful
of aged folders per launch) this is sub-100ms — run it inline in `__init__`. It does **not** justify the
`WorkerHandle`/`QThread` machinery (`worker_thread.py`), which exists for network jobs. The only case
that could block perceptibly is the first-enable backlog — and §3's recommendation routes that through
the *manual confirmed* path at enable time (not launch), so the launch path only ever faces the
steady-state trickle. If profiling later shows launch-time blocking, the fallback is to move just the
`purge_runs` call to a one-shot worker following the `run_in_thread` pattern in
[worker_thread.py](../../src/hssk_gui/worker_thread.py) — noted, not recommended up front.

## 5. Docs to update (current text → proposed replacement)

All three "never automatic" statements must change if this ships, or they become stale-and-wrong
(itself an audit finding):

**a) `CLAUDE.md:281-282`** — current:
> `maintenance.find_old_runs`/`purge_runs` back the File → "Purge old reports…" action — retention
> (`Settings.output_retention_days`, default 90) is **never** enforced automatically, only via that
> confirmed action.

proposed:
> …retention (`Settings.output_retention_days`, default 90) is **not** enforced automatically **by
> default**; an operator may opt in via Preferences to a launch-time purge (default off), and the
> File → "Purge old reports…" action is always available for on-demand, confirmed cleanup.

**b) `maintenance.py:7-9`** (module docstring) — current:
> Deletion is **never automatic**: the GUI calls these only from an explicit, confirmed "Purge old
> reports" action.

proposed:
> Deletion is **never automatic by default**: the GUI calls these from the explicit, confirmed "Purge
> old reports" action, and — only when the operator has opted in — from a launch-time purge. The engine
> helpers themselves never delete on their own; a caller always decides.

**c) `config.py:47`** (comment) — current:
> `# "Purge old reports" action. Retention is never enforced automatically — see maintenance.py.`

proposed:
> `# "Purge old reports" action, or an opt-in launch-time purge (GUI, default off). Never automatic`
> `# by default — see maintenance.py.`

Also: a prominent **CHANGELOG** entry — operators must not be surprised by reports disappearing.

## 6. Test-plan sketch

- **Engine side**: no new engine code — `find_old_runs`/`purge_runs` are unchanged and already covered
  ([test_maintenance.py](../../tests/test_maintenance.py)). Nothing to add here.
- **GUI preference persistence** (extend `tests/test_gui_prefs.py`): ticking the box and applying sets
  `UiSettings().auto_purge` true; `_restore_run_defaults` resets it to `AUTO_PURGE_DEFAULT` (False).
- **Launch behavior** (extend `tests/test_gui_threads.py`-style window tests, monkeypatching
  `find_old_runs`/`purge_runs`):
  - flag on + `find_old_runs` returns 2 dirs → `purge_runs` called with those 2, success banner shows N.
  - flag off → neither `find_old_runs` nor `purge_runs` called at launch.
  - flag on + `find_old_runs` returns `[]` → `purge_runs` not called, no banner.
  - assert the purge runs **before** any worker handle is created (mid-batch-safety property).
- **i18n**: the plan-002 sweep (`test_every_ui_key_has_both_languages_nonempty`) auto-covers the new
  keys once added; no bespoke test needed.

## 7. Open questions for the maintainer (only these are undecidable from the code)

1. **CLI parity?** Should `hssk run`/`update`/`delete` gain an equivalent (e.g. a `--purge-old` flag or
   an `HSSK_AUTO_PURGE` env)? Recommendation: **no** — keep this GUI-only. The CLI is the debugging
   frontend for technical users who can run the manual purge; auto-deletion is a non-technical-operator
   convenience. Keeping it GUI-only is also why the flag belongs in `UiSettings` (§0). Confirm.
2. **First-enable UX** (§3): run the confirmed manual purge once at enable time (recommended), or simply
   let the first *launch* after enabling be silent like every other? The former avoids a surprising
   silent mass-delete; the latter is simpler. Maintainer's call on how much hand-holding.
3. **Copy**: the checkbox label wording (§2) — is "permanently deletes … on launch" prominent enough,
   or should enabling it also pop a one-time explanatory dialog?
4. **Summary banner**: should the "Removed N folders" banner link to the reports root (so the operator
   can see what remains), or stay a plain notice? Cheap either way.
5. **Scope of "old"**: retention currently keys on directory **mtime** (`find_old_runs` uses
   `st_mtime`). A run dir's mtime is its creation time in practice, but if anything ever re-touches a
   run dir, its clock resets. Acceptable? (It is for today's write-once run dirs — flagging for
   completeness.)

---

## Appendix: effort estimate if approved (coarse)

S–M. No new engine code. GUI: one `UiSettings` property (+ class-constant default), one checkbox wired
into existing dirty-tracking, one `MainWindow` launch method (~15 lines) reusing the existing
`base`-computation and `find_old_runs`/`purge_runs`, 3 i18n keys, ~4 GUI tests, and the three doc edits
in §5. No new dependencies, no threading, no engine-boundary changes.
