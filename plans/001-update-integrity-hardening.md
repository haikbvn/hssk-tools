# Plan 001: Harden the auto-updater — fail-closed checksum, pinned download host, SHA-pinned release action

> **Executor instructions**: Follow this plan step by step. Run every
> verification command and confirm the expected result before moving to the
> next step. If anything in the "STOP conditions" section occurs, stop and
> report — do not improvise. When done, update the status row for this plan
> in `plans/README.md` — unless a reviewer dispatched you and told you they
> maintain the index.
>
> **Drift check (run first)**: `git diff --stat 3443084..HEAD -- src/hssk_gui/update_download.py src/hssk_gui/update_check.py src/hssk_gui/main_window.py .github/workflows/build.yml tests/test_update_download.py tests/test_gui_threads.py`
> If any in-scope file changed since this plan was written, compare the
> "Current state" excerpts against the live code before proceeding; on a
> mismatch, treat it as a STOP condition.

## Status

- **Priority**: P1
- **Effort**: S
- **Risk**: LOW
- **Depends on**: none
- **Category**: security
- **Planned at**: commit `3443084`, 2026-07-10

## Why this matters

This app runs on clinic machines that hold patient health data, and v1.15 added an assisted auto-updater: it downloads an installer from GitHub Releases and launches it. Today that path has three defense-in-depth gaps: (1) if the GitHub release asset carries no `digest`, verification silently degrades to a size-only check — a substitute artifact of identical byte length would pass; (2) the download URL from the release JSON is fetched verbatim, with no assertion that it is `https` and points at a GitHub host; (3) the CI job that publishes those very installers runs a third-party GitHub Action pinned only to a mutable tag (`@v3`) while holding `contents: write` — a repointed tag could poison an official release. All three fixes are small and independent; together they make the transit/CDN layer of the update path fail closed. (Full artifact signing is a separate, deferred decision — see Maintenance notes.)

## Current state

Relevant files:

- `src/hssk_gui/update_download.py` — Qt-free download+verify module (respx-testable). `_verify` (lines 48–58) checks size always, sha256 only when present. `download_asset` (lines 61–106) streams `asset.url` with `follow_redirects=True` and no scheme/host validation.
- `src/hssk_gui/update_check.py` — builds `Asset(name, url, size, sha256)` from the GitHub `releases/latest` JSON; `sha256` is `None` when the API omits the `digest` field (`_parse_digest`, lines 66–71). `select_asset` (lines 107–116) picks the platform installer.
- `src/hssk_gui/main_window.py` — `_on_update_check_finished` (lines 701–725): when `select_asset` returns `None` it shows a **link-only** banner (open release page in browser); when an asset matches it shows a banner with a "Download & install" action.
- `.github/workflows/build.yml` — line 172: `uses: softprops/action-gh-release@v3` inside the `release` job which has `permissions: contents: write` (lines 165–166). All other actions are first-party (`actions/*`) — leave those alone.
- `tests/test_update_download.py` — existing coverage; uses `_URL = "https://example.com/dl/app.exe"` (line 22) and a redirect test targeting `https://cdn.example.com/app.exe` (lines 55–63). **These URLs will fail the new host pinning and must be updated as part of this plan.**
- `tests/test_gui_threads.py` — `_fake_asset()` (lines 270–271) returns `sha256=None`; `test_update_check_offers_download_when_asset_matches` (lines 316–335) asserts the download-offer banner appears.

Excerpt — the fail-open verify, `src/hssk_gui/update_download.py:48-58`:

```python
def _verify(path: Path, asset: Asset) -> None:
    actual_size = path.stat().st_size
    if actual_size != asset.size:
        raise DownloadError(f"size mismatch: expected {asset.size}, got {actual_size}")
    if asset.sha256:
        digest = hashlib.sha256()
        with path.open("rb") as f:
            for chunk in iter(lambda: f.read(_CHUNK_SIZE), b""):
                digest.update(chunk)
        if digest.hexdigest().lower() != asset.sha256.lower():
            raise DownloadError("checksum mismatch")
```

Excerpt — the unpinned stream, `src/hssk_gui/update_download.py:80`:

```python
    with httpx.stream("GET", asset.url, follow_redirects=True, timeout=timeout) as resp:
```

Excerpt — the GUI's existing fallback (reuse this pattern), `src/hssk_gui/main_window.py:710-719`:

```python
        if asset is None:
            # No installer/DMG matches this OS/arch (or the release has none) — fall back to
            # today's link-only notification.
            self.update_banner.show_message(
                tr("update_available").format(version=version),
                severity="info",
                link_text=tr("update_link"),
                link_url=result.html_url,
            )
            return
```

Error-flow context: `DownloadUpdateWorker.run` (`src/hssk_gui/workers.py:147-159`) maps `DownloadError` → `failed.emit(str(exc), "verify")`, which `_on_download_failed` (`main_window.py:767-775`) renders as the `update_verify_failed` banner with an open-in-browser link. Raising `DownloadError` early therefore already has a graceful UX path.

Repo conventions: comments state constraints, not narration; every user-facing string goes through `i18n.tr(key)` (no new strings needed in this plan); `update_download.py`/`update_check.py` must stay Qt-free (their module docstrings say so).

## Commands you will need

| Purpose | Command | Expected on success |
|---------|---------|---------------------|
| Targeted tests | `.venv/bin/pytest tests/test_update_download.py tests/test_update_check.py tests/test_gui_threads.py -q` | all pass |
| Full suite | `.venv/bin/pytest -q` | 488+ passed (488 at baseline) |
| Lint | `.venv/bin/ruff check . && .venv/bin/ruff format --check .` | "All checks passed!", "files already formatted" |
| Types | `.venv/bin/mypy` | "Success: no issues found" |

(All verified green at the planned-at commit.)

## Scope

**In scope** (the only files you should modify):
- `src/hssk_gui/update_download.py`
- `src/hssk_gui/main_window.py` (only `_on_update_check_finished`)
- `.github/workflows/build.yml` (only the `softprops/action-gh-release` line)
- `tests/test_update_download.py`
- `tests/test_gui_threads.py` (only `_fake_asset` and one new test)

**Out of scope** (do NOT touch, even though they look related):
- `src/hssk_gui/update_check.py` — `sha256: None` stays representable; rejection happens at the consumers.
- Artifact signing / notarization, and changing how `_install_update` launches the installer — separately deferred (see `plans/README.md`).
- The engine's `src/hssk/api/client.py` — the updater deliberately does not use it (see `update_check.py` module docstring).
- First-party `actions/*` pins in build.yml.

## Git workflow

- Branch: `advisor/001-update-integrity-hardening`
- Commit style (matches `git log`): `fix: fail-closed update verification + pinned download host` / `chore: pin release action to commit SHA`
- Do NOT push or open a PR unless the operator instructed it.

## Steps

### Step 1: Fail closed when the release has no checksum

In `src/hssk_gui/update_download.py`, add a guard at the top of `download_asset`, before `httpx.stream` (keep `_verify` unchanged — the guard makes its `if asset.sha256:` branch always-taken in practice, but `_verify` stays correct for direct callers):

```python
    if not asset.sha256:
        raise DownloadError("release asset has no sha256 digest — refusing unverifiable download")
```

**Verify**: `.venv/bin/pytest tests/test_update_download.py -q` → existing tests that construct assets with `sha256=None` now FAIL. That is expected; fix them in Step 4. (This confirms the guard actually bites.)

### Step 2: Pin the download URL to https + GitHub hosts

In the same file, add near `_CHUNK_SIZE`:

```python
_ALLOWED_HOSTS = frozenset(
    {"github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"}
)
```

and in `download_asset`, immediately after the Step 1 guard (use `urllib.parse.urlsplit`; add the import at the top with the other stdlib imports):

```python
    parts = urlsplit(asset.url)
    if parts.scheme != "https" or parts.hostname not in _ALLOWED_HOSTS:
        raise DownloadError(f"refusing download from unexpected URL host: {parts.hostname!r}")
```

Only the *initial* URL is validated; redirects stay allowed (`follow_redirects=True`) because GitHub serves assets via a redirect to its own CDN and the connection is TLS-verified end to end. State that constraint in a one-line comment on `_ALLOWED_HOSTS`.

**Verify**: `.venv/bin/ruff check src/hssk_gui/update_download.py` → passes.

### Step 3: Skip the download offer entirely when no digest is published

In `src/hssk_gui/main_window.py::_on_update_check_finished`, change the fallback condition so an asset without a digest gets the link-only banner (same UX as no matching asset), instead of offering a download that Step 1 would fail:

```python
        asset = select_asset(result.assets)
        if asset is None or not asset.sha256:
```

Keep the rest of the branch byte-identical (it already shows the link-only banner and returns).

**Verify**: `.venv/bin/ruff check src/hssk_gui/main_window.py` → passes.

### Step 4: Update the download tests for the new rules

In `tests/test_update_download.py`:

1. Change `_URL` to `"https://github.com/haikbvn/hssk-tools/releases/download/v99.0.0/app.exe"` and the redirect test's target to `"https://objects.githubusercontent.com/app.exe"` (update both the mock and the assertion URL).
2. The `_asset()` helper currently defaults `sha256=None` — change the default to the real digest of `_CONTENT` (`hashlib.sha256(_CONTENT).hexdigest()`) so existing happy-path tests represent a normally-verified download.
3. Add three new tests (model them on `test_download_size_mismatch_raises_and_deletes`, lines 78–82):
   - `test_download_missing_sha256_fails_closed` — `_asset(sha256=None)` (pass explicitly) → `pytest.raises(DownloadError, match="no sha256")`; assert `list(tmp_path.iterdir()) == []` and **no network mock is registered** (the refusal must happen before any request; use `respx.mock` with no routes or assert `respx.calls` is empty).
   - `test_download_rejects_http_scheme` — asset URL `http://github.com/...` → `DownloadError`, no request made.
   - `test_download_rejects_off_host_url` — asset URL `https://evil.example.com/app.exe` → `DownloadError`, no request made.

**Verify**: `.venv/bin/pytest tests/test_update_download.py -q` → all pass (existing + 3 new).

### Step 5: Update the GUI fixture and add the link-only fallback test

In `tests/test_gui_threads.py`:

1. `_fake_asset()` (line 270) currently returns `sha256=None`. Give it a digest: `sha256="0" * 64`. (The download worker is faked in these tests, so the value is never checked — it only needs to be truthy so `_on_update_check_finished` still offers the download.)
2. Add `test_update_check_asset_without_digest_gets_link_only_banner`, modeled directly on `test_update_check_offers_download_when_asset_matches` (lines 316–335): monkeypatch `select_asset` to return an asset with `sha256=None`, run the check, then assert the banner is visible and shows a **link** rather than an action — inspect how `banner.show_message` distinguishes `link_text` vs `action_text` (see `src/hssk_gui/banner.py`) and assert on the cheapest observable (e.g. the action button absent/hidden while the link is set). If banner internals expose nothing assertable, monkeypatch `window.update_banner.show_message` with a recording stub and assert it was called with `link_url=...` and no `on_action`.

**Verify**: `.venv/bin/pytest tests/test_gui_threads.py -q` → all pass.

### Step 6: Pin the release action to a commit SHA

Resolve the commit the `v3` tag of `softprops/action-gh-release` currently points to:

```
git ls-remote https://github.com/softprops/action-gh-release refs/tags/v3 refs/tags/v3.*
```

Take the newest v3.x tag's commit SHA (dereference annotated tags: prefer the `^{}` line if present) and edit `.github/workflows/build.yml:172` to:

```yaml
      - uses: softprops/action-gh-release@<full-40-char-sha>  # v3.x.y
```

**Verify**: `grep -n "action-gh-release@" .github/workflows/build.yml` → shows a 40-hex-char SHA with a version comment; `git ls-remote` output recorded in the commit message body.

### Step 7: Full-suite gate

**Verify**: `.venv/bin/pytest -q` → all pass; `.venv/bin/ruff check . && .venv/bin/ruff format --check .` → clean; `.venv/bin/mypy` → clean.

## Test plan

- New tests (Step 4): missing-digest fail-closed, http-scheme rejection, off-host rejection — all asserting no network request is issued and no file remains.
- New test (Step 5): GUI shows link-only banner for a digest-less asset.
- Updated fixtures: GitHub-host URLs in `test_update_download.py`, truthy digest in `_fake_asset()`.
- Pattern to follow: `tests/test_update_download.py::test_download_size_mismatch_raises_and_deletes` (respx + `pytest.raises` + empty-dir assertion).
- Verification: `.venv/bin/pytest -q` → all pass, ≥4 new tests.

## Done criteria

Machine-checkable. ALL must hold:

- [ ] `.venv/bin/pytest -q` exits 0
- [ ] `.venv/bin/ruff check . && .venv/bin/ruff format --check .` exits 0
- [ ] `.venv/bin/mypy` exits 0
- [ ] `grep -n "if not asset.sha256" src/hssk_gui/update_download.py` matches
- [ ] `grep -n "_ALLOWED_HOSTS" src/hssk_gui/update_download.py` matches
- [ ] `grep -En "action-gh-release@[0-9a-f]{40}" .github/workflows/build.yml` matches
- [ ] `git status` shows no modified files outside the in-scope list
- [ ] `plans/README.md` status row updated

## STOP conditions

Stop and report back (do not improvise) if:

- `download_asset` or `_verify` no longer match the excerpts above (drifted).
- The GitHub release JSON turns out to be consumed anywhere else that would break when digest-less assets stop being offered (search `select_asset(` callers — at the planned-at commit the only caller is `main_window.py`).
- `git ls-remote` for `softprops/action-gh-release` shows no `v3*` tags (the workflow may have moved to another major; report instead of guessing a SHA).
- Any test other than the ones this plan names starts failing.

## Maintenance notes

- **Deliberately deferred**: real artifact signing (Authenticode / notarization / a pinned minisign key verified by the app before launch). The sha256 here still originates from the same GitHub API response as the URL, so GitHub-release compromise remains the residual trust boundary. Recorded as rejected-for-now in `plans/README.md`; revisit if distribution widens.
- If GitHub ever changes its asset CDN hostname, downloads will fail closed with the "unexpected URL host" error — the fix is a one-line addition to `_ALLOWED_HOSTS`.
- Releases must now always publish digests (GitHub adds `digest` automatically for API-uploaded assets). If a release is ever hand-uploaded and digest-less, operators get the link-only banner — that is intended behavior, not a bug.
- Reviewer focus: Step 3's condition change must not alter the no-asset path; the new tests must assert *no request was made* (that's the fail-closed property).
