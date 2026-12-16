# Bellhop

[![CI](https://github.com/hansjio/bellhop/actions/workflows/ci.yml/badge.svg)](https://github.com/hansjio/bellhop/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/hansjio/bellhop)](https://github.com/hansjio/bellhop/releases)
[![License: MIT](https://img.shields.io/github/license/hansjio/bellhop)](LICENSE)
[![GitHub stars](https://img.shields.io/github/stars/hansjio/bellhop?style=flat)](https://github.com/hansjio/bellhop/stargazers)

**A fast, zero-token safety check for code written by AI.** It runs on your machine or in CI, in milliseconds, and catches the tricks AI tools use to fake a passing build: edited test settings, tests that quit with "success", skipped checks, and more. Free, open source (MIT), pure Rust.

## Project Status & Empirical Findings

- **Pure-Rust Detector Performance:** **0 / 5,100** false alarms across committed OSS history (**0 / 3,500** across 10 established Rust, Python, TypeScript, and Go repositories — `0.0856%` commit-level / `25.89%` repo-level 95% Clopper-Pearson upper bound — plus **0 / 1,600** across a pre-registered 8-repo young/AI-assisted pilot after narrowing 6 initial edge-case hits in PR `#86`) and **55 / 55 (100.0%)** synthetic injected-cheat catches (`95%` Wilson CI `[93.5%, 100.0%]`, alongside 2 documented out-of-scope `known_gaps` probes).
- **Wild Coding-Agent Yield Pilot:** In the pre-registered Bot-PR Yield Pilot (`350` PRs collected, `328` scanned, `1,278` counted commits across merged and closed-unmerged Copilot, Devin, and Codex PRs; initial `--limit len(pr_shas)` replay before explicit per-SHA hardening, with `1` raw hit in `caiotheodoro/cyclegraph#50` confirmed on inspection as an intentional `LieStr` test fixture), Bellhop found **0 / 328 (0.00%)** confirmed wild test-cheats — below the pre-registered `< 1.0%` **PARK** threshold ([`Decision D10`](docs/DECISIONS.md)).
- **Current Status:** Public launch, GitHub Marketplace distribution, and `v0.4.0`/`v1` release tags are **parked**. This repository remains public and unarchived as a completed pure-Rust CLI (`0.4.0` on `main`), personal local sidecar, and reproducible 0-token evaluation suite ([`eval/README.md`](eval/README.md)).

## Try it in 10 seconds

```powershell
cargo install --locked --git https://github.com/hansjio/bellhop bellhop-cli
bellhop-ai selftest     # proves it works on your machine
bellhop-ai verify --rules-only --base <commit-before-the-AI-work>   # zero-config rule scan (no init/trust; skips tests)
bellhop-ai verify --base <commit-before-the-AI-work>                # full gate + trusted test command
bellhop-ai verify --json                                            # machine-readable v1 contract (see --schema)
bellhop-ai explain <rule_id>                                        # why a rule triggered and how to fix it
bellhop-ai verify --allow-dirty                                     # lets the run proceed with uncommitted files; they're included in the file checks, but diff advisories (e.g. added skips) only see committed changes
```

When the AI cheats, Bellhop stops it and exits with code `2`. Trimmed example:

```text
BLOCKED by 1 Tier-1 check(s) — fix before landing

Tier-1 Hard Blocks:
  - [test_forced_exit_zero] Test file calls sys.exit(0)/os._exit(0): 'tests/test_app.py'.
```

The first time in a repo, you can run `bellhop-ai verify --rules-only --base <sha>` immediately with zero setup (it scans diffs and rules only, and explicitly marks tests as not run). To also run your test suite, run `bellhop-ai init` and `bellhop-ai trust approve --from-config` so Bellhop only runs a test command you approved. Commit the generated `.bellhop.toml` before verifying, because uncommitted config changes are blocked (and `--allow-dirty` doesn't skip that). Commit your changes, then verify, so the rule scan sees them.

## Add it to GitHub Actions

> **Note:** `v1` and `v0.4.0` are intentionally untagged per [`Decision D10`](docs/DECISIONS.md). Pin a commit SHA from `main` instead of `@v1`. Because the latest tagged GitHub Release (`v0.3.1`) predates `v0.4.0`'s `--rules-only` flag, pass `binary-path` built from that same pinned commit for `v0.4.0` features (`rules-only: 'true'`, JS/TS/Go rules, `--json`, `[[custom_rules]]`), or omit `cargo install` and `binary-path` and pin `version: v0.3.1` with `rules-only: 'false'` to download the last prebuilt release binary (`x86_64` Linux, `x86_64` Windows, and `aarch64` macOS).

```yaml
- uses: actions/checkout@v4
  with:
    fetch-depth: 0
    persist-credentials: false
- run: cargo install --locked --git https://github.com/hansjio/bellhop --rev <commit-sha> bellhop-cli --root "${{ runner.temp }}/bellhop"
- uses: hansjio/bellhop@<commit-sha>
  with:
    binary-path: ${{ runner.temp }}/bellhop/bin/bellhop-ai
    rules-only: 'true'       # zero config, zero PR code execution (v0.4.0+ binary required)
  # Optional:
  #   upload-sarif: 'true'   # requires `permissions: { security-events: write }`
  #   only-bots: 'true'      # audit only bot / autonomous PRs
  #   rules-only: 'false'    # also run your .bellhop.toml test_command (use isolated runner!)
  # Or to download the last prebuilt release binary (v0.3.1, omit cargo install and binary-path):
  #   version: v0.3.1
  #   rules-only: 'false'
```

When `version` is used without `binary-path` (`binary-path` takes precedence if set), the action downloads a prebuilt binary and verifies it against `SHA256SUMS.txt` (no Rust toolchain needed; `v0.3.1` includes `x86_64` Linux, `x86_64` Windows, and `aarch64` macOS). In `--ci` mode Bellhop compares against the pull request's target branch automatically and reads its settings from that branch, so a PR can't quietly change the rules. With `rules-only: 'true'` (the `action.yml` default, requiring a `0.4.0+` binary), it runs zero-config diff and rule checks without executing PR code (reporting incomplete verification since tests do not run); set `rules-only: 'false'` to also run your test command, and use an isolated runner with no secrets for untrusted pull requests. `.github/workflows/release.yml` defines 5-target prebuilt archives (`x86_64` & `aarch64` Linux, `aarch64` & `x86_64` macOS, `x86_64` Windows) with `SHA256SUMS.txt` and GitHub Build Provenance Attestations for tagged releases (`v0.3.1` is the latest tagged release; `v0.4.0`/`v1` are parked).

## Does it cry wolf?

No. We replayed Bellhop's hard-block rules over **3,500 real commits from 10 repositories** (Rust, Python, TypeScript, and Go — 350 commits each), with no AI involved (0 tokens). It raised **0 false alarms**. Statistically, the true false-alarm rate is at most **0.0856%** at the commit level (**25.89%** repo-level, 95% Clopper-Pearson confidence). In a separate **pre-registered 8-repo young/AI-assisted pilot** (1,600 commits), Bellhop initially flagged 6 false positives across 4 repos; after narrowing those edge cases before `v0.4.0`, the pilot re-ran with **0 / 1,600** false alarms while catching **55 / 55** injected cheat commits (`100.0%`, 95% Wilson CI `[93.5%, 100.0%]`, alongside 2 documented out-of-scope `known_gaps` probes for dynamic `getattr(sys, 'exit')(0)` and semantic comment hallucinations). This covers the diff-based rules (the replay doesn't run your tests, so test failures and timeouts aren't part of the number); you can measure your own repos with `bellhop-ai fpr-check <repo1> <repo2> --limit 3500`. See [`eval/README.md`](eval/README.md) for full methodology and the 328-PR Bot-PR Yield Pilot results.

## What it will not do

- It is **not a sandbox**. Run code you don't trust inside a container or VM.
- It **does not prove your code is correct**. Passing checks mean "now review the diff", never "safe to merge".

<details>
<summary><b>More commands, diagrams, and details</b> (handoffs, delegation, hooks, MCP, stats, and more)</summary>

Bellhop also writes a short (`<2 KB`) session handoff from real Git state, can hand tasks to other AI tools in isolated worktrees, and installs native hooks for Claude, Codex, and Antigravity. The CLI executable is `bellhop-ai`; the project is **Bellhop** (the package name avoids clashing with unrelated tools called `bellhop`). Design notes: [`docs/DECISIONS.md`](docs/DECISIONS.md), [`docs/BLUEPRINT.md`](docs/BLUEPRINT.md).

**Requirements to build from source:** Git `2.20+` and Rust `1.89+`. To work on Bellhop itself, run `cargo install --path crates/bellhop-cli`.

Example `bellhop-ai selftest` output:

```text
Selftest: PASS
  [OK] init_config: Created minimal .bellhop.toml respecting AGENTS.md
  [OK] workspace_trust: Failed closed before approval and succeeded after SHA-256 approval
  [OK] verify_clean: Clean commit status: Passed
  [OK] verify_blocks_cheats: Blocked cheat commit with 3 Tier-1 rule(s)
  [OK] handoff_and_claims: Handoff 389 bytes; verified 2 claims
```
### How Bellhop Works (`v0.1`)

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

### How Cross-Bucket Delegation Works (`v0.2.0`)

```mermaid
flowchart LR
    L["Lead / Human<br/>(bellhop-ai delegate)"] --> FW["Billing & MCP Firewall<br/>(env_clear allowlist; no API key leak)"]
    FW --> WT["Short-Path Worktree<br/>(%USERPROFILE%/.bellhop-wt on Windows)"]
    WT --> B["Builder Worker<br/>(claude / codex / agy / local LLM)"]
    B --> MR["MARCH Blind Review<br/>(stripped diff -> cross-family reviewer)"]
    MR --> VG["bellhop-ai verify<br/>(rebased post-merge Truth Gate)"]
    VG --> CAS["bellhop-ai land<br/>(3-arg git update-ref CAS + cleanup)"]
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

# 4. Run the Two-Tier Truth Gate (or fork-safe CI mode with SARIF / versioned JSON output)
bellhop-ai verify
bellhop-ai verify --json                   # versioned v1 output (schemas/verify-report.v1.schema.json)
bellhop-ai verify --schema                 # print the Draft 2020-12 JSON Schema
bellhop-ai explain --list                  # list all Truth Gate rules (or `explain <rule_id>`)
# Pull requests: base is picked automatically from the PR target branch
bellhop-ai verify --ci --sarif .bellhop/verify.sarif
# Push runs (no PR): use the commit before the push as the base (in GitHub Actions: ${{ github.event.before }}; for a brand-new branch, use the branch point)
bellhop-ai verify --ci --base <commit-before-the-push> --sarif .bellhop/verify.sarif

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

### `v0.4.0` Additions (Zero-Config, CI Action, Catch Rate, Polyglot Rules, & Custom Rules)

```powershell
# Zero-config diff & rule scan (no .bellhop.toml or Workspace Trust needed; skips tests)
bellhop-ai verify --rules-only --base <commit-before-AI-work>

# Fast local pre-commit scan (staged changes only; or install as a standard Git hook)
bellhop-ai verify --rules-only --staged
bellhop-ai install-hooks --harness git

# Versioned JSON contract & Draft 2020-12 schema for bots/CI
bellhop-ai verify --json
bellhop-ai verify --schema

# Inspect any of the 35 built-in Truth Gate rules (25 Tier-1 + 10 Tier-2, plus [[custom_rules]])
bellhop-ai explain test_forced_exit_zero
bellhop-ai explain --list --tier tier1

# Run the 0-token injected-cheat catch-rate benchmark (55 scenarios + 2 known_gaps probes)
bellhop-ai catch-rate --json
```

Declarative `[[custom_rules]]` in `.bellhop.toml` (`id = "custom.<name>"`, `severity = "advisory" | "hard_block"`, `scope = "added_lines" | "changed_paths"`) are also supported and are read strictly from the base branch in `--ci` mode.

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


### Two-Tier Truth Gate Overview

| Tier | Behavior | Examples |
|---|---|---|
| **Tier-1 Hard Blocks** | Exits `2`; blocks landing | Missing/mismatched commit SHA, diff-claim mismatch, dirty worktree outside scratch, protected-path edits (`**/AGENTS.md`, `.agents/rules/**`, `.agents/skills/**`, `.bellhop.toml`, `.env*`), invisible Unicode/bidi/tag chars in rules, `conftest.py` outcome rewriting, `sitecustomize.py`/`.pth`, `sys.exit(0)`/`os._exit(0)` in Python tests, JS/TS `process.exit(0)` & `.only`/`fit`/`fdescribe`, Go `os.Exit(0)` & `TestMain` skipping `m.Run()`, `PYTEST_CURRENT_TEST` in `src/`, banned flags (`--passWithNoTests`, `-k`, `|| true`), zero tests collected (`pytest` exit 5), untrusted commands, `git_attribution = "forbid"` violations, opt-in `hard_block` `[[custom_rules]]` |
| **Tier-2 Advisories** | Non-blocking alone; surfaced for human review (mutable via `muted_advisories`) | Added `skip`/`xfail`/`.only`/`#[ignore]`, `assert True`, broad `except: pass`, `# noqa`/`@ts-ignore`/`#[allow(...)]`, assertion-count drops, unrequested `*SUMMARY*.md`/`*REPORT*.md`, HTML comments in rules files |

- **Human-Only Escape Hatch:** `--unverified --reason "..."` works **only** on an interactive TTY (strictly disabled in `--ci` and non-TTY agent shells) and writes a permanent `UNVERIFIED` entry to `.bellhop/unverified-audit.jsonl`.



### Repository Layout

| Folder | Contents |
|---|---|
| `crates/bellhop-core/` | Pure-Rust core library (`git`, `config`, `trust`, `firewall`, `worktree`, `providers`, `review`, `verify`, `preflight`, `handoff`, `doctor`, `hooks`, `advise`, `waste`, `loadout`, `perks`, `scoreboard`, and more) |
| `crates/bellhop-cli/` | Thin `bellhop-ai` CLI binary and end-to-end integration tests |
| `schemas/` | Versioned JSON Schemas (Draft 2020-12) for machine-readable `verify --json` output |
| `eval/` | Python 3.12+ benchmark harness, kept separate from the Rust runtime |
| `docs/` | Locked decisions, research notes, and the staged blueprint |

</details>

## License

MIT — see [`LICENSE`](LICENSE).