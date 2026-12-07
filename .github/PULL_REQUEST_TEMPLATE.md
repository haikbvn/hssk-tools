## Summary

<!-- What does this PR do and why? Reference the issue it closes if applicable. -->

Closes #

## Type of change

- [ ] Bug fix
- [ ] New feature
- [ ] Refactor / cleanup
- [ ] Documentation
- [ ] Build / packaging
- [ ] Other:

## Checklist

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --locked --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace --locked` passes
- [ ] Shell isolation preserved — `crates/nexa-gui/src/shell/` does not import `nexa_tool_hssk` or reference `hososuckhoe`
- [ ] Safety invariants unchanged (throttling, dry-run default, write-ahead ledger, locking, exact patient match + Column DC guard, zero-PII validation, secret hygiene) — or change is explicitly justified below
- [ ] New user-facing GUI strings added to VI and EN (`ALL_TEXT_KEYS` in `crates/nexa-gui/src/i18n/`) and `tests/golden/vi_messages_golden.json` kept intact
- [ ] No real patient PII, Excel files, tokens, `secrets/`, `*.db*`, or user `mapping*.yaml` committed

## Safety invariant note

<!-- If this PR intentionally touches throttling, dry-run, ledger, patient resolution,
     secret hygiene, or the shell/tool boundary, explain the reasoning here. Otherwise delete this section. -->
