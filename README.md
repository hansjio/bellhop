# bellhop-ai

An open-source (MIT) **local AI coding sidecar, Truth Gate, and `<2 KB` session handoff tool** built in pure Rust (`bellhop-core` + `bellhop-cli`, binary `bellhop-ai`) to work alongside whichever AI coding app you already use (`Claude`, `Codex`, `Antigravity`, `Cursor`, `Gemini CLI`, or local LLMs).

> **Project status:** Active `v0.1` Rust workspace kickoff on `feat/phase1-core` (`bellhop-ai`). See [`docs/DECISIONS.md`](docs/DECISIONS.md), [`docs/RESEARCH_SYNTHESIS.md`](docs/RESEARCH_SYNTHESIS.md), and [`docs/BLUEPRINT.md`](docs/BLUEPRINT.md) for the locked architecture and staged roadmap (`v0.1` -> `v2.0`).

## Why `bellhop-ai`

- **Never trust "All tests pass!" blindly:** A zero-token deterministic **Two-Tier Truth Gate** (`bellhop-ai verify`) separates deterministic hard blocks (missing/mismatched commits, zero-test runs, `conftest.py`/runner tampering, protected-path edits, invisible-Unicode rules injection) from advisory warnings, while keeping human diff review mandatory.
- **Keep sessions crisp across resets:** `bellhop-ai handoff` builds a `<2 KB` repo-reconciled `.bellhop/HANDOFF.md` plus plain-English `WORK_LOG.md` digests and SHA-anchored `check-claims` verification.
- **No harness lock-in:** `bellhop-ai` augments your existing AI app instead of replacing it, respects each repo's `AGENTS.md` / `SKILL.md` / `CLAUDE.md`, and gates repo-defined commands behind Workspace Trust (`approvals.toml`).

---

## Repository Layout

| Folder | Contents |
|---|---|
| `docs/` | Locked decisions ([`DECISIONS.md`](docs/DECISIONS.md)), research synthesis ([`RESEARCH_SYNTHESIS.md`](docs/RESEARCH_SYNTHESIS.md)), and staged blueprint ([`BLUEPRINT.md`](docs/BLUEPRINT.md)) |
| `discovery/` | Scope discovery guide (`DISCOVERY.md`), question bank (`QUESTIONS.md`), and scope template (`SCOPE.md`) |
| `queue/` | Legacy v0 Windows PowerShell scripts (reference while `v0.1`–`v0.2` Rust commands replace them) |
| `templates/` | Starter coordination templates (`AGENTS.md`, `COORDINATION.md`, `AGENT_STATUS.md`, `CLAUDE.md`, `WORK_LOG.md`) |
| `tests/` | Legacy v0 PowerShell verification and repository hygiene suite (`tests/test_kit.py`) |

---

## Legacy v0 PowerShell Kit (`queue/`)

The v0 Windows PowerShell scripts in `queue/` remain runnable as a reference during the `v0.1` Rust build:

- **Prerequisites (v0):** Git 2.20+, Windows PowerShell 5.1 or PowerShell 7+.
- **Install into a target repo:**
  `powershell -ExecutionPolicy Bypass -File bellhop\install.ps1 -Project <repo-path>`
- **Run hygiene & legacy kit tests:**
  `python -m pytest tests/test_kit.py`

## License

MIT — see [`LICENSE`](LICENSE).
