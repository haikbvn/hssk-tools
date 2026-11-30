# Plan 013: Add purchase/refund wording to the Terms of Use tab

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**:
> `git diff --stat 31ef376..HEAD -- src/hssk_gui/legal_dialog.py`
> If that file changed since this plan was written, compare the "Current
> state" excerpt below against the live file before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1 (blocks release of the Polar license gate, plan 012 — see Why this matters)
- **Effort**: S
- **Risk**: LOW (one file, content-only addition, no logic change, no existing tests reference this file)
- **Depends on**: plan 012 (merged — the app now requires a Polar license key; this plan documents that fact in the Terms)
- **Category**: docs
- **Planned at**: commit `31ef376`, 2026-07-16

## Why this matters

Plan 012 shipped a hard paywall: HSSK Tools now requires a purchased Polar (polar.sh) license key
to run at all, with Polar acting as merchant of record. The app's Terms of Use tab
(`src/hssk_gui/legal_dialog.py`), however, was written before licensing existed and says nothing
about purchases, refunds, or what happens if a license is revoked. Plan 012's own maintenance
notes flagged this explicitly as a blocking item before release: "update the Terms in
`legal_dialog.py` with purchase/refund wording (deliberately out of the executor's scope)."

The maintainer has decided the refund policy: **state that refunds follow Polar's own
discretionary window (within 60 days of purchase), handled by Polar** — not a separate,
independently-administered policy. This keeps the app's stated terms consistent with what
actually happens on the backend (Polar's own Checkout Buyer Terms already govern the purchase
contract) and means the maintainer never has to personally track or honor refund requests outside
Polar's normal flow.

## Current state

- `src/hssk_gui/legal_dialog.py` (291 lines) — a `QDialog` (`LegalDialog`) with three tabs
  (Terms / Privacy / Security), each backed by a **raw HTML string constant** per language — there
  is no i18n-dict lookup for the tab bodies (unlike most of the GUI, which routes strings through
  `tr()`); only the tab *labels* and dialog titles use `tr()`. This means: **no `i18n.py` changes
  are needed for this plan** — you're editing HTML strings directly, in both languages, in this
  one file.
- The four body constants are `_TERMS_HTML`, `_TERMS_HTML_VI`, `_PRIVACY_HTML`, `_PRIVACY_HTML_VI`,
  `_SECURITY_HTML`, `_SECURITY_HTML_VI` (English/Vietnamese pairs). This plan touches only
  `_TERMS_HTML` and `_TERMS_HTML_VI` — leave the Privacy and Security constants untouched.
- The current end of `_TERMS_HTML` (English), lines 39-43:

  ```python
  <h4>No Warranty</h4>
  <p>This software is provided as-is for internal operational use. It is not a certified
  medical device. The tool relies on the undocumented internal API of hososuckhoe.com.vn;
  API changes by the national system operator may require updates to this application.</p>
  """
  ```

- The current end of `_TERMS_HTML_VI` (Vietnamese), lines 70-75:

  ```python
  <h4>Không bảo hành</h4>
  <p>Phần mềm này được cung cấp nguyên trạng cho mục đích sử dụng nội bộ. Đây không
  phải là thiết bị y tế được chứng nhận. Công cụ phụ thuộc vào API nội bộ chưa được
  tài liệu hoá của hososuckhoe.com.vn; các thay đổi API từ phía vận hành hệ thống quốc
  gia có thể yêu cầu cập nhật ứng dụng này.</p>
  """
  ```

- `_make_browser()` (line 287) renders each HTML string via `QTextBrowser.setHtml()` with
  `setOpenExternalLinks(True)` — plain `<a href="...">` links already work and open in the
  system browser; no special handling needed for the two external links this plan adds.
- No test file references `legal_dialog.py` today (`grep -rln "legal_dialog\|LegalDialog"
  tests/` returns nothing) — there is no existing pattern to match for testing this file, and no
  golden-text test to keep in sync.
- Repo conventions: ruff line-length 100, `from __future__ import annotations` at top of every
  module (already present here), Vietnamese-first tone in user-facing text (see how every other
  string in this file leads with the Vietnamese-appropriate phrasing, not a literal translation).
- Reference for the actual policy being described (do not fabricate different numbers): Polar's
  own fee documentation states refunds are discretionary, typically considered within 60 days of
  purchase, and that Polar (not the seller) administers them; the buyer-facing contract for this
  is Polar's own Checkout Buyer Terms, publicly at `https://polar.sh/legal/checkout-buyer-terms`.

## Commands you will need

| Purpose   | Command | Expected on success |
|-----------|---------|---------------------|
| Lint      | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | exit 0 |
| Types     | `.venv/bin/mypy` | exit 0, no errors |
| Tests     | `.venv/bin/pytest -q` | all pass (baseline at `31ef376`: 548 passed; may be higher if other work has landed — see drift check) |
| Smoke     | `.venv/bin/python -c "..."` (see Step 2) | prints OK, no exception |

## Scope

**In scope** (the only file you should modify):

- `src/hssk_gui/legal_dialog.py` — add one new `<h4>` section to `_TERMS_HTML` and the matching
  section to `_TERMS_HTML_VI`. Optionally add one new test file, see Test plan.
- `tests/test_gui_legal.py` (create, optional — see Test plan) if you choose to add a smoke test.

**Out of scope** (do NOT touch, even though they look related):

- `_PRIVACY_HTML` / `_PRIVACY_HTML_VI` and `_SECURITY_HTML` / `_SECURITY_HTML_VI` — this plan is
  Terms-only. The Privacy tab already correctly says "No cloud storage, analytics, or telemetry
  is performed," which remains true; licensing validation calls are a separate, already-disclosed
  concern (the License dialog itself explains what it sends) and don't need duplicating here.
- `src/hssk_gui/license_dialog.py`, `src/hssk/licensing.py`, `src/hssk_gui/i18n.py` — no behavior
  changes; this is a Terms-text-only plan.
- `README.md`, `CHANGELOG.md` — already updated by plan 012 with a licensing note; no further
  changes needed there.

## Git workflow

- Branch: `advisor/013-terms-purchase-refund-wording` off `main`.
- Single commit, conventional style, e.g. `docs: add purchase/refund terms for the Polar license gate`.
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Add the English section to `_TERMS_HTML`

Insert a new `<h4>Purchases &amp; Refunds</h4>` section **before** the closing `"""` of
`_TERMS_HTML`, i.e. right after the existing "No Warranty" paragraph and before the closing
triple-quote (line 43 in the current file). Use exactly this text (a merchant-of-record /
discretionary-refund description consistent with Polar's own published policy — do not invent
different numbers or promises):

```html
<h4>Purchases &amp; Refunds</h4>
<p>HSSK Tools requires a purchased license key to run. Purchases are processed by
<a href="https://polar.sh">Polar</a>, acting as merchant of record; your payment details are
handled entirely by Polar and are never seen by this application beyond the license key it
issues.</p>
<ul>
  <li>Refunds are handled by Polar under its own terms — considered on a discretionary basis,
      typically within 60 days of purchase. See Polar's
      <a href="https://polar.sh/legal/checkout-buyer-terms">Checkout Buyer Terms</a> for the
      terms that govern your purchase.</li>
  <li>If a license is refunded, revoked, or expires, the application will stop working —
      including Dry-run and validation — until a valid license key is reinstalled.</li>
  <li>License keys are issued per buyer for use at your facility; do not share a purchased key
      outside your organisation.</li>
</ul>
```

Note the third bullet's claim ("the application will stop working — including Dry-run and
validation") reflects the actual shipped behavior: plan 012 gates the entire app (GUI startup and
every CLI command except `hssk license`), not just live/commit pushes. Do not soften this to "live
pushes will stop" — that would misdescribe what the code actually does.

**Verify**: `.venv/bin/ruff format --check src/hssk_gui/legal_dialog.py` → exit 0 (confirms no
stray indentation/line-length issues in the edited constant).

### Step 2: Add the matching Vietnamese section to `_TERMS_HTML_VI`

Insert the equivalent section **before** the closing `"""` of `_TERMS_HTML_VI` (after the
"Không bảo hành" paragraph, currently ending at line 75). Use exactly this text:

```html
<h4>Mua hàng &amp; Hoàn tiền</h4>
<p>HSSK Tools yêu cầu mã giấy phép đã mua để có thể chạy. Giao dịch mua được xử lý bởi
<a href="https://polar.sh">Polar</a> với vai trò đơn vị bán hàng chính thức (merchant of
record); thông tin thanh toán của bạn do Polar xử lý hoàn toàn và ứng dụng này không bao giờ
nhìn thấy, ngoài mã giấy phép mà Polar cấp.</p>
<ul>
  <li>Việc hoàn tiền do Polar xử lý theo điều khoản riêng của họ — được xem xét theo từng
      trường hợp, thường trong vòng 60 ngày kể từ khi mua. Xem
      <a href="https://polar.sh/legal/checkout-buyer-terms">Điều khoản mua hàng của Polar</a>
      (Checkout Buyer Terms) để biết điều khoản đầy đủ áp dụng cho giao dịch mua của bạn.</li>
  <li>Nếu giấy phép bị hoàn tiền, thu hồi hoặc hết hạn, ứng dụng sẽ ngừng hoạt động — kể cả
      chế độ Chạy thử và xác thực dữ liệu — cho đến khi cài đặt lại mã giấy phép hợp lệ.</li>
  <li>Mã giấy phép được cấp cho từng người mua để sử dụng tại cơ sở của bạn; không chia sẻ
      mã đã mua ra ngoài tổ chức của bạn.</li>
</ul>
```

**Verify**: `.venv/bin/ruff format --check src/hssk_gui/legal_dialog.py` → exit 0.

### Step 3: Smoke-test both languages render without error

Run this one-liner to confirm both constants are syntactically valid Python and contain the new
section (catches a stray unescaped quote or unclosed tag before it ever reaches a human):

```bash
.venv/bin/python -c "
from hssk_gui.legal_dialog import _TERMS_HTML, _TERMS_HTML_VI
assert 'Purchases &amp; Refunds' in _TERMS_HTML
assert 'polar.sh/legal/checkout-buyer-terms' in _TERMS_HTML
assert 'Mua hàng &amp; Hoàn tiền' in _TERMS_HTML_VI
assert 'polar.sh/legal/checkout-buyer-terms' in _TERMS_HTML_VI
print('OK')
"
```

**Verify**: prints `OK`, no traceback.

### Step 4: Full verification sweep

Run the full test suite, lint, and typecheck — this plan shouldn't change any test outcomes since
it's a content-only addition to a file nothing else imports for its body text.

**Verify**:
`.venv/bin/pytest -q` → all pass, same count as the pre-plan baseline (confirm the number from
your own drift-check run, not blindly "548" — other work may have landed since this plan was
written).
`.venv/bin/ruff check . && .venv/bin/ruff format --check .` → exit 0.
`.venv/bin/mypy` → exit 0 (this file has no type annotations to break, but the sweep must still
be clean repo-wide).

## Test plan

There is no existing test file for `legal_dialog.py`, so a new test is optional polish, not a
requirement — the smoke check in Step 3 is the actual correctness gate for this content-only
change. If you choose to add one, create `tests/test_gui_legal.py` modeled structurally on
`tests/test_gui_sponsor.py` (simplest existing dialog-construction test in this repo: `qtbot`
fixture, construct the dialog, assert on rendered content) covering:

- `LegalDialog(consent=False)` constructs without error via `qtbot.addWidget`.
- The Terms tab's `QTextBrowser` HTML (`tabs.widget(0).toHtml()` or equivalent) contains
  "Purchases" (English) / "Hoàn tiền" (Vietnamese) after `set_language("en")` /
  `set_language("vi")` respectively — mirror the `_reset_language` autouse fixture pattern from
  `tests/test_gui_license.py` so you don't leak the language setting into other test files.

Skip this if it adds meaningful time; it's explicitly optional given no prior convention exists
for this file. State in your NOTES whether you added it or relied on the Step 3 smoke check alone.

## Done criteria

Machine-checkable. ALL must hold:

- [ ] `.venv/bin/pytest -q` exits 0, same or higher count than the pre-plan baseline
- [ ] `.venv/bin/ruff check . && .venv/bin/ruff format --check .` exits 0
- [ ] `.venv/bin/mypy` exits 0
- [ ] The Step 3 smoke check prints `OK`
- [ ] `git diff --stat main..HEAD` shows only `src/hssk_gui/legal_dialog.py` (and, if added,
      `tests/test_gui_legal.py`) changed
- [ ] `grep -c "checkout-buyer-terms" src/hssk_gui/legal_dialog.py` → 2 (one per language)
- [ ] `plans/README.md` status row for plan 013 updated

## STOP conditions

Stop and report back (do not improvise) if:

- The `_TERMS_HTML` / `_TERMS_HTML_VI` excerpts in "Current state" don't match the live file
  (the drift check at the top of this plan already covers this — treat any mismatch as a STOP).
- You find yourself wanting to change the refund policy language, numbers, or promises beyond
  what's specified in Step 1/2 — that's a maintainer decision already made; don't improvise a
  different policy even if it reads more naturally.
- `_make_browser`'s `QTextBrowser.setHtml()` renders the new `<a href>` links in a way that looks
  broken in a manual check (e.g. if you have a way to preview it) — report rather than restructure
  the HTML.

## Maintenance notes

For the maintainer, after this lands:

- This plan intentionally does not change `_PRIVACY_HTML`/`_SECURITY_HTML`. If the actual
  license-validation network behavior (Polar API calls, local cache) ever needs disclosing in the
  Privacy tab for compliance reasons, that's a separate, deliberate follow-up — don't fold it into
  future Terms-only edits without reconsidering scope.
- If refund policy specifics change on Polar's side (window length, discretionary vs. automatic),
  this file's wording should be revisited — it currently states "typically within 60 days,"
  matching Polar's fee documentation as of 2026-07-16; Polar's own Checkout Buyer Terms remain the
  actual binding contract and can change independently of this app's Terms tab.
- Review scrutiny: confirm the new section reads as a policy *disclosure* ("here's what happens"),
  not as the app independently promising something Polar doesn't actually do — the wording should
  always defer to Polar's own terms as the source of truth for the purchase contract.
