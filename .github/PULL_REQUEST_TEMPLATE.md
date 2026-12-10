## Summary

<!-- Briefly describe what this PR changes and why. -->

## Linked Issue

<!-- Link the tracking issue, e.g. Fixes #123 or Refs #123 -->

## Local Verification

- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `python -m pytest tests/test_kit.py`
- [ ] `cargo run --bin bellhop-ai -- verify --ci --base origin/main`

## Scope & Hygiene

- [ ] Changes stay scoped to the linked issue and respect `docs/DECISIONS.md`
- [ ] No secrets, `.env` values, or private paths included
- [ ] Protected files (`AGENTS.md`, `CLAUDE.md`, `.bellhop.toml`, `.env*`) were not modified unintentionally
