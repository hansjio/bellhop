# Contributing to Bellhop

Thank you for helping improve **Bellhop** (`bellhop-ai`)! Bellhop is an MIT-licensed pure-Rust AI coding sidecar focused on deterministic verification, `<2 KB` session handoffs, and safe cross-subscription delegation.

## Before You Start

- **Check existing plans & scope:** Read [`docs/DECISIONS.md`](docs/DECISIONS.md) and [`docs/OPEN_QUESTIONS.md`](docs/OPEN_QUESTIONS.md) before proposing large new features. Ideas outside the active milestone go into the *"Parking Lot"* section of `docs/OPEN_QUESTIONS.md` first.
- **Scrub private details:** Never paste `.env` contents, API keys, OAuth tokens, or private local file paths into issues or pull requests.

## Reporting Bugs & Suggesting Features

- **Bugs:** Use the [Bug Report](.github/ISSUE_TEMPLATE/bug_report.yml) template and include `bellhop-ai --version`, your OS, minimal reproduction steps, and scrubbed output.
- **Ideas & Enhancements:** Use the [Feature Request](.github/ISSUE_TEMPLATE/feature_request.yml) template and describe the problem or developer time you want to save.
- **Security Issues:** Do **not** open a public issue. Follow [`SECURITY.md`](SECURITY.md).

## Local Development Setup

### Prerequisites

- **Git** (`2.20+`)
- **Rust toolchain** (`1.89+`, `cargo` and `clippy`)
- **Python** (`3.12+` with `pytest` for repository hygiene tests and `eval/` scripts)

### Build & Test

```sh
git clone https://github.com/hansjio/bellhop.git
cd bellhop
cargo test --workspace
```

## Architecture & Coding Standards

- **Pure-Rust core (`bellhop-core` + `bellhop-cli`):** Keep default features free of mandatory C/C++ dependencies so builds work cleanly on Linux, macOS, and Windows.
- **Python boundaries:** Keep Python 3.12+ strictly inside `eval/` and legacy test harnesses—never make Python a runtime dependency of `bellhop-ai`.
- **Compact, readable modules:** Keep Rust source files focused and compact (~150–400 lines where practical) with concise docstrings for public items.
- **Do not weaken checks:** Never skip or weaken existing tests, clippy lints, or Truth Gate rules.

## Verification Checklist (Required Before Opening a PR)

Run these commands locally and confirm all pass:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python -m pytest tests/test_kit.py
cargo run --bin bellhop-ai -- verify --ci --base origin/main
```

## Pull Request Workflow

1. Create an issue (or link an existing one) describing the fix or feature.
2. Branch off `main` using a descriptive branch name (e.g., `fix/...`, `feat/...`, `docs/...`). Never commit directly to `main`.
3. Keep changes scoped to the linked issue and link `Fixes #<n>` or `Refs #<n>` in the PR description.
4. Wait for 3-OS CI (`ubuntu-latest`, `macos-latest`, `windows-latest`) to pass before merge.
