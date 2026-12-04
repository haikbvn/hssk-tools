# HSSK Tools

Native desktop app to push nationwide health-checkup ("khám sức khoẻ") data from an Excel file into
the national health-record system **hososuckhoe.com.vn**.

Sign in directly with your username, password, and SMS OTP — or use **Offline Mode** to generate
Excel templates and validate spreadsheets without signing in. During a run, each Excel row calls
the site's patient-search API to resolve the patient and the health-checkup API to create or
delete periodic health-checkup records. **Dry-run is the default** and the app is deliberately throttled —
see _Safety_ below.

> ⚠️ This uses the website's **internal/undocumented** API with **your own authorized account**.
> Use only with permission. The app makes strictly sequential, throttled, backed-off requests to
> avoid overloading the server.

## Download

Pre-built native installers for Windows and macOS are attached to each
[GitHub Release](../../releases/latest). No Python, browser, or license key is required.

**macOS** — pick the DMG for your chip (Apple menu → About This Mac):
`HSSK-Tools-*-apple-silicon.dmg` for Apple Silicon (M1/M2/M3/…) or
`HSSK-Tools-*-intel.dmg` for an Intel Mac. Open it and drag **HSSK Tools** to Applications.
The app is ad-hoc signed rather than Apple Developer notarized; if Gatekeeper blocks first launch,
right-click → Open, then click Open, or from a terminal:
```sh
xattr -dr com.apple.quarantine "/Applications/HSSK Tools.app"
```

**Windows** — download `HSSK-Tools-Setup-*.exe` and run it (no admin required).
The installer is not code-signed; if SmartScreen appears, click "More info" → "Run anyway".
Upgrading from `v1.x` automatically cleans up legacy `_internal\` and `ms-playwright\` folders
while keeping your existing configuration, ledger, reports, and saved login token intact.

## Setup (run from source)

Requires the Rust toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (`1.100.0`):

```bash
cargo run -p hssk-gui                 # launch the native GPUI desktop app
cargo run -p hssk-cli -- --help       # run the CLI
```

## Usage

1. **Sign in (or work offline)** — enter your **hososuckhoe.com.vn** username and password, then
   enter the **SMS OTP** sent to your registered phone (`signin_v2` → `check-otp`). Your session
   token is saved in the OS keychain (with a `chmod 600` file fallback). If you only want to
   generate templates or validate Excel files, choose **Continue Offline** — no sign-in needed.
2. **Pick your Excel file** (browse or drag-and-drop) and click **Validate** to check the column
   mapping and cell formats with no network calls.
3. **Dry-run** (default) builds payloads without sending — inspect them in the output folder.
4. Untick **Dry-run**, confirm the PRODUCTION prompt, and **Start** to push for real. Start with a
   small **Limit** (e.g. 1) and verify it in the website before scaling up.

A full step-by-step walkthrough for operators is built into the app under
**Help → User Guide / Hướng dẫn sử dụng** (bilingual Vietnamese / English, switches live).

### Getting a blank template

Click **Template…** in the app (or `hssk template -o my_template.xlsx`) to generate an Excel file
whose columns exactly match the active mapping, with per-column hints (hover the header) and
example rows to delete. The "Mã định danh" column is the search key — a **CCCD or insurance
number**, exactly what you'd type into the website's search box.

### Configuring the column mapping

The mapping lives at your module config dir (`~/Library/Application Support/hssk-tools/modules/health-checkup/mapping.yaml`
on macOS, `%APPDATA%\hssk-tools\modules\health-checkup\mapping.yaml` on Windows), seeded from
[`config/health-checkup/mapping.example.yaml`](config/health-checkup/mapping.example.yaml) on first run. Edit the Excel column
names on the left to match your spreadsheet; the API `target` on the right stays as-is. Constant
values (exam type, exam hour, exam reason, facility) live under `defaults`. Delete and Autofill modes
use `mapping.update.yaml` (seeded from
[`config/health-checkup/mapping.update.example.yaml`](config/health-checkup/mapping.update.example.yaml)) for the `Mã hồ sơ`
(`medicalRecordId`) column.

### CLI

```bash
hssk login [--username <USER>]               # 2-step username/password + SMS OTP sign-in
hssk logout                                  # clear saved token and cached facility profile
hssk template -o my_template.xlsx            # blank template (--update / --delete / --no-examples / --no-protect)
hssk validate -i data/input.xlsx             # offline mapping/validation report (add --delete for delete files)
hssk run -i data/input.xlsx                  # dry-run create push (--commit, --limit, --delay, --reset-ledger, --retry-pending, --yes)
hssk update -i data/input.xlsx               # dry-run update push (--commit, --limit, --delay, --yes)
hssk delete -i data/input.xlsx               # dry-run delete push (--commit, --limit, --delay, --yes)
```

## Safety

- **Dry-run by default**; sending requires `--commit` (CLI) / unticking Dry-run + confirming (GUI).
- A local write-ahead **ledger** records `pending` and `done` `(identifier, exam-date)` keys so
  re-runs skip completed rows and interrupted sends surface for verification (`--retry-pending`).
- The patient must match the medical identifier code **exactly** — the app never guesses between
  multiple matches.
- Tokens are stored in the OS keychain (with a gitignored `chmod 600` file fallback) and never
  logged. Excel files and reports contain patient PII and are gitignored.

## Packaging (Windows installer + macOS DMG)

Native 3-target builds run in GitHub Actions ([`.github/workflows/build.yml`](.github/workflows/build.yml)):
Windows (`x86_64-pc-windows-msvc`), macOS Apple Silicon (`aarch64-apple-darwin`), and macOS Intel
(`x86_64-apple-darwin` cross-compiled on `macos-14`). Installers are attached to tagged releases.

To test a build locally:

**macOS:**
```bash
cargo build --release --locked --workspace
brew install create-dmg
bash packaging/macos/make_app.sh      # assembles & ad-hoc signs dist/HSSK Tools.app
bash packaging/make_dmg.sh            # reads version from Cargo.toml → out/HSSK-Tools-<version>-<arch>.dmg
```

**Windows:**
```powershell
cargo build --release --locked --workspace
New-Item -ItemType Directory -Force -Path dist\hssk-gui | Out-Null
Copy-Item target\release\hssk-gui.exe, target\release\hssk.exe dist\hssk-gui\ -Force
# Install Inno Setup 6 from https://jrsoftware.org/isinfo.php, then:
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" /DMyAppVersion=<version> packaging\hssk_gui.iss
# → out\HSSK-Tools-Setup-<version>.exe
```
