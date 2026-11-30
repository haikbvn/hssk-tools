# Plan 012: Polar-licensed app — a purchased license key is required to use HSSK Tools (no free tier)

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git diff --stat 8b467af..HEAD -- src/hssk/config.py src/hssk/cli.py src/hssk_gui/app.py src/hssk_gui/main_window.py src/hssk_gui/i18n.py`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition. **Known drift**: at planning time the
> working tree carried uncommitted About-dialog work in `main_window.py`
> (`_show_about`, ~line 442) and `i18n.py` (`about_body` block, ~line 311). If
> that work has landed it is expected and harmless — this plan touches
> different regions of both files. Do not modify the About-dialog regions.
>
> **Supersedes**: the earlier plan 012 (offline Ed25519 keys, freemium
> commit-only gate, manual MoMo fulfilment). The maintainer decided on
> 2026-07-16: full Polar (polar.sh), hard paywall — the app requires a
> purchased license to use at all. Do not implement any Ed25519/`cryptography`
> code from that variant.

## Status

- **Priority**: P1 (direct maintainer request)
- **Effort**: L
- **Risk**: MED–HIGH (hard paywall: a bug here locks paying users out of the whole app; adds a third-party service to the launch path)
- **Depends on**: none (see "Coordination" under Maintenance notes)
- **Category**: direction
- **Planned at**: commit `8b467af` (v1.17.1), 2026-07-16

## Why this matters

The maintainer is turning HSSK Tools from a free app into a paid product: **users must purchase a
license to use it — there is no free tier**. Payments, tax, key issuance, delivery, refunds, and
revocation are outsourced to Polar (polar.sh), a merchant of record that supports payouts to
Vietnam-based individual sellers and ships a license-key benefit with public (no-auth) validate
endpoints safe to call from a desktop app. The app gains one launch-time gate: a valid Polar
license key, checked online with a cached grace window so clinics with flaky internet aren't
locked out day-to-day, and a License dialog to paste the key or open the checkout page.

## Decisions already made (maintainer-approved — do not relitigate)

1. **Hard paywall**: everything is gated — GUI at startup, every CLI command except
   `hssk license`. No freemium, no trial mode in the app (Polar-side discounts/refunds cover
   trials commercially).
2. **Polar license keys, online validation**: `POST /v1/customer-portal/license-keys/validate`
   at launch, with a local cache. Cache fresh (< 24 h) → no network call. Stale → revalidate;
   on *network failure* fall back to the cache for a 14-day grace window; on a *definitive
   denial* (404, status `revoked`/`disabled`, or expired) block immediately — grace never
   overrides a denial.
3. **No activation limits in v1**: the app only calls `validate` (never `activate`). The
   maintainer configures the Polar benefit without an activation limit. Device limits are a
   documented future option.
4. **Honest enforcement**: the repo is MIT and public; this is a payment gate on official
   binaries, not DRM. No obfuscation, no clock-tamper defence. Do not add any.
5. **MoMo/bank buyers** (no international card): handled commercially — the maintainer sends
   them a 100%-off Polar discount code so they still check out through Polar and receive a
   normal key. Nothing to build in-app beyond a sentence in the dialog text.

## Polar API contract (inline — the executor must not need the docs)

Verified 2026-07-16 against Polar's API reference:

- **Endpoint**: `POST https://api.polar.sh/v1/customer-portal/license-keys/validate` — no
  authentication; safe from a public client. Sandbox base: `https://sandbox-api.polar.sh`.
- **Request JSON** (only these two fields are needed):
  `{"key": "<license key string>", "organization_id": "<UUID>"}`
- **200 response** (fields we consume; ignore the rest):
  - `status`: `"granted" | "revoked" | "disabled"`
  - `expires_at`: ISO-8601 datetime or `null` (null = perpetual)
  - `display_key`: masked key for UI display
  - `customer`: object; `customer.email` may be shown in the status UI if present
- **404**: license key not found → definitive denial. **422**: request malformed (treat as a
  bug — definitive denial with the reason surfaced).
- Datetime handling: parse with
  `datetime.fromisoformat(value.replace("Z", "+00:00"))` and compare against
  `datetime.now(timezone.utc)` — never mix naive and aware datetimes.
- Belt-and-braces: even when `status == "granted"`, treat `expires_at` in the past as expired.

## Current state

Files and facts the executor needs (verified at `8b467af`):

- `src/hssk_gui/app.py:34-57` — GUI entry point. Ordering today: `configure_logging()` →
  `QApplication` → language → single-instance `QLockFile` → `_ensure_terms_accepted()` →
  `MainWindow()`. Excerpt of the consent gate this plan mirrors:

  ```python
  def _ensure_terms_accepted() -> bool:
      s = UiSettings()
      if s.terms_accepted:
          return True
      from .legal_dialog import LegalDialog
      dlg = LegalDialog(consent=True)
      if dlg.exec() == QDialog.DialogCode.Accepted:
          s.terms_accepted = True
          return True
      return False
  ```

  and in `main()`: `if not _ensure_terms_accepted(): return 0` directly before
  `window = MainWindow()`.
- `src/hssk/cli.py:255-268` — CLI dispatch. Each subparser does `set_defaults(func=cmd_*)`;
  `main()` runs `args.func(args)` inside a `try/except (HsskError, ConfigError)`. Excerpt:

  ```python
  def main(argv: list[str] | None = None) -> int:
      from .logging_setup import configure_logging
      configure_logging()
      args = build_parser().parse_args(argv)
      try:
          return args.func(args)
      ...
  ```

- `src/hssk/config.py` — path helpers. `secrets_dir()` (0700, holds `token.json`) is where the
  license key belongs — it is a live credential (anyone holding it can validate it), and
  `support_bundle.py` already excludes `secrets/` from support bundles. `data_dir()` for the
  non-secret validation cache. The pydantic `Settings` class (lines 22-54) is where the Polar
  knobs go (`HSSK_*` env-overridable; tests use `monkeypatch.setenv` +
  `settings.cache_clear()` — exact pattern in `tests/test_config.py:92-107` including the
  `try/finally` re-clear).
- `src/hssk_gui/update_check.py:1-8` — the precedent for engine-external HTTP that bypasses
  the throttled `ApiClient` (different host, single anonymous call). Its module docstring states
  the rationale; write an equivalent one. Note `update_check` lives in the GUI package because
  only the GUI needs it — licensing must live in `src/hssk/` because the **CLI gates on it
  too**; it stays UI-free (no Qt, no print).
- `src/hssk_gui/main_window.py:242-307` — `_build_menu()`; the Help menu and its `QAction`
  pattern (see `sponsor_action`, lines 297-300, incl. `setMenuRole(QAction.MenuRole.NoRole)`).
  `_show_sponsor()` (line 437) shows the lazy-import dialog pattern to copy.
- `src/hssk_gui/i18n.py` — flat `_STRINGS: dict[key, {"en":…, "vi":…}]`, Vietnamese default;
  sponsor block ~line 265; add the license block next to it. `tests/test_gui_i18n.py` checks
  en/vi key parity.
- `src/hssk_gui/sponsor_dialog.py` — structural exemplar for a simple `QDialog` (all strings
  via `tr()`, `QDialogButtonBox`). The sponsor/donation feature itself is unchanged by this plan.
- `tests/conftest.py` — sets `QT_QPA_PLATFORM=offscreen`, autouse in-memory keyring; GUI tests
  use pytest-qt `qtbot`. `respx` is already a dev dependency (used by update-check tests —
  `tests/test_update_check.py` is the pattern for mocking httpx).
- **No new dependencies are needed** — `httpx` is already a direct dependency. Do not touch
  `pyproject.toml` or `constraints.txt`.
- Repo conventions: ruff line-length 100, `from __future__ import annotations` everywhere,
  mypy on both packages, conventional commits, engine (`src/hssk/`) never imports Qt or prints.

## Commands you will need

| Purpose   | Command | Expected on success |
|-----------|---------|---------------------|
| Install   | `.venv/bin/pip install -e ".[dev]"` | exit 0 |
| Tests     | `.venv/bin/pytest -q` | all pass (baseline at 8b467af: 488 passed + any since) |
| One file  | `.venv/bin/pytest tests/test_licensing.py -q` | all pass |
| Lint      | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | exit 0 |
| Types     | `.venv/bin/mypy` | exit 0, no errors |

## Scope

**In scope** (the only files you should modify or create):

- `src/hssk/licensing.py` (create) — Polar validation client + cache/grace logic, UI-free
- `src/hssk/config.py` — `license_path()`, `license_cache_path()`, Polar `Settings` fields
- `src/hssk/cli.py` — launch gate in `main()` + new `hssk license` subcommand
- `src/hssk_gui/app.py` — startup gate `_ensure_licensed()`
- `src/hssk_gui/license_dialog.py` (create)
- `src/hssk_gui/main_window.py` — Help-menu item only
- `src/hssk_gui/i18n.py` — new `license_*` / `menu_license` keys only
- `tests/test_licensing.py`, `tests/test_gui_license.py` (create); `tests/test_cli.py` (extend)
- `README.md` — License section; `CHANGELOG.md` — entry in the file's existing format

**Out of scope** (do NOT touch, even though they look related):

- `src/hssk/pipeline/`, `src/hssk/api/` — the gate is at the frontends; the engine loop and the
  throttled `ApiClient` are untouched. Do not route Polar calls through `ApiClient` (it is
  base-URL-bound to the HSSK host and token-bearing).
- `src/hssk_gui/main_window.py` `_start_run` / `ConfirmProductionDialog` — the dry-run/commit
  safety ladder is orthogonal to licensing and stays exactly as is.
- `src/hssk_gui/sponsor_dialog.py`, `legal_dialog.py` (Terms wording is the maintainer's),
  `update_check.py`, `support_bundle.py` (its `secrets/` exclusion already covers the key file),
  `packaging/hssk_gui.spec`, `pyproject.toml`, `constraints.txt`.
- The About-dialog regions of `main_window.py` / `i18n.py` (uncommitted maintainer work).
- Any activation-limit, telemetry, obfuscation, or clock-tamper mechanism.

## Git workflow

- Branch: `advisor/012-polar-license-gate` off `main`.
- Commit per step, conventional style, e.g. `feat: require a Polar license key at launch (hssk.licensing)`.
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Config — paths and Polar settings

In `src/hssk/config.py`:

1. Add to `Settings` (with these defaults; all become `HSSK_*` env-overridable automatically):

   ```python
   # Licensing (Polar merchant-of-record; see licensing.py)
   polar_api_base: str = "https://api.polar.sh"        # sandbox: https://sandbox-api.polar.sh
   polar_organization_id: str = ""                     # REQUIRED before release — maintainer fills
   polar_checkout_url: str = ""                        # buy-page URL — maintainer fills
   license_refresh_hours: int = 24                     # cache age before revalidating online
   license_grace_days: int = 14                        # offline tolerance after last successful check
   license_timeout: float = 8.0                        # seconds, single attempt, no retries
   ```

2. Add path helpers next to `token_path()`:

   ```python
   def license_path() -> Path:
       """Purchased Polar license key (a credential — lives in secrets/, excluded from bundles)."""
       return secrets_dir() / "license.key"


   def license_cache_path() -> Path:
       """Last successful license validation (non-secret snapshot for the offline grace window)."""
       return data_dir() / "license-cache.json"
   ```

**Verify**: `.venv/bin/mypy` → exit 0. `.venv/bin/pytest tests/test_config.py -q` → pass.

### Step 2: Engine module `src/hssk/licensing.py`

Create the module. UI-free (no Qt, no print). Module docstring must state (a) why this HTTP call
deliberately bypasses `ApiClient` (different host, anonymous, single call — mirror the rationale
wording in `src/hssk_gui/update_check.py:1-8`), and (b) the honest-enforcement stance (payment
gate on official builds; the repo is MIT). Contents:

- `@dataclass(frozen=True) class LicenseCheck:` — `ok: bool`,
  `source: str` (`"cache" | "validated" | "grace"` when ok), `reason: str | None` (when not ok:
  exactly one of `"missing_key"`, `"unconfigured"`, `"revoked"`, `"disabled"`, `"expired"`,
  `"not_found"`, `"malformed_response"`, `"offline_no_cache"`, `"offline_grace_expired"` — tests
  pin these), `display_key: str | None`, `customer_email: str | None`,
  `expires_at: datetime | None`.
- `class LicenseServerUnreachable(Exception)` — wraps any `httpx` transport error/timeout.
- `def validate_key(key: str, *, settings: Settings | None = None) -> dict` — one
  `httpx.post(f"{base}/v1/customer-portal/license-keys/validate", json={"key": key, "organization_id": org_id}, timeout=s.license_timeout)`.
  Transport errors → raise `LicenseServerUnreachable`. 404 → return a denial marker (e.g.
  `{"status": "not_found"}`). 200 → return the parsed JSON. Anything else / non-JSON →
  `{"status": "malformed_response"}`. **Single attempt, no retries, no loops** — this runs at
  every app launch; never hammer Polar.
- `def check_license(*, now: datetime | None = None, settings=None, force_refresh: bool = False) -> LicenseCheck` —
  the one function both frontends call. Logic, in order:
  1. `organization_id` empty → `LicenseCheck(ok=False, reason="unconfigured")` (a build that
     ships unconfigured must fail loudly, not mysteriously).
  2. Read `license_path()`; missing/empty → `reason="missing_key"`.
  3. Read `license_cache_path()` (JSON:
     `{"key_sha256": sha256(key)[:32], "validated_at": iso, "status": ..., "expires_at": iso|null, "display_key": ..., "customer_email": ...}`).
     A cache whose `key_sha256` doesn't match the current key is ignored (key was replaced).
  4. Cache valid + `status == "granted"` + not expired + `validated_at` within
     `license_refresh_hours` and not `force_refresh` → **return ok, source `"cache"`, no
     network call** (tests assert respx sees zero requests on this path).
  5. Otherwise call `validate_key`. On success: `status == "granted"` and not expired → write
     the cache (atomic: write tmp + `os.replace`) and return ok/`"validated"`; `revoked` /
     `disabled` / `not_found` / expired / `malformed_response` → **delete the cache** and
     return not-ok with that reason (a definitive denial must not be resurrected by grace).
  6. On `LicenseServerUnreachable`: if a matching granted cache exists, it is not expired, and
     `validated_at` is within `license_grace_days` → return ok/`"grace"`; if the cache is older →
     `"offline_grace_expired"`; no cache → `"offline_no_cache"`.
- `def save_key(key: str) -> None` — strip whitespace, write to `license_path()` with a trailing
  newline (`encoding="utf-8"`); do not validate here (callers validate via
  `check_license(force_refresh=True)` right after, so the file and cache can't disagree).
- All expiry comparisons use the timezone-aware pattern from the "Polar API contract" section.

**Verify**: `.venv/bin/ruff check src/hssk/licensing.py && .venv/bin/mypy` → exit 0.

### Step 3: CLI — gate every command except `license`

In `src/hssk/cli.py`:

1. In `main()`, between `parse_args` and the `try: return args.func(args)`, add:

   ```python
   if getattr(args, "requires_license", True):
       check = check_license()
       if not check.ok:
           print(f"✋ HSSK Tools requires a license ({check.reason}).", file=sys.stderr)
           print("   Buy: see README → License. Install: hssk license --set <KEY>", file=sys.stderr)
           return 1
   ```

   (top-level `from .licensing import check_license` is fine — the module imports httpx, which
   the CLI already pulls transitively; keep it lazy inside `main()` if you prefer the file's
   lazy-import style.) Every existing subparser keeps `requires_license=True` implicitly via
   the `getattr` default — do not edit them.
2. Add the `license` subparser with `set_defaults(func=cmd_license, requires_license=False)`:
   - bare `hssk license` → print status from `check_license()` (who it's licensed to via
     `display_key`/`customer_email`, expiry or "perpetual", source cache/validated/grace; or
     the not-ok reason). Exit 0 when ok, 1 when not.
   - `hssk license --set <KEY>` → `save_key`, then `check_license(force_refresh=True)`; print
     the outcome; exit 0 only if ok. A denied key stays saved but reported (the file is the
     user's input; the cache stays authoritative).
   English `print()` output matching the existing CLI voice (`✓`/`✗`/`⚠️` markers).

**Verify**: with `HSSK_CONFIG_DIR`/`HSSK_DATA_DIR` pointed at a temp dir and
`HSSK_POLAR_ORGANIZATION_ID` set to any UUID: `.venv/bin/hssk template -o /tmp/x.xlsx` → exits 1
with the license message (no template written); `.venv/bin/hssk license` → not-ok status, exit 1.
`.venv/bin/pytest tests/test_cli.py -q` → pass (after Step 6 updates the tests; run it again then).

### Step 4: GUI — license dialog

Create `src/hssk_gui/license_dialog.py` (structural model: `sponsor_dialog.py`; all strings via
`tr()`). The dialog serves two contexts — startup gate and Help-menu status view — selected by a
constructor flag `gate: bool = False`:

- **Status area**: renders the current `LicenseCheck` — licensed (masked key, customer email if
  present, expiry date or the "perpetual" word, and a subtle note when running on `grace`), or
  the not-ok reason via per-reason i18n keys.
- **Key entry**: `QLineEdit` + Apply button. Apply: `save_key`, then
  `check_license(force_refresh=True)` under
  `QApplication.setOverrideCursor(Qt.CursorShape.WaitCursor)` / `restoreOverrideCursor()` in a
  `try/finally` — a bounded (≤ `license_timeout` = 8 s) blocking call is acceptable in this modal
  dialog; do NOT spin up a `WorkerHandle` for it. Refresh the status area with the result; when
  it turns ok in gate mode, enable the OK/Continue button.
- **Buy button**: `QDesktopServices.openUrl(QUrl(settings().polar_checkout_url))`; hidden or
  disabled with a tooltip when the URL setting is empty. Below it one sentence
  (`license_buy_momo_note`): buyers without an international card can email the maintainer
  (haikbvn@gmail.com) to pay via MoMo/bank transfer and receive a checkout code.
- **Buttons**: gate mode → "Continue" (enabled only when licensed) + "Quit"; menu mode → Close.
- Expose `def current_check(self) -> LicenseCheck` so the caller re-reads the outcome.

**Verify**: `.venv/bin/ruff check src/hssk_gui/license_dialog.py` → exit 0.

### Step 5: GUI — startup gate + Help-menu entry + i18n

1. In `src/hssk_gui/app.py`, add `_ensure_licensed() -> bool` mirroring
   `_ensure_terms_accepted()`'s shape: call `check_license()`; if ok return True (the
   `"cache"`-fresh path makes the normal launch instantly offline); otherwise open
   `LicenseDialog(gate=True)` and return whether its final `current_check().ok`. Wire it in
   `main()` **after** `_ensure_terms_accepted()` (consent before commerce) and before
   `MainWindow()`:

   ```python
   if not _ensure_terms_accepted():
       return 0
   if not _ensure_licensed():
       return 0
   window = MainWindow()
   ```

   Note: the first `check_license()` may block on the network for up to 8 s when the cache is
   stale — accepted for v1 (it happens at most ~daily); do not add threading here.
2. In `main_window.py` `_build_menu()`: add a `menu_license` `QAction` in the Help menu directly
   above the sponsor action (same `NoRole` pattern), triggering `_show_license()` which
   lazy-imports `LicenseDialog` (match `_show_sponsor`, line 437) with `gate=False`.
3. In `i18n.py`, add a `# license` block next to the sponsor block, en+vi (natural Vietnamese
   first — the primary audience), for at least: `menu_license` ("License… / Giấy phép…"),
   `license_title`, `license_status_active` (`{who}` + `{expires}`), `license_status_perpetual`,
   `license_status_grace` (offline note), `license_reason_missing_key`,
   `license_reason_unconfigured`, `license_reason_revoked`, `license_reason_disabled`,
   `license_reason_expired`, `license_reason_not_found`, `license_reason_malformed_response`,
   `license_reason_offline_no_cache`, `license_reason_offline_grace_expired`,
   `license_input_label`, `license_apply`, `license_buy`, `license_buy_momo_note`,
   `license_continue`, `license_quit`. No price text — the checkout page carries pricing.

**Verify**: `.venv/bin/pytest tests/test_gui_i18n.py -q` → pass (en/vi parity).
`.venv/bin/ruff check . && .venv/bin/mypy` → exit 0. Existing GUI tests still pass
(`.venv/bin/pytest -q -k gui`) — they construct `MainWindow` directly and never run `app.main()`,
so the gate must not affect them; if any fails, treat as a STOP condition.

### Step 6: Tests

See Test plan. Write them, then run the full suite.

**Verify**: `.venv/bin/pytest -q` → all pass.

### Step 7: Docs

- `README.md`: a **License** section — the app requires a purchased license; buy via the Polar
  checkout link (placeholder text pointing at the in-app Buy button until the maintainer fills
  the URL); enter the key at first launch or via `hssk license --set <KEY>`; validation is
  online with a 14-day offline grace window; MoMo/bank buyers email the maintainer for a
  checkout code.
- `CHANGELOG.md`: entry in the file's existing format (read the top of the file first) noting
  the licensing requirement — this is the headline change of the release.

**Verify**: `.venv/bin/ruff format --check .` → exit 0.

## Test plan

All network via `respx` (pattern: `tests/test_update_check.py`); config/data isolation via
`HSSK_CONFIG_DIR`/`HSSK_DATA_DIR` monkeypatch + `settings.cache_clear()` in `try/finally`
(pattern: `tests/test_config.py:92-107`). Inject time via `check_license(now=…)`.

- **`tests/test_licensing.py`** (new, headless):
  - granted response → ok, `source="validated"`, cache file written with matching `key_sha256`.
  - fresh cache within 24 h → ok, `source="cache"`, **zero HTTP requests** (assert the respx
    route was not called).
  - `force_refresh=True` with fresh cache → HTTP called.
  - revoked / disabled / 404 / granted-but-`expires_at`-past → not ok with the exact reason
    code, and the cache file is deleted.
  - network error (respx side-effect `httpx.ConnectError`) with a granted cache from 3 days ago
    → ok, `source="grace"`; from 20 days ago → `"offline_grace_expired"`; with no cache →
    `"offline_no_cache"`; with a cached key that has `expires_at` in the past → not ok (grace
    never outlives expiry).
  - cache for a different key (mismatched `key_sha256`) → ignored, revalidates.
  - empty `polar_organization_id` → `"unconfigured"` with zero HTTP requests.
  - malformed 200 body (non-JSON / missing `status`) → `"malformed_response"`.
- **`tests/test_cli.py`** (extend, following its existing style): any gated command (pick
  `template`) with no license → exit 1, license message on stderr, no output file created;
  `hssk license --set <KEY>` with a respx-granted route → exit 0 and cache written; bare
  `hssk license` reports it; `requires_license=False` path: `hssk license` runs without the gate.
- **`tests/test_gui_license.py`** (new; model dialog construction on `tests/test_gui_sponsor.py`):
  - dialog in menu mode renders the not-ok reason for a missing key.
  - Apply with a respx-granted route: key file + cache written under the sandboxed dirs, status
    label switches to the active text, and in gate mode the Continue button enables.
  - Apply with a 404 route: reason label shows `license_reason_not_found`, Continue stays
    disabled.
  - `app._ensure_licensed()`: monkeypatch `check_license` to a granted `LicenseCheck` → returns
    True without constructing the dialog (monkeypatch `LicenseDialog` to raise if constructed).
- Full suite: `.venv/bin/pytest -q` → green, including every pre-existing GUI test unchanged.

## Done criteria

Machine-checkable. ALL must hold:

- [ ] `.venv/bin/pytest -q` exits 0; `tests/test_licensing.py` and `tests/test_gui_license.py` exist and pass
- [ ] `.venv/bin/ruff check . && .venv/bin/ruff format --check .` exits 0
- [ ] `.venv/bin/mypy` exits 0
- [ ] `git diff --stat` shows no changes to `pyproject.toml`, `constraints.txt`, or any out-of-scope file (`git status` clean beyond the in-scope list)
- [ ] In a clean sandbox (`HSSK_CONFIG_DIR`/`HSSK_DATA_DIR` temp, org id set): `hssk template -o …` exits 1 with the license message; after `hssk license --set` against a respx/sandbox-granted key it exits 0 and writes the template
- [ ] `grep -n "polar_organization_id" src/hssk/config.py` shows the field, and the final report states explicitly that `polar_organization_id` and `polar_checkout_url` ship EMPTY and must be filled by the maintainer before any release
- [ ] `src/hssk/licensing.py` contains no Qt import and no `print(`
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:

- The `app.py:main` or `cli.py:main` excerpts in "Current state" no longer match (beyond the
  known About-dialog drift).
- Any **pre-existing** GUI test fails after Step 5 — the startup gate must be invisible to tests
  that construct `MainWindow` directly; a failure means the gate leaked out of `app.main()`.
- You find yourself wanting to add retries, background threads for the launch check, or a queue
  around the Polar call — the design is a single bounded attempt + cache; report instead.
- Implementing the dialog seems to require editing `sponsor_dialog.py`, `theme.py`, or
  `worker_thread.py`.
- The Polar request/response shapes in the "Polar API contract" section appear wrong when
  testing against the real sandbox (if you have access) — do not guess at a new schema.
- `tests/test_gui_i18n.py` fails for keys you did not add.

## Maintenance notes

For the maintainer, after this lands:

- **Before releasing (blocking)**: (1) create the Polar organization + product with the License
  Key benefit — no activation limit, no auto-expiry for perpetual licenses (or a period, if
  moving to subscriptions); (2) put the real `polar_organization_id` and `polar_checkout_url`
  into `Settings` defaults in `src/hssk/config.py` — the build ships dead (`unconfigured`)
  until then; (3) test end-to-end against `https://sandbox-api.polar.sh` via
  `HSSK_POLAR_API_BASE`; (4) update the Terms in `legal_dialog.py` with purchase/refund wording
  (deliberately out of the executor's scope); (5) decide grandfathering — existing clinics are
  locked out on upgrade until they hold a key; 100%-off Polar discount codes are the mechanism.
- **Business events flow through Polar, not code**: refunds revoke keys (the app notices at the
  next stale-cache revalidation, worst case `license_refresh_hours` + `license_grace_days`
  later); subscriptions = benefit with expiry; device limits = enable activations on the
  benefit *and* extend `licensing.py` to call the activate endpoint first (documented future
  work, not v1).
- **Enforcement reality**: MIT + public repo means anyone can rebuild without the gate; the
  gate protects official binaries only. The levers are repo license/visibility, not code.
- **Availability coupling**: a Polar outage longer than the grace window locks paying users
  out. `license_grace_days` (env-overridable `HSSK_LICENSE_GRACE_DAYS`) is the emergency valve —
  an operator can be talked through setting it, or a hotfix release can raise it.
- **Coordination**: plans 010/011 (TODO) also add i18n keys and touch `main_window.py` —
  different regions, trivial rebase for whichever lands second; same for the uncommitted
  About-dialog work.
- **Review scrutiny**: the gate must sit only in `app.main()` / `cli.main()` (frontends), never
  inside the engine pipeline; definitive denials must delete the cache (no grace resurrection);
  the cache-fresh path must make zero network calls (launch speed + Polar load); the key file
  must stay under `secrets/` so support bundles keep excluding it.
