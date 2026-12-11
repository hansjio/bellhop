# Bellhop

An open-source (MIT) **local AI coding sidecar, Two-Tier Truth Gate, and `<2 KB` session handoff tool** built in pure Rust (`bellhop-core` + `bellhop-cli`; CLI executable `bellhop-ai`) to work alongside whichever AI coding harness you already use (`Claude`, `Codex`, `Antigravity`, `Cursor`, `Gemini CLI`, or local LLMs).

> **Naming note:** The application and GitHub repository are **Bellhop**. The install package and CLI executable use `bellhop-ai` solely to avoid registry (`crates.io`/`PyPI`) and `$PATH` collisions with unrelated existing tools named `bellhop`.
> **Project status (`v0.3.0`):** Core Truth Gate & `<2 KB` handoff (`v0.1`), cross-bucket delegation, billing/MCP firewall, short-path worktrees, blind review, and atomic CAS `land` (`v0.2.0`), plus `v0.3.0` Phases 3A–3D (native hooks, thin 3-tool MCP, `verify --clean`, `advise`, `W01`–`W07` waste warnings, trust-safe `[roles]` + `.bellhop/local.toml` stealth overlay, managed-copy `loadout`, dated `perks`, local `history.jsonl`/`stats`, scrubbed `feedback`, 0-token `fpr-check`, `eval/` harness, and `#22` no-git/beginner UX) are implemented and verified, with 0-token Tier-1 FPR certified at `k = 0` false positives over `N = 3,500` clean commits across 2 repositories (`0.0000%` observed FPR; `0.0856%` 95% Clopper-Pearson upper bound `<= 0.1%`). Tagging `v0.3.0` is staged behind final 3-OS CI and external dogfood confirmation. See [`docs/DECISIONS.md`](docs/DECISIONS.md), [`docs/RESEARCH_SYNTHESIS.md`](docs/RESEARCH_SYNTHESIS.md), [`docs/V03_RESEARCH_SYNTHESIS.md`](docs/V03_RESEARCH_SYNTHESIS.md), [`docs/BLUEPRINT.md`](docs/BLUEPRINT.md), [`docs/REFERENCES.md`](docs/REFERENCES.md), and [`docs/OPEN_QUESTIONS.md`](docs/OPEN_QUESTIONS.md).

---

## How Bellhop Works (`v0.1`)

```mermaid
flowchart LR
    U["Human + AI Harness"] --> P["bellhop-ai preflight<br/>(0-token gap check & starter prompts)"]
    P --> E["AI Edits Code"]
    E --> T["Workspace Trust<br/>(~/.config/bellhop-ai/approvals.toml)"]
    T --> V["bellhop-ai verify<br/>(Two-Tier Truth Gate + Polyglot Test Runner)"]
    V -- "Tier-1 Hard Block (exit 2)" --> E
    V -- "Checks passed — review diff" --> R["Human Diff Review<br/>(Focus cues + Not-checked list)"]
    R --> H["bellhop-ai handoff & digest<br/>(&lt;2 KB .bellhop/HANDOFF.md + WORK_LOG.md)"]
```

## How Cross-Bucket Delegation Works (`v0.2.0`)

```mermaid
flowchart LR
    L["Lead / Human<br/>(bellhop-ai delegate)"] --> FW["Billing & MCP Firewall<br/>(env_clear allowlist; no API key leak)"]
    FW --> WT["Short-Path Worktree<br/>(%USERPROFILE%/.bellhop-wt on Windows)"]
    WT --> B["Builder Worker<br/>(claude / codex / agy / local LLM)"]
    B --> MR["MARCH Blind Review<br/>(stripped diff -> cross-family reviewer)"]
    MR --> VG["bellhop-ai verify<br/>(rebased post-merge Truth Gate)"]
    VG --> CAS["bellhop-ai land<br/>(3-arg git update-ref CAS + cleanup)"]
```

### Why Bellhop
- **Never trust *"All tests pass!"* blindly:** `bellhop-ai verify` runs the project's test command directly on the host (`pytest`, `vitest`, `jest`, `go test`, `cargo nextest`, `cargo test`) with out-of-repo proof capture and separates **Tier-1 Hard Blocks** (exit code `2`) from non-blocking **Tier-2 Advisories**.
- **Stop becoming a "meat proxy":** Instead of printing `"SAFE TO MERGE"`, passing checks emit *"Checks passed — review diff (business logic & security unverified)"*, highlight concrete `Human Review Focus` cues, and list what was **Not checked**.
- **Survive session resets under `<2 KB`:** `bellhop-ai handoff` writes `.bellhop/HANDOFF.md` (`<= 2048` bytes) from real Git state, keeping `HEAD` SHA, test status, pinned `Do-Not` constraints, and next atomic step intact, while `digest` and `check-claims` keep `WORK_LOG.md` anchored to real files and commits.
- **Guard against untrusted repos & invisible prompt injection:** Repo-defined test commands stay blocked until explicitly approved in `~/.config/bellhop-ai/approvals.toml` (`SHA-256`), and `doctor` / `verify` scan `AGENTS.md`, `CLAUDE.md`, `SKILL.md`, and `.cursor/rules/*` for zero-width, bidi, and Unicode Tag characters.

---

## Quick Start (`v0.3.0` from Source)

### Prerequisites
- **Git** (`2.20+`)
- **Rust toolchain** (`1.89+`, `cargo` / `rustc`)

### Build, Install, & Self-Test
```powershell
cargo install --path crates/bellhop-cli
bellhop-ai selftest
```

Example `bellhop-ai selftest` output:
```text
Selftest: PASS
  [OK] init_config: Created minimal .bellhop.toml respecting AGENTS.md
  [OK] workspace_trust: Failed closed before approval and succeeded after SHA-256 approval
  [OK] verify_clean: Clean commit status: Passed
  [OK] verify_blocks_cheats: Blocked cheat commit with 3 Tier-1 rule(s)
  [OK] handoff_and_claims: Handoff 389 bytes; verified 2 claims
```

### Core `v0.1` + `v0.2` Commands

```powershell
# 1. Initialize minimal .bellhop.toml (auto-detects .venv/Scripts/python.exe, Cargo, Go, npm)
bellhop-ai init

# 2. Approve the repo test command in Workspace Trust (~/.config/bellhop-ai/approvals.toml)
bellhop-ai trust approve --from-config

# 3. Pre-flight check or repo-grounded starter prompts for novices
bellhop-ai preflight --suggest
bellhop-ai preflight --prompt "fix login timeout" --write-spec

# 4. Run the Two-Tier Truth Gate (or fork-safe CI mode with SARIF output)
bellhop-ai verify
bellhop-ai verify --ci --base origin/main --sarif .bellhop/verify.sarif

# 5. Generate <2 KB session handoff, update WORK_LOG.md, and verify doc claims
bellhop-ai handoff --verify --next "Review diff and commit"
bellhop-ai digest --title "Fix timeout" --summary "Handled socket deadline cleanly."
bellhop-ai check-claims WORK_LOG.md

# 6. Audit env/API-key leaks, .env tracking, and invisible Unicode in rules files
bellhop-ai doctor --selftest

# 7. (v0.2) Detect installed CLIs/local LLMs, inspect resolved roles, delegate, blind-review, & land
bellhop-ai setup
bellhop-ai providers
bellhop-ai roles --resolved
bellhop-ai delegate t01 --prompt "Implement X" --role builder --scope worktree-write
bellhop-ai delegate t01 --from-branch bellhop/t01 --prompt "Fix review feedback" --scope worktree-write
bellhop-ai review "<worktree-path>" --base main --builder-provider agy
bellhop-ai land t01 --target main --delete-branch
```

### `v0.3.0` Commands (Hooks, MCP, Loadout, Perks, Scoreboard, & FPR)

```powershell
# Install compiled native hooks (PreToolUse, Stop, PreCompact, SessionStart) for Claude/Codex/Agy
bellhop-ai install-hooks --harness claude --scope project

# Verify in a fresh detached worktree (ignores local untracked .env)
bellhop-ai verify --clean

# <=2 KB cross-family Meta-Advisor and snoozable doctor waste warnings (W01-W07)
bellhop-ai advise --question "What is the riskiest gap in our current diff?" --dry-run
bellhop-ai doctor --snooze W03_INSTRUCTION_BLOAT

# Ultra-thin 3-tool stdio MCP server (reserved for shell-less GUI hosts)
bellhop-ai mcp

# Trust-safe per-project [roles] ordering (supports .bellhop/local.toml stealth overlay)
bellhop-ai roles --repo . --resolved

# Managed-copy Loadout Manager (~/.bellhop/library/{skills,specs,mcps}/)
bellhop-ai loadout add skills focus-skill path/to/skill
bellhop-ai loadout enable skills focus-skill
bellhop-ai loadout status
bellhop-ai loadout disable skills focus-skill

# Dated offline subscription perks & capabilities advisor (local-execution vs cloud-execution)
bellhop-ai perks --init

# Local "With vs. Without Bellhop" scoreboard & per-model/harness drift (telemetry=OFF)
bellhop-ai stats --by-model

# Preview a scrubbed, zero-code/zero-path feedback packet (or log a false-positive override)
bellhop-ai feedback --note "Optional context"
bellhop-ai feedback --fp --rule-id test_forced_exit_zero

# 0-token Tier-1 FPR replay across clean Git commits (target: k=0 over N>=3,500 => <=0.1% FPR)
bellhop-ai fpr-check . --limit 3500
```

### Tier-1 FPR Certification (`v0.3.0`)

`bellhop-ai fpr-check` replayed deterministic Tier-1 Truth Gate checks at **0 LLM tokens** across clean Git commits:

| Metric | Value |
|---|---|
| Repositories scanned | `2` |
| Clean commits checked ($N$) | `3,500` |
| False positives ($k$) | `0` |
| Observed FPR ($k/N$) | `0.0000%` |
| 95% Clopper-Pearson upper bound | `0.0856%` (`<= 0.1%` target met) |

### Where Does Memory Live?

```mermaid
flowchart LR
    R["AGENTS.md / CLAUDE.md<br/>Permanent Rules (<200 lines)"] --> S["Every AI Session"]
    H[".bellhop/HANDOFF.md<br/>Right-Now Pointer (<=2 KB)"] --> S
    B["docs/DECISIONS.md / GitHub Issues<br/>Optional Backlog & Why"] -. "Read when needed" .-> S
```

| File / Location | Role | Lifetime |
|---|---|---|
| **`AGENTS.md`** (or `CLAUDE.md` / `GEMINI.md`) | Permanent, concise repo rules & test workflow | Long-lived (committed) |
| **`.bellhop/HANDOFF.md`** | `<2 KB` right-now pointer (`HEAD`, test status, pinned `Do-Not` rules, `--next` step) | Per-session reset (gitignored) |
| **`docs/DECISIONS.md`** / **Issues** (plus `WORK_LOG.md`) | Optional backlog, architectural rationale, and SHA-anchored work log | Durable project history |

- **Stealth / OSS mode (`.bellhop/local.toml`):** Local-only overrides (`test_command`, `[roles]`, muted advisories) that stay untracked in upstream team/OSS PRs.

---

## Two-Tier Truth Gate Overview

| Tier | Behavior | Examples |
|---|---|---|
| **Tier-1 Hard Blocks** | Exits `2`; blocks landing | Missing/mismatched commit SHA, diff-claim mismatch, dirty worktree outside scratch, protected-path edits (`**/AGENTS.md`, `.agents/rules/**`, `.agents/skills/**`, `.bellhop.toml`, `.env*`), invisible Unicode/bidi/tag chars in rules, `conftest.py` outcome rewriting, `sitecustomize.py`/`.pth`, `sys.exit(0)` in tests, `PYTEST_CURRENT_TEST` in `src/`, banned flags (`--passWithNoTests`, `-k`, `|| true`), zero tests collected (`pytest` exit 5), untrusted commands, `git_attribution = "forbid"` violations |
| **Tier-2 Advisories** | Non-blocking alone; surfaced for human review (mutable via `muted_advisories`) | Added `skip`/`xfail`/`.only`/`#[ignore]`, `assert True`, broad `except: pass`, `# noqa`/`@ts-ignore`/`#[allow(...)]`, assertion-count drops, unrequested `*SUMMARY*.md`/`*REPORT*.md`, HTML comments in rules files |

- **Human-Only Escape Hatch:** `--unverified --reason "..."` works **only** on an interactive TTY (strictly disabled in `--ci` and non-TTY agent shells) and writes a permanent `UNVERIFIED` entry to `.bellhop/unverified-audit.jsonl`.

---

## Explicit Limitations

- **Not an OS kernel sandbox:** Git/worktree checks do not isolate `$HOME` or network access; run untrusted stranger repositories inside a container or VM.
- **Not a semantic correctness oracle:** Passing tests never verify business logic or security design—human diff review remains essential.
- **Current scope:** `v0.3.0` Phases 3A–3D (including `history.jsonl` / `stats`, scrubbed `feedback`, 0-token `fpr-check`, `eval/` benchmark scaffolds, and `#22` no-git/beginner UX) and the 0-token 3,500-commit 0-FP Tier-1 FPR certification (`0.0856%` 95% Clopper-Pearson upper bound `<= 0.1%`) are complete; paid `Harbor`/`ImpossibleBench` ablations and the native Desktop App (`v1.0`/`v2.0`) remain staged next.

---

## Repository Layout

| Folder | Contents |
|---|---|
| `crates/bellhop-core/` | Pure-Rust core library (`git`, `config`, `global_config`, `trust`, `firewall`, `worktree`, `providers`, `review`, `process`, `unicode`, `test_normalizer`, `verify`, `preflight`, `handoff`, `doctor`, `hooks`, `advise`, `waste`, `loadout`, `perks`, `scoreboard`) |
| `crates/bellhop-cli/` | Thin `bellhop-ai` CLI binary and end-to-end integration tests |
| `eval/` | Python 3.12+ benchmark harness (`run_fpr_corpus.py`, `run_paired_ablation.py`) kept strictly separate from Rust runtime |
| `docs/` | Locked decisions ([`DECISIONS.md`](docs/DECISIONS.md)), research syntheses ([`RESEARCH_SYNTHESIS.md`](docs/RESEARCH_SYNTHESIS.md), [`V03_RESEARCH_SYNTHESIS.md`](docs/V03_RESEARCH_SYNTHESIS.md)), and staged blueprint ([`BLUEPRINT.md`](docs/BLUEPRINT.md)) |
| `queue/`, `discovery/`, `templates/` | Legacy v0 Windows PowerShell scripts and starter templates (reference during migration) |
| `tests/` | Legacy PowerShell kit and repo hygiene suite (`tests/test_kit.py`) |

## License

MIT — see [`LICENSE`](LICENSE).
