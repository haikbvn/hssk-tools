# Plan 014: Landing page — paid-license update + premium redesign (refined light/teal identity)

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Skill note**: if a `redesign-existing-projects` skill is available in your
> environment, invoke it before starting — it carries the design standards this
> plan applies. If it is not available, proceed anyway: every standard this plan
> relies on is inlined below, and the plan is self-contained.
>
> **Drift check (run first)**:
> `git diff --stat 36f9b00..HEAD -- docs/index.html`
> If that file changed since this plan was written, compare the "Current
> state" excerpts below against the live file before proceeding; on a
> mismatch, treat it as a STOP condition.
>
> **Supersedes**: the earlier copy-only version of plan 014 (same file, written
> at the same commit). The maintainer expanded the scope on 2026-07-17: same
> content changes, plus a visual redesign in a confirmed direction — **refine
> the current light/teal editorial identity** (explicitly NOT a dark rebuild
> and NOT a minimal touch-up).

## Status

- **Priority**: P1 (the live site currently advertises the app as free — false since v1.18.0)
- **Effort**: M
- **Risk**: LOW-MED (one static HTML file, no build step, no code — but merging deploys the live
  site, and the change now includes visual redesign, so the reviewer does a visual pass)
- **Depends on**: plan 012 (merged and released as v1.18.0 — the paid model this page must now describe)
- **Category**: docs / direction
- **Planned at**: commit `36f9b00`, 2026-07-17

## Why this matters

v1.18.0 (released 2026-07-17) made HSSK Tools a paid product: a purchased Polar license key is
required to use the app at all. The product website — a single Vietnamese landing page at
`docs/index.html`, served by GitHub Pages from `main:/docs` at
`https://haikbvn.github.io/hssk-tools/` — still says **"Miễn phí & mã nguồn mở"** ("Free & open
source") under the download buttons and says nothing about licenses, how to buy, or the
no-international-card fallback. Every visitor who downloads v1.18.0 from this page hits a license
gate the page never warned them about.

Additionally, now that the product is paid, the page has to *look* worth paying for. The
maintainer approved a redesign in a specific direction: **keep and refine the existing light,
editorial, teal-accented identity** (it matches the app icon and in-app branding) — elevate it
with a unified accent, subtle surface texture, stronger hero presence, real interactive states,
and entry motion. Do not rebuild it dark, do not change the personality.

## Decisions already made (maintainer-approved — do not relitigate)

1. **No price on the page.** The Polar checkout page carries pricing; the app's own UI and README
   deliberately state no price. Do not invent or add a price.
2. **Checkout URL** (public — already shipped in the app's `Settings` and README):
   `https://buy.polar.sh/polar_cl_hT1JCRbSguMuSHy3HrBcs4gDBdO9hi1XZWTrX0FBwAX`
3. **MoMo/bank fallback**: buyers without an international card email `haikbvn@gmail.com` for a
   checkout code.
4. **"Mã nguồn mở" stays true** (the repo is MIT and public) — only "Miễn phí" is now false.
   The messaging is "paid license, open source".
5. **Key facts the license section may state** (from the shipped v1.18.0 behavior — do not
   embellish): key required at first launch (GUI License dialog, or `hssk license --set <KEY>`);
   validated online with a local cache; works offline up to 14 days between checks.
6. **Redesign direction**: refine the current light/teal editorial identity. Keep: the font trio
   (Source Serif 4 serif display / Be Vietnam Pro body / IBM Plex Mono labels — all with full
   Vietnamese diacritic support), the intro video with its app-window frame, the square-cornered
   button style, the single-column ~760px layout, all-Vietnamese copy, and the vanilla
   single-file HTML/CSS stack. No frameworks, no build step, no new JS libraries.

## Current state

- `docs/index.html` — 421 lines, self-contained hand-written HTML+CSS (inline `<style>`), fully
  Vietnamese, no build step. One small vanilla-JS block at the bottom (video play overlay).
  GitHub Pages "legacy" build serves `main:/docs` directly, so **merging to `main` is
  deploying** — the reviewer/maintainer controls the merge; you only commit to your branch.
- `docs/assets/` — `icon.svg`, `hssk-intro-poster.jpg`, `hssk-intro.mp4`. Untouched by this plan.
- CI note: `.github/workflows/build.yml` PR triggers fire only on `src/**`, `tests/**`,
  `packaging/**`, `pyproject.toml`, `constraints.txt` — a `docs/`-only change triggers no CI.
  Verification is local-only (greps + HTML-parse + the reviewer's visual pass).

### Design audit of the current page (what the redesign fixes)

Verified against the file at `36f9b00`:

1. **Two competing accent teals**: `#1F8A86` (buttons, selection, safety border, play circle) and
   `#2A9D8F` (hero eyebrow, feature numbers, safety label) are used interchangeably. Also
   `#176E6B` (hover) exists as a one-off. No CSS variables anywhere — every color is a hardcoded
   hex scattered through ~300 lines of CSS.
2. **Interactive states are hover-only**: `.btn` has hover background/border shifts but no
   pressed/active state and no `:focus-visible` style; the global `a { text-decoration: none; }`
   plus no focus ring means keyboard users get the browser default outline at best. Transitions
   exist on some elements (0.15s) but not systematically.
3. **Flat, texture-less surfaces**: pure `#FFFFFF` body, no ambient depth anywhere. (The skill
   flags "empty, flat sections with no visual depth".)
4. **Uniform vertical rhythm**: every section uses symmetric padding; hero is 72/48, sections all
   end in 56–64px. Fine but monotone.
5. **No entry motion at all**: everything mounts at once.
6. **`og:image` is a relative path** (`assets/hssk-intro-poster.jpg`) — social scrapers require
   absolute URLs, so link previews are broken today. No `og:url` either.
7. **Footer is plain text only** (a tagline span + a host span) — no navigation links at all, not
   even GitHub, which only exists in the header.
8. **Content is stale**: "Miễn phí" claim (false since v1.18.0), no buy CTA, no license info.

### Excerpts of the regions this plan edits (exact, at `36f9b00`)

**(a) Head metadata, lines 9–16:**

```html
<!-- Open Graph -->
<meta property="og:type" content="website">
<meta property="og:title" content="HSSK Tools">
<meta property="og:description" content="Đưa dữ liệu khám sức khoẻ từ Excel lên hệ thống quốc gia — tuần tự, có kiểm soát, mặc định chạy thử.">
<meta property="og:image" content="assets/hssk-intro-poster.jpg">
<meta name="twitter:card" content="summary_large_image">

<link rel="icon" href="assets/icon.svg" type="image/svg+xml">
```

**(b) Hero CTA row + note, lines 337–341:**

```html
    <div class="cta-row">
      <a href="https://github.com/haikbvn/hssk-tools/releases/latest" class="btn btn-primary">Tải xuống cho Windows</a>
      <a href="https://github.com/haikbvn/hssk-tools/releases/latest" class="btn btn-secondary">macOS (.dmg)</a>
    </div>
    <div class="hero-note">Miễn phí &amp; mã nguồn mở · Không cần quyền admin</div>
```

**(c) The safety section, lines 392–398** (the new license section goes directly BEFORE this):

```html
  <!-- SAFETY -->
  <section class="safety">
    <div class="safety-inner">
      <div class="safety-label">LƯU Ý</div>
      <p class="safety-text">Ứng dụng sử dụng <strong>API nội bộ / chưa công bố</strong> của website bằng chính tài khoản được cấp phép của bạn. Mọi request đều tuần tự và có điều tiết. Chỉ dùng khi được phép.</p>
    </div>
  </section>
```

**(d) Footer, lines 400–404:**

```html
  <!-- FOOTER -->
  <footer class="site-footer">
    <span class="footer-tagline">Công cụ đẩy dữ liệu khám sức khoẻ · Mã nguồn mở</span>
    <span class="footer-host">hososuckhoe.com.vn</span>
  </footer>
```

The `<style>` block (lines 22–317) contains the classes referenced throughout: `.btn`,
`.btn-primary`, `.btn-secondary`, `.hero`, `.hero-eyebrow`, `.hero-sub`, `.hero-note`,
`.cta-row`, `.safety`, `.safety-inner`, `.safety-label`, `.safety-text`, `.site-footer`,
`.feature-row`, `.feature-num`, plus the video classes. Mobile breakpoint is a single
`@media (max-width: 600px)` at the end.

## Commands you will need

| Purpose | Command | Expected on success |
|---------|---------|---------------------|
| HTML parses | `python3 -c "from html.parser import HTMLParser; HTMLParser().feed(open('docs/index.html', encoding='utf-8').read()); print('OK')"` | prints `OK` |
| No "free" claim left | `grep -c "Miễn phí" docs/index.html` | 0 matches (grep exits 1 — that's the pass) |
| Buy link present | `grep -c "buy.polar.sh" docs/index.html` | `2` |
| Fallback email | `grep -c "mailto:haikbvn@gmail.com" docs/index.html` | ≥ `1` |
| Old accent gone | `grep -c "2A9D8F" docs/index.html` | 0 matches (unified onto variables) |
| Scope | `git diff --stat` | only `docs/index.html` |

(No pytest/ruff/mypy — this plan touches no Python. Local preview: `python3 -m http.server` from
`docs/` if you want to look at it; the reviewer does the authoritative visual pass.)

## Scope

**In scope** (the only file you may modify):

- `docs/index.html`

**Out of scope** (do NOT touch):

- `docs/assets/*` (video, poster, icon — the video stays even though it shows the pre-license
  app; that's a recorded maintainer decision).
- `README.md`, `CHANGELOG.md`, anything under `src/` or `tests/`.
- No new files: no separate `.css`/`.js`, no fonts beyond the three already loaded, no icon
  libraries, no analytics, no framework of any kind. The page stays one self-contained file.

## Git workflow

- Branch: `advisor/014-website-redesign` off `main`.
- Commit per logical unit (content changes / design system / motion+polish) or one commit if you
  prefer — conventional style, e.g. `feat: redesign landing page for the paid-license model`.
- Do NOT push or open a PR — merging to `main` deploys the live site; the maintainer controls that.

## Steps

Steps 1–3 are the content changes (verbatim copy — decided policy). Steps 4–8 are the redesign.
The final HTML structure will differ from the excerpts above once the design steps land — that's
expected; the excerpts anchor where things are *today*.

### Step 1: Hero — replace the "free" note and add a Buy CTA

In excerpt (b): add a third CTA link and replace the note line. Target content:

```html
      <a href="https://buy.polar.sh/polar_cl_hT1JCRbSguMuSHy3HrBcs4gDBdO9hi1XZWTrX0FBwAX" class="btn btn-secondary">Mua giấy phép ↗</a>
```

after the macOS button, and:

```html
    <div class="hero-note">Cần giấy phép trả phí · Mã nguồn mở (MIT) · Không cần quyền admin</div>
```

**Verify**: `grep -c "Mua giấy phép" docs/index.html` → ≥1; `grep -c "Miễn phí" docs/index.html`
→ 0 matches.

### Step 2: Add the license section before the safety section

Insert a new `<!-- LICENSE -->` section directly ABOVE the `<!-- SAFETY -->` comment (excerpt c).
Unlike the earlier draft of this plan, this section is now **designed as a first-class panel**,
not a clone of the safety callout — see Step 6 for its styling. The copy (fixed, do not reword):

- Label: `GIẤY PHÉP`
- Body: `HSSK Tools cần <strong>mã giấy phép trả phí</strong> để sử dụng. Nhập mã ngay lần mở đầu
  tiên; giấy phép được kiểm tra trực tuyến và app vẫn hoạt động ngoại tuyến tới 14 ngày giữa các
  lần kiểm tra.`
- A buy CTA inside the panel: link text `Mua giấy phép qua Polar ↗` → the checkout URL from
  "Decisions" above.
- Fallback line: `Không có thẻ quốc tế? Email <a href="mailto:haikbvn@gmail.com">haikbvn@gmail.com</a>
  để thanh toán qua MoMo / chuyển khoản ngân hàng.`

**Verify**: `grep -c "GIẤY PHÉP" docs/index.html` → 1; `grep -c "buy.polar.sh" docs/index.html`
→ 2; `grep -c "mailto:haikbvn@gmail.com" docs/index.html` → ≥1.

### Step 3: Footer — real links + license mention

Replace the plain-text footer (excerpt d) with a footer that keeps the tagline (now
`Công cụ đẩy dữ liệu khám sức khoẻ · Mã nguồn mở · Cần giấy phép`) and adds a small link row:
`GitHub` → repo, `Tải xuống` → releases/latest, `Liên hệ` → `mailto:haikbvn@gmail.com`. Keep it
restrained — one row, mono font, muted color (this is deliberately NOT a 4-column link farm; the
redesign skill flags those as a generic pattern).

**Verify**: `grep -c "Cần giấy phép" docs/index.html` → ≥2 (hero note + footer).

### Step 4: Fix social-sharing metadata

In excerpt (a): make `og:image` absolute and add `og:url`:

```html
<meta property="og:image" content="https://haikbvn.github.io/hssk-tools/assets/hssk-intro-poster.jpg">
<meta property="og:url" content="https://haikbvn.github.io/hssk-tools/">
```

**Verify**: `grep -c 'og:image" content="https://' docs/index.html` → 1;
`grep -c "og:url" docs/index.html` → 1.

### Step 5: Design tokens — unify the accent, introduce CSS variables

At the top of the `<style>` block, add a `:root` with the page's palette as custom properties,
then replace every hardcoded occurrence. Unify the two teals onto **`#1F8A86`** as the single
accent (it's the one used on the primary CTA — the strongest existing brand signal):

```css
:root {
  --ink: #16201E;          /* primary text */
  --ink-soft: #3F514D;     /* body text */
  --muted: #6E827D;        /* secondary text */
  --faint: #9AACA7;        /* captions */
  --line: #E4EBE9;         /* hairlines */
  --line-strong: #DDE6E3;  /* card borders */
  --surface: #EEF3F1;      /* titlebar fill */
  --accent: #1F8A86;
  --accent-deep: #176E6B;  /* hover */
  --accent-soft: #BAD8D2;  /* secondary button border */
  --bg: #FFFFFF;
}
```

Replace all uses of `#2A9D8F` with `var(--accent)` (eyebrow, feature numbers, safety label) and
swap every other hardcoded hex above for its variable. Every color in the stylesheet should come
from `:root` when you're done.

**Verify**: `grep -c "2A9D8F" docs/index.html` → 0 matches; `grep -c -- "--accent" docs/index.html`
→ ≥ 8 (declaration + uses); page still parses (HTML one-liner → `OK`).

### Step 6: Surfaces and the license panel

1. **Ambient hero wash** — behind the hero only, a very subtle radial gradient so the page isn't
   sheet-flat. E.g. on `body` or a hero wrapper:
   `background: radial-gradient(1200px 500px at 70% -10%, rgba(31,138,134,0.06), transparent 60%), var(--bg);`
   Keep it barely-there: this is a light editorial page, not a glow-heavy SaaS hero.
2. **Grain overlay** — a fixed, `pointer-events: none`, full-viewport element (or `body::after`)
   with a tiny inline SVG noise (`feTurbulence`) data-URI at ~2–3% opacity, to break digital
   flatness. CSS/inline-SVG only — no external asset, no request.
3. **License panel** (the Step 2 section): a bordered card — `1px solid var(--line-strong)`,
   slightly rounded (8–10px, softer than inner elements per the "vary the radius" rule), generous
   padding (28–32px), the same faint teal wash as an at-rest background
   (`rgba(31,138,134,0.04)`), mono `GIẤY PHÉP` label in `var(--accent)`. The buy CTA inside is a
   real `.btn btn-primary`. Visually distinct from the LƯU Ý block, which stays a left-border
   callout — the license panel is an offer, the safety note is a warning; they must not read as
   siblings.
4. **Tinted shadows** — the app-window's shadow already uses the ink hue; extend the same idea to
   the license panel if you give it any shadow (teal-tinted, very low alpha — never pure black).

**Verify**: HTML one-liner → `OK`; visually (if you can preview): hero wash visible only on
careful look, grain invisible at arm's length, license panel reads as a distinct card.

### Step 7: Interactive states + hero presence

1. **Buttons** (`.btn`): keep the square corners. Add `:active { transform: translateY(1px); }`,
   a `:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }`, and make the
   transition systematic (~200ms on background/border/transform).
2. **All links** (header GitHub link, footer links, in-text links): same `:focus-visible`
   treatment. In-text links inside paragraphs get `text-decoration: underline` (the global
   `a { text-decoration: none }` makes them invisible as links otherwise).
3. **Play overlay**: it's a `<button>` — give it the focus-visible ring too.
4. **Hero presence**: bump the desktop `h1` from 44px to ~52px (keep 30px mobile), keep the
   negative tracking and `text-wrap: balance`. Nudge the section rhythm slightly asymmetric —
   e.g. hero bottom padding a bit larger than top of the next section — instead of the current
   uniform spacing (optical, not dramatic).

**Verify**: `grep -c "focus-visible" docs/index.html` → ≥3; `grep -c ":active" docs/index.html`
→ ≥1; HTML one-liner → `OK`.

### Step 8: Entry motion (CSS-only, reduced-motion-safe)

A staggered fade+rise on load for the hero elements (eyebrow → h1 → sub → CTAs → note, ~60–80ms
apart) and a single fade-in for below-the-fold sections via a small
`IntersectionObserver`-toggled class (extend the existing vanilla `<script>` block — a few lines,
no library) or, if you prefer zero JS, `animation-timeline: view()` with a plain-visibility
fallback. Either way:

- Everything MUST be wrapped in `@media (prefers-reduced-motion: no-preference)` — with motion
  disabled, all content is fully visible with no animation and no opacity: 0 leftovers.
- Animate only `transform` and `opacity` (GPU-safe, per the skill).
- Keep it subtle: ≤ 500ms per element, small rise (8–12px).

**Verify**: `grep -c "prefers-reduced-motion" docs/index.html` → ≥1; with the media query
manually inverted (temporarily) content is still visible — i.e., confirm no element's resting
style is `opacity: 0` outside the motion query. HTML one-liner → `OK`.

### Step 9: Final sweep

1. All greps from the Commands table pass.
2. `git diff --stat` → only `docs/index.html`.
3. If you can preview (e.g. `python3 -m http.server 8000` in `docs/`), check at ~1280px and
   ~375px: three hero CTAs wrap cleanly (they're `flex-wrap` already; on mobile the existing
   media query makes buttons full-width — confirm the third button inherits that), license panel
   and safety callout stack with clear visual distinction, footer links render on one row (wrap
   on mobile is fine), Vietnamese diacritics render in all three fonts. If you cannot preview,
   say so in NOTES — the reviewer runs the authoritative visual pass.

## Test plan

No test suite covers `docs/` and this plan adds none — the greps + HTML-parse are the machine
gates; the reviewer's browser screenshots (desktop + mobile, hover/focus exercised) are the
visual gate. Do not create a test file.

## Done criteria

Machine-checkable. ALL must hold:

- [ ] `grep -c "Miễn phí" docs/index.html` → 0 matches (exit 1)
- [ ] `grep -c "buy.polar.sh" docs/index.html` → `2`
- [ ] `grep -c "mailto:haikbvn@gmail.com" docs/index.html` → ≥ `1`
- [ ] `grep -c "GIẤY PHÉP" docs/index.html` → `1`
- [ ] `grep -c "2A9D8F" docs/index.html` → 0 matches (accent unified)
- [ ] `grep -c "focus-visible" docs/index.html` → ≥ `3`
- [ ] `grep -c "prefers-reduced-motion" docs/index.html` → ≥ `1`
- [ ] `grep -c 'og:url' docs/index.html` → `1`; `og:image` value starts with `https://`
- [ ] HTML-parse one-liner prints `OK`
- [ ] `git diff --stat main..HEAD` shows only `docs/index.html`
- [ ] `plans/README.md` status row for plan 014 updated

## STOP conditions

Stop and report back (do not improvise) if:

- The excerpts in "Current state" don't match the live file (drift since `36f9b00`).
- You find yourself wanting to add a framework, an external CSS/JS file or library, a webfont
  beyond the three loaded, or any new asset under `docs/assets/` — the page stays one
  self-contained file with the existing assets.
- You find yourself wanting to change the decided Vietnamese copy (Steps 1–3 wording, the
  no-price rule, the 14-day claim) or the confirmed design direction (light/teal — no dark
  theme, no new accent hue).
- You find yourself replacing the intro video, its poster, or the app-window frame.
- Any file other than `docs/index.html` shows as modified in `git status`.

## Maintenance notes

For the maintainer, after this lands:

- **Merging to `main` deploys immediately** (Pages serves `main:/docs`, no separate publish).
  Merge after the reviewer's visual pass, ideally with v1.18.0 release assets already up so the
  Buy CTA and download buttons are both real.
- The "14 ngày" claim mirrors `Settings.license_grace_days` in `src/hssk/config.py`; the checkout
  URL mirrors `Settings.polar_checkout_url`. If either changes, this page + README + CHANGELOG
  all need the same edit.
- Deliberately NOT done (revisit only if wanted): the intro video still shows the pre-license app
  (no License dialog in it) — re-record eventually; no English page version (audience is
  Vietnamese clinic staff, same as the app default); no analytics (consistent with the app's
  no-telemetry stance — don't add any without a privacy-policy update).
- Review scrutiny: the design must still read as the same product family as the app (light,
  teal, editorial); reduced-motion users must get full content; keyboard focus must be visible on
  every interactive element.
