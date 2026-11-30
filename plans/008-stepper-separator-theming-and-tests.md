# Plan 008: Fix the safety-stepper separator theming bug and add its first tests

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat bd5d380..HEAD -- src/hssk_gui/components/stepper.py`
> If `src/hssk_gui/components/stepper.py` changed since this plan was written,
> compare the "Current state" excerpts against the live code before proceeding;
> on a mismatch, treat it as a STOP condition. (Note: at plan time the working
> tree had one uncommitted, unrelated tweak on line 47 — `setContentsMargins`
> `0,0,0,0` → `4,4,4,4`. That line is **not** in this plan's edit region and
> does not affect this work; ignore it either way.)

## Status

- **Priority**: P2
- **Effort**: S
- **Risk**: LOW
- **Depends on**: none
- **Category**: bug + tests
- **Planned at**: commit `bd5d380`, 2026-07-11
- **Issue**: —

## Why this matters

The `SafetyStepper` widget (the "Login → File → Validated → Dry-run/Commit"
strip at the top of the main window) re-themes itself when the OS switches
between Light and Dark mode — every element **except** the `→` separator arrows.
Those arrows are styled exactly once, in the constructor, and never restyled,
so after a live theme switch they keep the *previous* scheme's `muted` grey
(`#6e7781` in light vs `#8b949e` in dark) while everything around them updates.
It's a small but real visual defect, and the widget has **zero** test coverage
even though every other GUI component in this repo is tested. This plan fixes
the re-theming and adds `tests/test_gui_stepper.py`, whose separator test is
the regression guard for the fix.

## Current state

Files:

- `src/hssk_gui/components/stepper.py` — the whole widget (74 lines): a private
  `_Step` pill class plus the public `SafetyStepper`. This is the only source
  file this plan modifies.
- `src/hssk_gui/main_window.py` — the sole consumer. Constructs `SafetyStepper`
  (`main_window.py:212`) and drives it through `_refresh_stepper()`
  (`main_window.py:1021-1028`), which is called on state changes, on language
  switch (`retranslate`), and on OS theme switch (`on_theme_changed`), all via
  `_refresh_run_controls`. **Read-only reference — do not modify.**
- `src/hssk_gui/theme.py` — `theme.color(token)` returns the hex for a token in
  the *currently active* scheme; `theme.current_scheme()` returns `"dark"`/
  `"light"` by reading `QGuiApplication.styleHints().colorScheme()`. The `muted`
  token is `{"light": "#6e7781", "dark": "#8b949e"}` (`theme.py:29`). **Read-only
  reference.**

The bug, exactly. In `SafetyStepper.__init__` the separators are created as
throwaway locals and styled once (`stepper.py:44-62`):

```python
    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        lay = QHBoxLayout(self)
        lay.setContentsMargins(4, 4, 4, 4)
        lay.setSpacing(theme.SPACING["md"])
        self._login = _Step()
        self._file = _Step()
        self._validated = _Step()
        self._mode = _Step()
        for i, step in enumerate((self._login, self._file, self._validated, self._mode)):
            if i > 0:
                sep = QLabel("→")
                sep.setStyleSheet(f"color: {theme.color('muted')};")
                lay.addWidget(sep)
            lay.addWidget(step)
        lay.addStretch(1)
        # MainWindow calls update_state() once during construction (via _update_start_enabled);
        # this initial paint only covers the instant before that.
        self.update_state(logged_in=False, file_chosen=False, validated=False, dry_run=True)
```

`update_state` re-renders the four `_Step`s from scratch every call (this is
also the theme/language re-render path) but never touches the separators
(`stepper.py:64-73`):

```python
    def update_state(
        self, *, logged_in: bool, file_chosen: bool, validated: bool, dry_run: bool
    ) -> None:
        """Re-render every step from scratch — also how language/theme changes propagate here,
        since MainWindow re-invokes this (via _refresh_run_controls/_update_start_enabled) on
        both retranslate() and on_theme_changed()."""
        self._login.set_state(tr("step_login"), done=logged_in)
        self._file.set_state(tr("step_file"), done=file_chosen)
        self._validated.set_state(tr("step_validated"), done=validated)
        self._mode.set_state(tr("step_dryrun") if dry_run else tr("step_commit"), done=not dry_run)
```

For reference, `_Step.set_state` (already correct — restyles on every call, the
pattern to mirror for the separators) (`stepper.py:32-38`):

```python
    def set_state(self, label: str, *, done: bool) -> None:
        self._text.setText(label)
        self._glyph.setText("✓" if done else "○")
        token = "success" if done else "muted"
        style = f"color: {theme.color(token)};"
        self._glyph.setStyleSheet(style + " font-weight: bold;")
        self._text.setStyleSheet(style)
```

### Repo conventions to follow

- **GUI tests use `pytest-qt`**: the `qtbot` fixture provides the `QApplication`;
  register every widget with `qtbot.addWidget(w)`. The platform is offscreen.
  Reaching into "private" attributes (`w._foo`) in tests is normal here — see
  `tests/test_gui_confirm_dialog.py` (`dlg._buttons`, `dlg._reset_language`).
- **Language reset fixture**: GUI test files that switch language use an
  `autouse` fixture that restores Vietnamese after each test. Copy it verbatim
  from `tests/test_gui_confirm_dialog.py:29-32`:
  ```python
  @pytest.fixture(autouse=True)
  def _reset_language() -> Iterator[None]:
      yield
      set_language("vi")
  ```
- **i18n**: user-facing strings come from `tr(key)`; `set_language("en"|"vi")`
  switches. Keys for this widget: `step_login`, `step_file`, `step_validated`,
  `step_dryrun`, `step_commit` (defined `src/hssk_gui/i18n.py:18-22`).
- Type hints everywhere; `from __future__ import annotations` at the top of new
  modules (the repo runs `mypy`).

## Commands you will need

| Purpose   | Command                                                        | Expected on success        |
|-----------|----------------------------------------------------------------|----------------------------|
| Tests (file) | `.venv/bin/pytest -q tests/test_gui_stepper.py`             | all pass                   |
| Tests (all)  | `.venv/bin/pytest -q`                                       | all pass (no regressions)  |
| Lint      | `.venv/bin/ruff check . && .venv/bin/ruff format --check .`     | exit 0                     |
| Typecheck | `.venv/bin/mypy`                                               | exit 0, no errors          |

(These are the exact commands from `CLAUDE.md`; `pyproject.toml` sets
`pythonpath=src` so imports like `from hssk_gui.components.stepper import ...`
resolve under pytest.)

## Scope

**In scope** (the only files you should modify):
- `src/hssk_gui/components/stepper.py`
- `tests/test_gui_stepper.py` (create)

**Out of scope** (do NOT touch, even though they look related):
- `src/hssk_gui/main_window.py` — the stepper's consumer already calls
  `update_state` on every theme/language/state change; the fix belongs entirely
  inside the widget. Do not change how the main window drives it.
- `src/hssk_gui/theme.py` — the `muted` token and `current_scheme()` are correct;
  the bug is that the separators don't re-read them.
- The `_Step` class and the `update_state` step-rendering logic (glyph/color
  mapping, the `done=not dry_run` inversion) — these are correct; only *add*
  separator restyling.
- Do not change any i18n keys, wording, or the visible glyphs (`✓`/`○`/`→`).

## Git workflow

- Branch: `advisor/008-stepper-separator-theming` (create off the current branch).
- One commit is fine (small change). Message style is Conventional Commits — the
  repo's history uses `fix: …` / `feat: …` (e.g. `git log` shows
  `fix: browser-profile perms, out_format-aware date check, repo hygiene, README (#36)`).
  Suggested: `fix: re-theme safety-stepper separators on light/dark switch`.
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Make the separators re-theme

In `src/hssk_gui/components/stepper.py`, keep references to the separator labels
and restyle them from `update_state` (mirroring how `_Step.set_state` already
restyles on every call).

1a. In `__init__`, collect the separators into an instance list and stop styling
them inline. Replace the construction loop so it reads:

```python
        self._seps: list[QLabel] = []
        for i, step in enumerate((self._login, self._file, self._validated, self._mode)):
            if i > 0:
                sep = QLabel("→")
                self._seps.append(sep)
                lay.addWidget(sep)
            lay.addWidget(step)
        lay.addStretch(1)
```

(The one-time `sep.setStyleSheet(...)` line is removed — the initial color now
comes from the `update_state(...)` call already present at the end of `__init__`,
so the separators are styled on first paint too. No initial-color regression.)

1b. At the end of `update_state`, after the four `set_state` calls, restyle the
separators for the current scheme:

```python
        sep_style = f"color: {theme.color('muted')};"
        for sep in self._seps:
            sep.setStyleSheet(sep_style)
```

**Verify**: `.venv/bin/ruff check src/hssk_gui/components/stepper.py && .venv/bin/mypy`
→ exit 0, no errors.

### Step 2: Add `tests/test_gui_stepper.py`

Create the file with the tests below. Model its structure on
`tests/test_gui_confirm_dialog.py` (imports, the `_reset_language` autouse
fixture, `qtbot.addWidget`, reaching into private attributes).

Key facts the tests rely on:
- `SafetyStepper()` builds four `_Step`s: `._login`, `._file`, `._validated`,
  `._mode`, and (after step 1) a `._seps` list of three `QLabel` separators.
- Each `_Step` exposes `._glyph` and `._text` `QLabel`s; read `.text()` for the
  glyph char and `.styleSheet()` for the color string.
- Done → glyph `"✓"`, color token `success`; not-done → glyph `"○"`, token
  `muted`. `theme.color("success")`/`theme.color("muted")` give the active-scheme
  hex to assert against.
- The mode step inverts: `dry_run=True` → label `tr("step_dryrun")`, **not** done
  (`○`); `dry_run=False` → label `tr("step_commit")`, done (`✓`).
- Force the color scheme in the separator test with
  `QGuiApplication.styleHints().setColorScheme(Qt.ColorScheme.Dark | .Light)`,
  and restore it in a fixture so it can't leak into other tests.

Write these tests:

1. `test_all_step_keys_translate` — parametrized over `["en", "vi"]`: for each of
   `step_login`, `step_file`, `step_validated`, `step_dryrun`, `step_commit`,
   assert `tr(key)` is non-empty and `!= key` (didn't fall through). (Mirror
   `test_all_confirm_keys_translate` in the confirm-dialog test.)
2. `test_done_step_shows_success_check` — build a `SafetyStepper`, call
   `update_state(logged_in=True, file_chosen=True, validated=True, dry_run=True)`,
   assert `stepper._login._glyph.text() == "✓"` and `theme.color("success")` is a
   substring of `stepper._login._glyph.styleSheet()`.
3. `test_incomplete_step_shows_muted_circle` — same widget, assert
   `stepper._mode._glyph.text() == "○"` (dry-run → mode not done) and
   `theme.color("muted")` is in `stepper._mode._text.styleSheet()`.
4. `test_mode_step_inverts_with_dry_run` — assert that with `dry_run=True` the
   mode label is `tr("step_dryrun")` and its glyph is `"○"`; after
   `update_state(..., dry_run=False)` the label is `tr("step_commit")` and the
   glyph is `"✓"`. (Set language to `"en"` for stable label comparison, or
   compare against `tr(...)` directly.)
5. `test_separators_retheme_on_scheme_change` — **the regression test for step 1**:
   - Force dark: `QGuiApplication.styleHints().setColorScheme(Qt.ColorScheme.Dark)`,
     call `stepper.update_state(logged_in=False, file_chosen=False,
     validated=False, dry_run=True)`, assert every separator's `.styleSheet()`
     contains `theme.color("muted")` (which now resolves to the dark hex,
     `#8b949e`), and assert it does **not** contain the light hex `#6e7781`.
   - Force light and repeat: each separator's stylesheet contains `#6e7781` and
     not `#8b949e`.
   - Use `stepper._seps` for the separators. Restore the scheme in teardown.

   To make the scheme restore robust, add an `autouse` fixture that captures
   `QGuiApplication.styleHints().colorScheme()` before the test and calls
   `setColorScheme(...)` back to it afterward (fall back to
   `Qt.ColorScheme.Unknown` if capture is unavailable).

**Verify**: `.venv/bin/pytest -q tests/test_gui_stepper.py` → all pass (5 test
functions; test 1 runs twice via parametrize).

### Step 3: Full-suite + lint + type gate

**Verify**:
- `.venv/bin/pytest -q` → all pass, no regressions.
- `.venv/bin/ruff check . && .venv/bin/ruff format --check .` → exit 0.
- `.venv/bin/mypy` → exit 0.

## Test plan

- New file `tests/test_gui_stepper.py`, 5 test functions (see step 2), following
  the structure of `tests/test_gui_confirm_dialog.py`.
- Cases covered: i18n key resolution (happy path, both languages); done-state
  glyph+color; not-done-state glyph+color; the `dry_run` mode inversion; and the
  **separator re-theming regression** (dark→light hex swap), which is the direct
  guard for the step-1 fix.
- Verification: `.venv/bin/pytest -q tests/test_gui_stepper.py` → all pass.

## Done criteria

Machine-checkable. ALL must hold:

- [ ] `.venv/bin/pytest -q` exits 0 (whole suite green).
- [ ] `tests/test_gui_stepper.py` exists and its 5 tests pass.
- [ ] `.venv/bin/ruff check . && .venv/bin/ruff format --check .` exits 0.
- [ ] `.venv/bin/mypy` exits 0.
- [ ] `grep -n "_seps" src/hssk_gui/components/stepper.py` shows the list is
      populated in `__init__` and iterated in `update_state`.
- [ ] `git status --porcelain` shows only `src/hssk_gui/components/stepper.py`
      and `tests/test_gui_stepper.py` changed/added (plus the pre-existing,
      unrelated margin tweak on that same file if it was already staged/modified).
- [ ] `plans/README.md` status row for 008 updated.

## STOP conditions

Stop and report back (do not improvise) if:

- The `__init__` or `update_state` code in `src/hssk_gui/components/stepper.py`
  doesn't match the "Current state" excerpts (the widget was refactored since
  this plan was written).
- `QGuiApplication.styleHints().setColorScheme(...)` has no effect in the test
  environment (the separator test can't observe a scheme change) — report it
  rather than deleting the assertion; there may be a Qt-version constraint worth
  a different approach.
- A verification command fails twice after a reasonable fix attempt.
- The fix appears to require touching `main_window.py` or `theme.py` (it should
  not — the consumer already re-invokes `update_state` on theme change).

## Maintenance notes

For the human/agent who owns this code after the change lands:

- **The re-theme contract is "everything visible in the strip is restyled inside
  `update_state`."** If a future change adds another statically-styled child
  widget to `SafetyStepper` (an icon, a badge), it must be restyled in
  `update_state` too, or it will reintroduce exactly this bug. The separator test
  is the tripwire — keep it.
- A reviewer should confirm the separators are no longer styled in `__init__`
  (single styling path, in `update_state`) and that the initial paint still has
  the right color (it does, because `__init__` ends with an `update_state` call).
- **Deferred, intentionally out of scope**: the mode step paints `Commit`
  green/`✓` and the safe `Dry-run` muted/`○` (`stepper.py:73`). Whether that
  reads backwards for a *safety* stepper is a UX judgment for the maintainer, not
  a bug — left unchanged here. Accessible names for the glyph labels (screen
  readers get bare `✓`/`○`) were also considered and deferred as low-priority for
  this audience.
