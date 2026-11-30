# Plan 002: Cover the installer handoff with tests and automate i18n parity

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 3443084..HEAD -- src/hssk_gui/main_window.py src/hssk_gui/i18n.py tests/test_gui_i18n.py tests/test_gui_threads.py tests/test_gui_install_update.py`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1
- **Effort**: S
- **Risk**: LOW
- **Depends on**: none (composes cleanly with plans/001; if 001 landed first, its changes don't touch `_install_update`)
- **Category**: tests
- **Planned at**: commit `3443084`, 2026-07-10

## Why this matters

Two test gaps, both cheap to close. First: `MainWindow._install_update` is the payoff of the v1.15 auto-updater — it launches the downloaded installer and (on Windows) closes the running app — and it has **zero** coverage: the only test that reaches it monkeypatches the whole method out. A regression in the platform dispatch, the Windows confirm-dialog gating, or the launch/close ordering would ship silently. Second: i18n vi/en parity is enforced by three hand-curated per-release key lists in `tests/test_gui_i18n.py`; the v1.15 keys are in none of them, so a future key added in only one language passes CI and renders as a raw key string to Vietnamese clinic operators. One automated sweep over the whole table replaces all three lists and removes the per-release maintenance chore.

## Current state

Relevant files:

- `src/hssk_gui/main_window.py` — `_install_update(path, html_url)` at lines 780–804 (excerpt below). Untested.
- `tests/test_gui_threads.py` — thread-lifecycle tests; `make_window` fixture at line 84 (local to this file, not in conftest). Line 363 stubs `_install_update` out with the comment "that behavior isn't this file's concern (see the file docstring)" — so the new coverage belongs in a **new file**, not here.
- `tests/test_gui_i18n.py` — lines 231–295 hold `_V140_KEYS` / `_UI_POLISH_KEYS` / `_DELETE_KEYS` plus three near-identical `test_*_keys_resolve_in_both_languages` functions.
- `src/hssk_gui/i18n.py` — `_STRINGS: dict[str, dict[str, str]]` (line 7), ~276 keys, each value expected to be `{"en": ..., "vi": ...}`. `tr(key)` returns the key itself when missing.

Excerpt — the untested method, `src/hssk_gui/main_window.py:780-804`:

```python
    def _install_update(self, path: Path, html_url: str) -> None:
        self.update_banner.clear()
        if sys.platform == "win32":
            confirmed = QMessageBox.question(
                self,
                tr("update_install_win_confirm_title"),
                tr("update_install_win_confirm"),
                QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
                QMessageBox.StandardButton.No,  # default to the safe choice
            )
            if confirmed != QMessageBox.StandardButton.Yes:
                return
            os.startfile(path)  # noqa: S606 — operator-confirmed installer launch
            self.close()
        elif sys.platform == "darwin":
            subprocess.Popen(["open", str(path)])
            self.update_banner.show_message(tr("update_install_mac_hint"), severity="success")
        else:
            # No scripted handoff on this platform — same fallback as a download failure.
            self.update_banner.show_message(
                tr("update_downloaded"),
                severity="info",
                link_text=tr("update_open_in_browser"),
                link_url=html_url,
            )
```

Note: `os.startfile` **only exists on Windows** — on macOS/Linux dev machines the attribute is absent from `os`, so tests must inject it with `monkeypatch.setattr(os, "startfile", stub, raising=False)`.

Excerpt — the pattern to replace, `tests/test_gui_i18n.py:254-258`:

```python
def test_v140_keys_resolve_in_both_languages() -> None:
    for lang in ("vi", "en"):
        set_language(lang)
        for key in _V140_KEYS:
            assert tr(key) != key, f"missing {lang} entry for {key}"
```

Conventions: pytest-qt tests use the `qtbot` fixture; `tests/conftest.py` provides shared fixtures (an autouse in-memory keyring backend among them) — check it before duplicating anything. `sys.platform` is read at call time inside `_install_update`, so `monkeypatch.setattr(sys, "platform", ...)` works. The i18n file keeps a module-level `_lang` reset by the autouse `_reset_language` fixture in `test_gui_i18n.py` — reuse that pattern.

## Commands you will need

| Purpose | Command | Expected on success |
|---------|---------|---------------------|
| New/changed tests | `.venv/bin/pytest tests/test_gui_install_update.py tests/test_gui_i18n.py -q` | all pass |
| Full suite | `.venv/bin/pytest -q` | 488+ passed (488 at baseline) |
| Lint | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | clean |
| Types | `.venv/bin/mypy` | clean |

## Scope

**In scope**:
- `tests/test_gui_install_update.py` (create)
- `tests/test_gui_i18n.py` (replace the three list-based tests)

**Out of scope** (do NOT touch):
- `src/hssk_gui/main_window.py` — this is a coverage plan; if a test reveals a real bug in `_install_update`, that's a STOP condition, not a license to fix it here.
- `src/hssk_gui/i18n.py` — unless the sweep finds a key genuinely missing a language, in which case STOP and report (at the planned-at commit all keys had both).
- The golden-wording tests in `test_gui_i18n.py` (everything above line 229) and `tests/golden/vi_messages_golden.json`.
- `tests/test_gui_threads.py` — its stub of `_install_update` stays; lifecycle is its concern, handoff is the new file's.

## Git workflow

- Branch: `advisor/002-install-handoff-and-i18n-tests`
- Commit style: `test: cover _install_update platform handoff; sweep i18n parity`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Create `tests/test_gui_install_update.py`

Module docstring: "Platform handoff of `MainWindow._install_update` — the branch `test_gui_threads.py` deliberately stubs out." Build a minimal window fixture by copying the shape of `make_window` from `tests/test_gui_threads.py:84` (read it first; reuse its mapping/monkeypatch setup — do not import the fixture across test files, duplicate the few lines instead, which is the existing convention there).

Write these tests (each stubs *before* calling `window._install_update(tmp_path / "Setup.exe", "https://example.com/rel")`):

1. `test_windows_confirm_yes_launches_and_closes` — `monkeypatch.setattr(sys, "platform", "win32")`; stub `QMessageBox.question` (patch it **where it's used**: `hssk_gui.main_window.QMessageBox.question`) to return `Yes`; record calls to a fake `os.startfile` via `monkeypatch.setattr(os, "startfile", recorder, raising=False)`; spy `window.close` with a wrapper that records then delegates. Assert: startfile called once with the path, and `close` called **after** startfile (record both into one ordered list).
2. `test_windows_confirm_no_aborts` — same setup, `question` returns `No`. Assert startfile **not** called and window still visible / `close` not called.
3. `test_macos_opens_dmg_and_hints` — platform `darwin`; `monkeypatch.setattr("hssk_gui.main_window.subprocess.Popen", recorder)`. Assert Popen called once with `["open", str(path)]`, `close` NOT called, and the banner shows (e.g. `window.update_banner.isVisible()` after `window.show()` + `qtbot.waitExposed`, or a recording stub on `update_banner.show_message` asserting `severity="success"` — the stub variant avoids needing the window exposed; prefer it).
4. `test_other_platform_falls_back_to_link` — platform `"linux"`; stub `update_banner.show_message` recorder. Assert called with `link_url="https://example.com/rel"` and that neither startfile nor Popen was invoked.

**Verify**: `.venv/bin/pytest tests/test_gui_install_update.py -q` → 4 passed.

### Step 2: Replace the three i18n key lists with one sweep

In `tests/test_gui_i18n.py`, delete `_V140_KEYS`, `_UI_POLISH_KEYS`, `_DELETE_KEYS` and their three test functions (lines 231–295). Add in their place:

```python
def test_every_ui_key_has_both_languages_nonempty() -> None:
    from hssk_gui.i18n import _STRINGS

    for key, langs in _STRINGS.items():
        assert set(langs) == {"vi", "en"}, f"{key}: has {set(langs)}, needs exactly vi+en"
        for lang, text in langs.items():
            assert isinstance(text, str) and text.strip(), f"{key}/{lang}: empty translation"
```

This is strictly stronger than the deleted tests (they asserted `tr(key) != key` for curated subsets; the sweep asserts presence + non-emptiness for every key). Keep the section comment (`# -- UI vocabulary keys resolve in both languages ---`) updated to describe the sweep.

**Verify**: `.venv/bin/pytest tests/test_gui_i18n.py -q` → all pass; `grep -c "_V140_KEYS\|_UI_POLISH_KEYS\|_DELETE_KEYS" tests/test_gui_i18n.py` → 0.

### Step 3: Full-suite gate

**Verify**: `.venv/bin/pytest -q` → all pass; `.venv/bin/ruff check . && .venv/bin/ruff format --check .` → clean; `.venv/bin/mypy` → clean.

## Test plan

This plan *is* tests; see Steps 1–2. Structural patterns: `tests/test_gui_threads.py` for window construction + monkeypatching worker classes; `test_gui_i18n.py`'s own `_reset_language` autouse fixture for language state. Verification: `.venv/bin/pytest -q` → all pass, 5 new/changed tests (4 handoff + 1 sweep), 3 old list-tests removed.

## Done criteria

- [ ] `.venv/bin/pytest -q` exits 0
- [ ] `tests/test_gui_install_update.py` exists with the 4 named tests
- [ ] `grep -c "_V140_KEYS" tests/test_gui_i18n.py` → 0
- [ ] `.venv/bin/ruff check . && .venv/bin/ruff format --check .` exits 0
- [ ] `.venv/bin/mypy` exits 0
- [ ] `git status` shows changes only in the two in-scope test files
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back if:

- A new handoff test fails because `_install_update`'s *behavior* differs from the excerpt (that's a product bug or drift — report it, do not patch `main_window.py`).
- The i18n sweep finds a key missing a language (product bug: report the key list, don't silently add translations).
- Constructing `MainWindow` in the new test file requires machinery beyond what `make_window` in `test_gui_threads.py` shows (e.g. hidden global state) — report rather than building elaborate scaffolding.

## Maintenance notes

- Future features add i18n keys with **no** test change now — the sweep covers them automatically. If someone adds a third language, the sweep's `== {"vi", "en"}` assertion is the single place to update.
- If `_install_update` grows a Linux handoff later, add a fifth test here mirroring the macOS one.
- Reviewer focus: the ordered startfile-then-close assertion in test 1 (that ordering is what makes the Windows installer able to replace files), and that test 2 asserts the *default-No* safety property.
