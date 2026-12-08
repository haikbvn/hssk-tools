# Plan 037: Refresh live GitHub Pages landing page (`docs/index.html`) for Nexa `v2.0.0`

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Deployment warning**: GitHub Pages builds directly from `main:/docs` with
> no build step (`docs/.nojekyll`). Work on branch `advisor/037-landing-page-nexa-v2`
> so merging to `main` deploys intentionally.
>
> **Drift check (run first)**:
> `git diff --stat 961550c..HEAD -- docs/index.html docs/assets/icon.svg`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P2
- **Effort**: M
- **Risk**: LOW–MED (static HTML + SVG under `docs/`, deploys live to GitHub Pages immediately on merge to `main`)
- **Depends on**: none (supersedes unmerged `plans/014-website-paid-license-update.md` / branch `advisor/014-website-redesign`)
- **Category**: docs / direction

## Why this matters

`docs/index.html` powers the live product website (`https://haikbvn.github.io/hssk-tools/`), yet it still markets **v1 HSSK Tools** (`"HSSK Tools — Đưa dữ liệu khám sức khoẻ từ Excel lên hệ thống quốc gia"`, `docs/index.html:6`) and uses the old `v1` icon (`docs/assets/icon.svg`). Meanwhile, Nexa `v2.0.0` rebuilt the app natively in Rust + GPUI (`gpui-kit`) with a multi-tool desktop workspace + unified `nexa` CLI, SQLite WAL ledger (`nexa.db`), 2-step SMS OTP authentication (without Chromium), OS Keychain vault, `PENDING_VERIFY` review, `failed_rows.xlsx`, offline/online `Mã hồ sơ` autofill, and **no Polar licensing**. Refreshing `docs/index.html` and `docs/assets/icon.svg` aligns public documentation and download links with `v2.0.0` while avoiding the retired Polar paywall copy that blocked `advisor/014-website-redesign`.

## Current state

- `docs/index.html` (`421` lines) — standalone single-file Vietnamese HTML + inline `<style>` + tiny video-overlay `<script>`:
  - Lines `6-16`: `<title>HSSK Tools — ...</title>`, `<meta property="og:title" content="HSSK Tools">`, relative `<meta property="og:image" content="assets/hssk-intro-poster.jpg">` (breaks social card scrapers), no `og:url`.
  - Lines `25-136`: Light/editorial typography (`Source Serif 4`, `Be Vietnam Pro`, `IBM Plex Mono`), competing hex teals (`#1F8A86` and `#2A9D8F`) with no CSS custom properties, no `:focus-visible` outlines, no `:active` button states, and square corners (`0px`) on `.btn`.
  - Lines `323-342`: Header shows `HSSK Tools` + `GitHub ↗`; Hero says `HSSK Tools` + *"Tải xuống cho Windows"* / *"macOS (.dmg)"* + *"Miễn phí & mã nguồn mở · Không cần quyền admin"*.
  - Lines `345-365`: Embedded intro video (`assets/hssk-intro.mp4` + `assets/hssk-intro-poster.jpg`) inside macOS window chrome titled `"HSSK Tools"`.
  - Lines `368-405`: 3 v1 feature rows (`01 Excel → API`, `02 Mặc định chạy thử`, `03 Sổ chống trùng`), safety callout, and plain-text footer without links.
- `docs/assets/icon.svg` (`28` lines) — v1 icon SVG (`#54BCA1` -> `#1F8A86`), superseded by `packaging/assets/icon.svg` (`171` lines, Nexa `v2.0.0` superellipse clinical icon).
- `docs/assets/hssk-intro.mp4` (`2.3 MB`) and `docs/assets/hssk-intro-poster.jpg` (`62 KB`) — existing video assets to preserve untouched.
- `Cargo.toml:15` & `packaging/`: `v2.0.0` distributes `Nexa-Setup-2.0.0.exe` (Windows per-user, no UAC/admin), `Nexa-2.0.0-apple-silicon.dmg` & `Nexa-2.0.0-intel.dmg` (macOS), and `nexa` CLI, with releases at `https://github.com/haikbvn/hssk-tools/releases/latest`.

### Policy & brand rules (locked — do not override)
- **ZERO Polar / license-key / paywall copy**: Polar licensing (`plans/012`–`014`) was removed in `015`. Nexa `v2.0.0` is **free & open-source (MIT)**: `"Miễn phí & mã nguồn mở · Giấy phép MIT · Không cần quyền admin"`. Mention optional MoMo / community sponsorship gently in the footer or secondary note only if linking to GitHub Releases/Repo — never imply a license fee.
- **Keep Vietnamese-first voice & light clinical-teal identity**: preserve `Source Serif 4` + `Be Vietnam Pro` + `IBM Plex Mono`, single-column editorial structure, and video preview player; align primary teal CSS variable `--teal: #0F766E` (`--teal-hover: #0D645D`, `--teal-soft: #E6F4F2`) with Nexa `v2.0.0`'s light clinical teal theme (`crates/nexa-gui/src/shared/theme.rs`).

## Suggested executor toolkit

- Read `/Users/hainguyen/.gemini/config/plugins/modern-web-guidance-plugin/skills/modern-web-guidance/SKILL.md` first for HTML/CSS/a11y best practices.
- Use `design-taste-frontend` (`/Users/hainguyen/.gemini/config/skills/design-taste-frontend/SKILL.md`) or `frontend-design` if available for crisp editorial spacing, typography, focus states, and visual finish.
- Use `agent-browser` (`/Users/hainguyen/.gemini/config/skills/agent-browser/SKILL.md`) to inspect rendered desktop (`1280x800`) and mobile (`375x812`) screenshots and check console errors.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Icon parity | `cmp -s packaging/assets/icon.svg docs/assets/icon.svg` | exit 0 |
| HTML parse check | `python3 -c 'from html.parser import HTMLParser; HTMLParser().feed(open("docs/index.html").read()); print("HTML OK")'` | prints `HTML OK`, exit 0 |
| No Polar copy | `! grep -rniE "polar\.sh\|buy\.polar\|license key\|chìa khoá bản quyền" docs/` | exit 0 (no matches) |
| Repo clean outside `docs/` | `git diff --name-only` | only `docs/index.html`, `docs/assets/icon.svg` (+ `plans/README.md` if updating index) |

## Scope

**In scope**:
- `docs/assets/icon.svg` (replace with `packaging/assets/icon.svg`)
- `docs/index.html`

**Out of scope**:
- `docs/assets/hssk-intro.mp4` and `docs/assets/hssk-intro-poster.jpg` (do not delete or re-encode).
- `plans/014-website-paid-license-update.md` or merging branch `advisor/014-website-redesign` (leave git history untouched; `037` supersedes `014` cleanly from `main`).
- All `crates/`, `packaging/`, `Cargo.toml`, and `.github/workflows/build.yml`.

## Git workflow

- Branch from `main`: `advisor/037-landing-page-nexa-v2`
- Commit message example: `docs(web): refresh GitHub Pages landing page and icon for Nexa v2.0.0`
- Do NOT push or merge to `main` unless the operator explicitly asks (merging to `main` deploys live GitHub Pages).

## Steps

### Step 1: Sync `docs/assets/icon.svg` from `packaging/assets/icon.svg`

Copy `/Users/hainguyen/Developer/hssk-tools/packaging/assets/icon.svg` to `/Users/hainguyen/Developer/hssk-tools/docs/assets/icon.svg` byte-for-byte so the browser favicon and header emblem match the shipped Nexa `v2.0.0` app icon.

**Verify**: `cmp -s packaging/assets/icon.svg docs/assets/icon.svg` → exit 0.

### Step 2: Update `docs/index.html` metadata, semantic structure, and CSS tokens

1. Update `<head>` metadata:
   - `<title>Nexa — Ứng dụng nạp & quản lý hồ sơ sức khoẻ từ Excel (trước đây là HSSK Tools)</title>`
   - `<meta name="description" ...>` describing Nexa `v2.0.0` (native Rust + GPUI desktop app & `nexa` CLI for HSSK Excel validation, exact patient matching, dry-run default, SQLite WAL ledger, and SMS OTP login — no bundled browser).
   - Set absolute Open Graph / Twitter tags:
     - `og:title`: `Nexa v2.0.0 (trước đây là HSSK Tools)`
     - `og:url`: `https://haikbvn.github.io/hssk-tools/`
     - `og:image`: `https://haikbvn.github.io/hssk-tools/assets/hssk-intro-poster.jpg`
2. Refactor inline `<style>` to use `:root` CSS custom properties aligned with Nexa `v2.0.0` (`--teal: #0F766E`, `--teal-hover: #0D645D`, `--teal-soft: #E6F4F2`, `--bg: #FFFFFF`, `--surface: #F7FAF9`, `--ink: #16201E`, `--muted: #46584F`, `--border: #DCE6E3`):
   - Add crisp `:focus-visible` outlines (`2px solid var(--teal); outline-offset: 3px`) across links, `.btn`, and `.play-overlay`.
   - Add `:active` feedback (`transform: translateY(1px)`) and restrained surface polish on `.app-window` and hero background sheen while honoring `@media (prefers-reduced-motion: reduce)`.
   - Wrap page primary content in `<main>`.

**Verify**: `python3 -c 'from html.parser import HTMLParser; HTMLParser().feed(open("docs/index.html").read()); print("HTML OK")'` → `HTML OK`.

### Step 3: Rewrite `docs/index.html` copy & CTAs accurately for Nexa `v2.0.0`

Update body sections without adding bloat or fake claims:
1. **Header**: Logo + `Nexa` (subtle badge `v2.0`), navigation/utility links `Tải bản phát hành` (`https://github.com/haikbvn/hssk-tools/releases/latest`) + `GitHub ↗` (`https://github.com/haikbvn/hssk-tools`).
2. **Hero**:
   - Eyebrow: `NEXA v2.0 · WINDOWS, MACOS (APPLE SILICON & INTEL) & CLI`
   - Headline (`<h1>`): `Đưa dữ liệu khám sức khoẻ từ Excel lên hệ thống quốc gia — nhanh, thuần Rust và mặc định chạy thử`
   - Subtitle: introduces **Nexa** (*trước đây là HSSK Tools*), rebuilt in Rust + GPUI (`gpui-kit`) for offline Excel template/validation without mandatory startup login, direct 2-step SMS OTP authentication (no bundled Chromium), and controlled sequential pushes to `hososuckhoe.com.vn`.
   - CTAs:
     - Primary button: `Tải xuống Nexa v2.0` -> `https://github.com/haikbvn/hssk-tools/releases/latest`
     - Secondary button: `macOS Apple Silicon & Intel (.dmg) / Windows (.exe)` or clear 2-button split (`Windows (.exe)` + `macOS (.dmg)` -> `https://github.com/haikbvn/hssk-tools/releases/latest`) plus a compact `nexa` CLI hint line.
   - Note: `Miễn phí & mã nguồn mở (MIT) · Không cần quyền admin`
3. **Video window**: update titlebar label from `HSSK Tools` to `Nexa · hssk / health-checkup` and update caption to clarify it previews the HSSK health-checkup workflow. Preserve `<video poster="assets/hssk-intro-poster.jpg">` + `assets/hssk-intro.mp4` + accessible play overlay button and keyboard activation.
4. **Core Capabilities (4 concise rows, matching editorial rhythm)**:
   - `01` **Làm việc ngoại tuyến trước, đăng nhập OTP khi cần** — tạo file Excel mẫu 4 hàng, kiểm tra dữ liệu và quản lý công cụ ngay khi mở app; đăng nhập 2 bước (`signin_v2` → OTP SMS) lưu token trong OS Keychain, không đóng gói Chromium.
   - `02` **Đối khớp bệnh nhân chính xác & mặc định chạy thử** — từ chối mơ hồ khi trùng tên, kiểm tra mã cơ sở KCB (Cột DC), dựng payload 153 trường sẵn kiểm tra ở chế độ Dry-run và chỉ gửi thật sau hộp thoại xác nhận.
   - `03` **Sổ SQLite WAL, xử lý dòng treo & xuất dòng lỗi** — lưu trạng thái `pending` → `done` bền vững trong `nexa.db`, cho phép rà soát mục treo (`PENDING_VERIFY`), xuất `failed_rows.xlsx` sửa nhanh, và tự điền `Mã hồ sơ` ngoại tuyến/trực tuyến.
   - `04` **Kiến trúc đa công cụ & CLI `nexa`** — giao diện desktop GPUI và công cụ dòng lệnh `nexa` dùng chung lõi kiểm soát tốc độ và lịch sử chạy (`nexa tools`, `nexa hssk`, `nexa history`).
5. **Safety callout (`LƯU Ý QUAN TRỌNG`)**: accurate note on internal/undocumented portal API, sequential throttled requests via authorized operator account only.
6. **Footer**: useful links (`GitHub`, `Releases`, `Changelog`, `Bảo mật / Security`) + `hososuckhoe.com.vn` host label, zero broken `#` links.

**Verify**: Visually inspect `docs/index.html` rendered via a temporary local server (`python3 -m http.server`) using `agent-browser` at `1280x800` and `375x812`, checking interactive video overlay toggle, focus outlines, Vietnamese typography wrapping, and zero console/network asset 404s.

## Test plan

- HTML5 syntax & tag balance check via Python `HTMLParser`.
- Link/asset existence check (`docs/assets/icon.svg`, `docs/assets/hssk-intro-poster.jpg`, `docs/assets/hssk-intro.mp4`).
- Negative grep confirming zero Polar/license-key wording remains.
- Visual screenshot verification on desktop (`1280x800`) and mobile (`375x812`) breakpoints.

## Done criteria

- [ ] `cmp -s packaging/assets/icon.svg docs/assets/icon.svg` exits 0
- [ ] `python3 -c 'from html.parser import HTMLParser; HTMLParser().feed(open("docs/index.html").read())'` exits 0
- [ ] `! grep -rniE "polar\.sh|buy\.polar|license key|chìa khoá bản quyền" docs/` exits 0
- [ ] `git status --short` shows only `docs/` files (+ `plans/README.md` status row)
- [ ] Visual inspection passes with zero horizontal overflow at `375px` and zero broken local assets

## STOP conditions

Stop and report back if:
- `docs/index.html` or `docs/assets/icon.svg` has unmerged upstream edits since `961550c`.
- `docs/assets/hssk-intro.mp4` or `docs/assets/hssk-intro-poster.jpg` is missing on disk.
- Any requirement appears to conflict with keeping `v2.0.0` free/open-source under MIT.

## Maintenance notes

- When GitHub repo URL eventually moves off `haikbvn/hssk-tools`, update links in `docs/index.html` together with `crates/nexa-platform/src/updater.rs`.
- Re-recording `docs/assets/hssk-intro.mp4` against the native GPUI UI of Nexa `v2.0.0` is an optional future asset swap; no HTML structure changes will be needed.
