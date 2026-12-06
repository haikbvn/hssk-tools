# Security Policy

## Supported Versions

Only the **latest release** receives security fixes. Check
[Releases](../../releases/latest) for the current version.

| Version | Supported |
|---------|-----------|
| 2.0.x (latest) | ✓ |
| < 2.0 | ✗ |

## Reporting a Vulnerability

**Please do not open a public GitHub issue for security vulnerabilities.**

### Preferred: GitHub private security advisory

Go to **Security → Report a vulnerability** in this repository and submit the form.
GitHub keeps the report confidential until a fix is published.

### Fallback: email

Send details to **haikbvn@gmail.com** with the subject line:
`[SECURITY] nexa — <brief description>`.

We aim to acknowledge reports within **5 business days** and provide a fix or mitigation timeline
within **14 days** of confirmation.

### What to include

- A clear description of the vulnerability and its potential impact.
- Steps to reproduce, using **synthetic or redacted data only** (see below).
- Your Nexa version (`nexa --version`), operating system/architecture, and whether you are running
  from source or a packaged installer (`Nexa.app` / `Nexa-Setup-*.exe`).

## Critical: Protect Patient Data in Reports

Nexa's built-in HSSK tool handles patient **personally identifiable information (PII)**. When
preparing a report:

- **Never include real patient names, CCCD/ID numbers, health insurance numbers, phone numbers, or
  other PII** from actual records. Use fabricated/anonymised examples.
- **Never attach real Excel files, `config/**/mapping.yaml`, `mapping.update.yaml`, `nexa.db` /
  `nexa.db-wal` / `nexa.db-shm`, `payloads/`, or run reports** generated against live data.
- **Never include API tokens, passwords, or OTP codes.** Revoke and rotate any credential you
  suspect has been exposed before sending the report.

## Security Architecture & Local Controls

Nexa (`v2.0.0`) enforces defense-in-depth protections for credentials, PII, diagnostics, and updates:

- **Provider-scoped secret storage (`ProviderSecretVault`, `crates/nexa-platform/src/secrets.rs`)**:
  - Secrets (such as HSSK session tokens) are stored in the **OS Keychain / Credential Manager**
    under `service = "nexa"` and `user = "<provider_id>:<key>"` (via `keyring` / `keyring-core`).
  - If the OS keyring is unavailable or errors, Nexa falls back to atomic `chmod 600` JSON files
    inside a `chmod 700` directory (`<secrets_dir>/<provider_id>/<key>.json`) and automatically
    migrates back to the keyring on subsequent reads when available.
  - Secrets **never** enter SQLite (`nexa.db`) or `ui-settings.json`.
  - In-memory `Credentials` (password) and `OtpCode` wrap `Zeroizing<String>` and implement
    `Zeroize` on drop/error with redacted `Debug` output.
- **PII gitignore & zero-PII validation**:
  - `.gitignore` excludes `config/**/mapping.yaml`, `config/**/mapping.update.yaml`, `*.db`,
    `*.db-wal`, `*.db-shm`, `secrets/`, `payloads/`, reports, and Excel workbooks.
  - `RecordSchema::validate_payload` validates payload structure without logging cell PII or
    mutating wire bytes.
- **Log & support bundle redaction (`crates/nexa-platform/src/logging.rs`, `support_bundle.rs`)**:
  - `RotatingRedactingWriter` redacts `Bearer` tokens, JWTs, passwords, OTPs, access/refresh
    tokens, and phone numbers before writing `<data_dir>/logs/nexa.log`.
  - Support bundles double-redact `snapshot.json` and `logs/*.log*`, include non-secret tool YAML
    configs (and `events.jsonl` only when explicitly opted in), and **strictly exclude** `secrets/`,
    `nexa.db`, `nexa.db-wal`, `nexa.db-shm`, `payloads/`, and `search_response_*.json`.
- **Fail-closed auto-updater (`crates/nexa-platform/src/updater.rs`)**:
  - Release checks and downloads use an isolated anonymous HTTPS client restricted exclusively to
    allowlisted GitHub hosts (`github.com`, `objects.githubusercontent.com`,
    `release-assets.githubusercontent.com`) with a maximum of 5 validated HTTPS redirects.
  - Downloads are **fail-closed**: assets missing a `sha256` digest are refused, and downloaded
    bytes must match both the expected file size and SHA-256 checksum before being handed off.

## Scope

**In scope** (defects in Nexa):

- Secret/token storage or memory handling in `ProviderSecretVault` (`crates/nexa-platform/src/secrets.rs`),
  keyring/fallback file permissions, or secret leakage into logs, `nexa.db`, `ui-settings.json`, or
  support bundles.
- Payload assembly or Excel parsing bugs that could leak or corrupt patient data.
- Rust dependency vulnerabilities (CVEs in `reqwest`/`rustls`, `rusqlite`, `calamine`,
  `rust_xlsxwriter`, `gpui-kit`, `keyring`, `zip`, `serde-saphyr`, etc.).
- Bypasses of `ThrottledApiClient` rate limiting, circuit breaker, `ExecutionMode::DryRun` /
  `LiveConfirmation`, `RunLock`, or write-ahead ledger dedup that could cause uncontrolled writes.
- Updater host/redirect/SHA-256 verification bypasses, insecure local file handling, path traversal,
  or privilege escalation in packaged installers (`Nexa.app` / `Nexa-Setup-*.exe`).

**Out of scope** (not our system to fix):

- Vulnerabilities in **hososuckhoe.com.vn** or other external third-party portals. Nexa is an
  authorized client of those systems; we are not their maintainer. Report portal defects directly to
  the system operator. **Do not probe or test live external portals while investigating Nexa.**
- The design of undocumented external API endpoints outside our control.

## Safe-Harbour

We will not pursue legal action against researchers who report vulnerabilities in good faith under
this policy, provided they do not access patient data belonging to facilities other than their own,
do not disrupt live external systems, and follow the disclosure process above.
