# Plan 026: Harden HTTPS transport, updater size/timeout limits, support-bundle/CSV safety, and macOS packaging

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for `026`
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 461e4c2..HEAD -- crates/nexa-tool-hssk/src/auth/login.rs crates/nexa-tool-hssk/src/auth/profile.rs crates/nexa-tool-hssk/src/api/client.rs crates/nexa-platform/src/updater.rs crates/nexa-platform/src/maintenance.rs crates/nexa-platform/src/logging.rs crates/nexa-platform/src/support_bundle.rs crates/nexa-batch/src/runner.rs crates/nexa-batch/src/report.rs crates/nexa-tabular/src/excel/export_writer.rs packaging/macos/make_app.sh`
> If any in-scope file changed since this plan was written (note: Plan `025` also edits `runner.rs`, though a different function), compare the "Current state" excerpts against the live code before proceeding; on a mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1 (Release-Blocking — Security)
- **Effort**: M
- **Risk**: LOW
- **Depends on**: none (minor non-overlapping edit in `runner.rs` if run alongside `025`)
- **Category**: security
- **Planned at**: commit `461e4c2`, 2026-12-06

## Why this matters

Six security and data-minimization hardening gaps remain across transport, updates, diagnostics, CSV exports, and macOS packaging:

1. **Cleartext non-loopback `http://` allowed in API/profile clients**: `HsskAuthClient::new` (`login.rs:125, 512-529`) rejects non-loopback `http://`, whereas `HsskApiClient::new` (`api/client.rs:69-85`) and `fetch_profile` (`auth/profile.rs:167-194`) accept any `http://` URL, risking cleartext Bearer JWT and PHI transmission on misconfigured `NEXA_HSSK_BASE_URL`.
2. **Unbounded updater disk stream + 30s total transfer timeout**: `updater::download_asset` (`updater.rs:367-369, 403-450`) sets `.timeout(...)` (30s total request+body timeout, aborting legitimate clinic downloads on slow links) and only checks `actual_size != asset.size` *after* EOF (allowing unbounded bytes to stream to `<asset>.part`).
3. **Symlink traversal in retention purge & support-bundle walk**: `maintenance::find_old_runs` (`maintenance.rs:55-76`) and `support_bundle::collect_yaml_tree` (`support_bundle.rs:147-170`) use `Path::is_dir()` / `fs::metadata` / `is_file()`, following symlinks outside `<output_dir>` or `<config_dir>`.
4. **Unredacted `events.jsonl` + YAML `defaults:` + missing `"token"` pattern**: `build_support_bundle` (`support_bundle.rs:259-274`) writes raw YAML configs (including `defaults:` values where clinics can store custom clinic/patient-detail defaults) and raw opted-in `events.jsonl` (which stores up to 1,000-char HTTP error bodies); `redact_secrets` (`logging.rs:23-35`) omits `"token"` / `token=`.
5. **Windows artifact path & Excel CSV formula neutralization**: `sanitize_artifact_relpath` (`runner.rs:340-349`) misses Windows `Prefix` (`C:foo`) and `RootDir` (`\foo`); `CsvReportSink` (`report.rs:138-157`) and `ExportWriter` CSV mode (`export_writer.rs:227-234`) write Excel-targeted BOM CSVs without escaping leading formula characters (`=`, `+`, `-`, `@`, `\t`, `\r`).
6. **Local macOS `.app` script copies gitignored `mapping*.yaml`**: `packaging/macos/make_app.sh:61` runs `cp -R "$REPO_ROOT/config" "$RES_DIR/config"`, packaging local `mapping.yaml`/`mapping.update.yaml` on developer machines.

## Current state

- `crates/nexa-tool-hssk/src/auth/login.rs:512-529`: `fn validate_auth_base_url(raw: &str) -> Result<String, AuthError>` allows `https` or loopback `http` (`127.0.0.1`, `localhost`, `::1`, `[::1]`).
- `crates/nexa-tool-hssk/src/api/client.rs:69-85` & `auth/profile.rs:167-194`: neither validates `config.base_url`.
- `crates/nexa-platform/src/updater.rs:362-371, 408-450`: `.timeout(Duration::from_secs_f64(settings.default_http.read_timeout.max(30.0)))` and no `done > asset.size` check inside the `loop`.
- `crates/nexa-platform/src/maintenance.rs:20-34, 54-78` & `support_bundle.rs:147-192, 255-275`: `path.is_dir()` / `fs::metadata` / `is_yaml_file(&p)` follow symlinks; YAML and `events.jsonl` bytes written without `redact_secrets`.
- `crates/nexa-platform/src/logging.rs:23-35`: `JSON_SECRET_RE` and `KV_SECRET_RE` match `password|otp|access_token|refresh_token` (missing `token`).
- `crates/nexa-batch/src/runner.rs:340-349`:
  ```rust
  fn sanitize_artifact_relpath(raw: &str) -> Option<&Path> {
      let p = Path::new(raw);
      if p.is_absolute()
          || p.components()
              .any(|c| matches!(c, std::path::Component::ParentDir))
      {
          return None;
      }
      Some(p)
  }
  ```
- `crates/nexa-batch/src/report.rs:138-157` & `crates/nexa-tabular/src/excel/export_writer.rs:227-234`: unescaped `csv::Writer` fields.
- `packaging/macos/make_app.sh:61`: `cp -R "$REPO_ROOT/config" "$RES_DIR/config"`.

## Commands you will need

| Purpose | Command | Expected on success |
|---|---|---|
| Format check | `cargo fmt --all -- --check` | exit 0 |
| Platform tests | `cargo test -p nexa-platform --locked` | all pass |
| Tabular / Batch / HSSK tests | `cargo test -p nexa-tabular -p nexa-batch -p nexa-tool-hssk --locked` | all pass |
| Shell script syntax | `bash -n packaging/macos/make_app.sh` | exit 0 |
| Full lint & test | `cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` | exit 0, all pass |
| Shell isolation | `! grep -rnE "nexa_tool_hssk\|hososuckhoe" crates/nexa-gui/src/shell/` | exit 0 (0 matches) |

## Scope

**In scope**:
- `crates/nexa-tool-hssk/src/auth/login.rs`
- `crates/nexa-tool-hssk/src/auth/profile.rs`
- `crates/nexa-tool-hssk/src/api/client.rs`
- `crates/nexa-platform/src/updater.rs`
- `crates/nexa-platform/src/maintenance.rs`
- `crates/nexa-platform/src/logging.rs`
- `crates/nexa-platform/src/support_bundle.rs`
- `crates/nexa-batch/src/runner.rs` (`sanitize_artifact_relpath` `:340-349` only)
- `crates/nexa-batch/src/report.rs` (`CsvReportSink`)
- `crates/nexa-tabular/src/excel/export_writer.rs` (`ExportBackend::Csv` + optional shared CSV formula helper)
- `packaging/macos/make_app.sh`
- Tests: `crates/nexa-platform/tests/platform_contracts_tests.rs`, `crates/nexa-tool-hssk/tests/auth_tests.rs`, `crates/nexa-batch/tests/jobs_tests.rs`, `crates/nexa-tabular/tests/schema_tests.rs`
- `plans/README.md` (status row)

**Out of scope**:
- `crates/nexa-platform/src/secrets.rs` (Plan `023`)
- `crates/nexa-gui/*`, `crates/nexa-cli/*`
- `packaging/nexa_gui.iss`

## Git workflow

- Branch: `advisor/026-transport-updater-support-bundle-and-packaging-security`
- Commit style: Conventional Commits, e.g. `fix(security): harden HTTPS checks, updater stream bounds, support redaction, and CSV escaping`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Enforce HTTPS for non-loopback `base_url` in `HsskApiClient::new` and `fetch_profile`

1. Promote `validate_auth_base_url` (`login.rs:512-529`) to `pub(crate) fn validate_portal_base_url(raw: &str) -> Result<String, AuthError>` (keeping `validate_auth_base_url` as an alias/wrapper if needed).
2. Call `validate_portal_base_url(&config.base_url)?` at the start of `fetch_profile` (`auth/profile.rs:167-175`) and `HsskApiClient::new` (`api/client.rs:69-85`, mapping `AuthError` to `NexaError::Auth` or `NexaError::Config`).

**Verify**: `cargo test -p nexa-tool-hssk --test auth_tests --locked` → all pass.

### Step 2: Cap updater streamed bytes & switch `.timeout()` to `.read_timeout()` (`updater.rs:310-461`)

1. Define `const MAX_UPDATE_BYTES: u64 = 512 * 1024 * 1024;` in `crates/nexa-platform/src/updater.rs`.
2. In `download_asset`:
   - Reject `asset.size == 0 || asset.size > MAX_UPDATE_BYTES` upfront with `UpdateDownloadError::SizeMismatch { expected: asset.size, actual: 0 }` (or `DisallowedUrl` / `Http` if `asset.size == 0`—note check existing `platform_contracts_tests.rs` mock `Asset` sizes first so no test uses `size: 0` unintentionally!).
   - Inside the chunk loop (`:423-426`), BEFORE `out_file.write_all(&chunk)?`, check `if done.saturating_add(chunk.len() as u64) > asset.size { return Err(UpdateDownloadError::SizeMismatch { expected: asset.size, actual: done.saturating_add(chunk.len() as u64) }); }` so oversized streams abort immediately and delete `.part`.
   - Switch `.timeout(Duration::from_secs_f64(...))` (`:367-369`) to `.read_timeout(Duration::from_secs_f64(...))`.

**Verify**: `cargo test -p nexa-platform --test platform_contracts_tests --locked` → all pass.

### Step 3: Reject symlinks in `maintenance.rs` and `support_bundle.rs`

1. In `crates/nexa-platform/src/maintenance.rs:20-78`:
   - Check `entry.file_type()` and skip any `ft.is_symlink() || !ft.is_dir()` in `find_old_runs` (both levels).
   - Use `fs::symlink_metadata(path)` in `check_run_dir` (`:21`) and skip if `meta.file_type().is_symlink()`.
2. In `crates/nexa-platform/src/support_bundle.rs:155-192`:
   - Check `entry.file_type()` and skip `ft.is_symlink()` in `collect_config_yamls` and `collect_yaml_tree`.
   - Pass a `depth: usize` parameter to `collect_yaml_tree` capped at `MAX_YAML_DEPTH = 8`.
   - Also check `logs_dir` loop (`:229-239`) with `entry.file_type()` skipping symlinks.

**Verify**: `cargo check -p nexa-platform --locked` → exit 0.

### Step 4: Tighten `redact_secrets` and sanitize support-bundle YAML + `events.jsonl` (`logging.rs`, `support_bundle.rs`)

1. In `crates/nexa-platform/src/logging.rs:23-35`:
   - Add `token` to both `JSON_SECRET_RE` and `KV_SECRET_RE` (preserving existing capture structure).
   - Add `pub fn open_with_max_bytes(path: impl Into<PathBuf>, max_bytes: u64) -> io::Result<Self>` on `RotatingRedactingWriter` (`open` delegates with `MAX_LOG_BYTES`).
2. In `crates/nexa-platform/src/support_bundle.rs:255-275`:
   - For `events.jsonl` (`:268-274`): decode via `String::from_utf8_lossy(&bytes)` and write `redact_secrets(&text).as_bytes()`.
   - For YAML mapping configs (`:259-264`): sanitize each file through `sanitize_support_yaml(&raw_text)` which: (a) replaces any scalar values under a top-level `defaults:` block with `"«redacted»"` (preserving keys/structure and `columns:` / `search:` / `computed:` diagnostics), and (b) runs `redact_secrets` across the whole YAML text. (Wait: keep `sanitize_support_yaml` simple and line/indentation-safe or parse/scrub via `serde_saphyr` if available, falling back to `redact_secrets` on parse error—never fail the bundle!)

**Verify**: `cargo test -p nexa-platform --test platform_contracts_tests --locked` → all pass.

### Step 5: Harden artifact paths & neutralize CSV formula prefixes (`runner.rs`, `report.rs`, `export_writer.rs`)

1. In `crates/nexa-batch/src/runner.rs:340-349`: update `sanitize_artifact_relpath` so `raw` must be non-empty and ALL `p.components()` satisfy `matches!(c, Component::Normal(_) | Component::CurDir)`.
2. Add a small helper `pub fn escape_csv_formula(cell: &str) -> std::borrow::Cow<'_, str>` in `nexa-tabular` (e.g. `export_writer.rs` or a tiny helper) and reuse it in both `CsvReportSink` (`crates/nexa-batch/src/report.rs:146-156`) and `ExportWriter::write_lookup` (`export_writer.rs:227-234`):
   - Prefix `'` when `cell` starts with `'='`, `'+'`, `'@'`, `'\t'`, `'\r'`, or when it starts with `'-'` and is NOT a plain negative finite number (e.g. `-12.5` stays `-12.5`, while `-1+cmd|...` or `---` gets prefixed with `'`).

**Verify**: `cargo test -p nexa-tabular -p nexa-batch --locked` → all pass.

### Step 6: Filter `config/` copy in `packaging/macos/make_app.sh`

In `packaging/macos/make_app.sh:61`: replace `cp -R "$REPO_ROOT/config" "$RES_DIR/config"` with a selective copy that copies ONLY `*.example.yaml` files while preserving directory layout under `$RES_DIR/config` (never copying `mapping.yaml` or `mapping.update.yaml`), e.g.:
```bash
while IFS= read -r -d '' cfg_file; do
  rel_path="${cfg_file#"$REPO_ROOT/config/"}"
  mkdir -p "$RES_DIR/config/$(dirname "$rel_path")"
  cp "$cfg_file" "$RES_DIR/config/$rel_path"
done < <(find "$REPO_ROOT/config" -type f -name '*.example.yaml' -print0)
```

**Verify**: `bash -n packaging/macos/make_app.sh && cargo fmt --all -- --check && cargo clippy --workspace --locked --all-targets -- -D warnings && cargo test --workspace --locked` → all pass, 0 warnings.

## Test plan

1. **`crates/nexa-platform/tests/platform_contracts_tests.rs`**:
   - `updater_download_rejects_missing_digest_unsafe_name_bad_host_redirect_oversize_and_cancel`: `wiremock` tests covering all fail-closed `download_asset` error arms + `.part` deletion.
   - `rotating_redacting_writer_redacts_tokens_and_rotates_backups`: uses `open_with_max_bytes` to verify `"token"`/`Bearer` redaction and `.1`/`.2`/`.3` rotation.
   - `maintenance_and_support_bundle_skip_symlinks_and_redact_defaults_and_events` (`#[cfg(unix)]`): symlinked `run-*` / YAML skipped; `events.jsonl` and `defaults:` values redacted in zip.
2. **`crates/nexa-tool-hssk/tests/auth_tests.rs`**:
   - `api_client_and_fetch_profile_reject_non_loopback_http`: asserts `http://api.example.com` fails, `http://127.0.0.1:<port>` and `https://...` succeed.
3. **`crates/nexa-batch/tests/jobs_tests.rs` & `crates/nexa-tabular/tests/schema_tests.rs`**:
   - `csv_sinks_neutralize_formula_prefixes_while_keeping_negative_numbers`: checks `=CMD()`, `+1`, `@SUM`, `-1+1` vs `-42.5`.
   - `sanitize_artifact_relpath_blocks_traversal_and_drive_prefixes`.

## Done criteria

- [ ] `cargo fmt --all -- --check` exits 0
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` exits 0
- [ ] `cargo test --workspace --locked` exits 0 with all new tests passing
- [ ] `bash -n packaging/macos/make_app.sh` exits 0
- [ ] `! grep -rnE "nexa_tool_hssk|hososuckhoe" crates/nexa-gui/src/shell/` exits 0
- [ ] Only in-scope files modified (`git status`)
- [ ] `plans/README.md` status row for `026` updated to `DONE`

## STOP conditions

Stop and report back (do not improvise) if:
- Any excerpt in "Current state" does not match live files at `461e4c2`.
- Adding `asset.size == 0` rejection breaks an existing `platform_contracts_tests.rs` test that constructs dummy `Asset { size: 0, ... }` — verify existing tests first.
- CSV formula escaping breaks any existing `jobs_tests.rs` exact CSV assertion.
- A step's verification fails twice.

## Maintenance notes

- `sanitize_support_yaml` protects clinic `defaults:` values even when operators customize `mapping.yaml` with facility/doctor/patient-detail defaults.
- When adding future `config/<tool>/` assets, keep distributable templates named `*.example.yaml` so `make_app.sh` bundles them automatically.
