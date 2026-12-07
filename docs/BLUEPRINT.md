# Bellhop Architecture & Phase 1 Blueprint

> **Status:** Phase 1 kickoff spec (migrating legacy v0 PowerShell scripts in `queue/` into a cross-platform Python CLI + MCP sidecar).

## 1. What Bellhop Is

Bellhop is **not** another AI IDE or chat wrapper replacing Claude, Codex, Antigravity, or Cursor.

It is an **MCP + CLI Sidecar ("Bucket-Stretcher & Fact-Checker")** that runs alongside whichever AI app you already use and provides two capabilities:

1. **Cross-Bucket Delegation (Use Every Subscription, API, and Local LLM Together):**  
   Keep your strongest frontier model focused strictly on architecture, planning, and final judgment. Delegate file reading, implementation, retries, and independent second opinions into **separate usage buckets** (`Codex`, `Claude`, `Gemini`/`Antigravity`, pay-per-token APIs, or local OpenAI-compatible LLMs such as `Ollama`, `LM Studio`, and `oMLX`) inside isolated Git worktrees. Also works with a **single subscription** by pairing internal faster/cheaper tiers with automated local checks.
2. **Zero-Token Deterministic Fact-Checker ("The Gate"):**  
   Never trust an AI worker claiming *"All tests pass!"* Local verification code (costing **0 AI tokens**) verifies real git commits, real test execution, new tests failing before the fix and passing after, protected-path safety, comment hygiene, and library-reuse checks before any edit can land.

## 2. How Bellhop Stays Different

- **Versus native Swarm / Subagents:** Native subagents still consume the same provider billing bucket, stop if that plan hits its cap, cannot cross vendors or local LLMs, and rely on soft prompt text instead of enforced merge gates.
- **Versus single-endpoint API delegators:** Bellhop is built to coordinate *multiple already-paid consumer subscriptions plus optional APIs and local LLMs*, enforce cross-family review, and run full claim/commit/diff verification rather than trusting a single exit code.
- **Versus IDE wrappers (`t3code`, `OpenHarness`, `claude-squad`):** Bellhop augments your existing harness over **MCP + CLI** instead of forcing you to switch workspaces. Note: reuse patterns only from **MIT** projects; never copy **AGPL-3.0** code.

## 3. Two-Phase Architecture

### Phase 1 — Cross-Platform Core Engine (`Python 3.10+` CLI + `FastMCP` Server)
Replace the Windows-only mechanics currently in `queue/` (Windows COM launch in `queue/start_task.ps1`, `cmd /c` in `queue/review_task.ps1`, `powershell.exe` in `tests/test_kit.py`) with clean headless Python across Windows, macOS, and Linux:

1. **Worktree Manager:** Provisions isolated Git worktrees and task branches per run, leaving the user's active checkout untouched.
2. **Pluggable Provider Adapters (`subscriptions` + `APIs` + `local LLMs`):**
   - Subscription CLI adapters (`claude`, `codex`, `agy`, `gemini`, `kimi`, `opencode`, `hermes`) with explicit `read-only` vs `worktree-write` scopes and fallback ranking.
   - OpenAI-compatible local/API endpoints (`Ollama`, `LM Studio` `http://127.0.0.1:1234/v1`, `oMLX`, OpenRouter/provider API keys via env vars only—never stored in Git).
   - Unknown quota limits marked explicitly as `"unknown"` rather than guessed with noisy counters.
3. **Deterministic Gate (Zero-Token Verifier):**
   - Verifies reported commits exist, changed files match `git diff`, and tests actually executed (`COMMITS: 1234567` + `-SkipChecks` cannot silently pass as `clean` without explicit `UNVERIFIED` marking).
   - Verifies new tests fail on base commit and pass on head commit.
   - Checks added comments via Python AST diffing, protected paths, and unsourced research claims.
   - Injects a **Pre-Build Research Check** step so models check existing code, official docs, and permissive open-source packages before reinventing custom wheels.
4. **Rules & Skills Precedence (Zero Conflict):**
   - Project-specific `AGENTS.md` / `SKILL.md` / `.bellhop.toml` control domain rules and test commands (so Bellhop runs the repo's real environment and test runner).
   - Hard verification invariants cannot be silently bypassed by prompts or skills.
   - Technical users can customize routing, thresholds, and prompts directly in `~/.config/bellhop/config.toml` and `.bellhop.toml`.
5. **Versioned Downstream Adoption & Lesson Feedback Loop:**
   - Downstream repos pin Bellhop releases and keep project-specific rules inside `.bellhop.toml` (never editing core verifier files in downstream repos).
   - Opt-in local telemetry (`rounds.jsonl` + sanitized failure fixtures in `.bellhop/lessons/`) lets future Bellhop sessions turn real bugs into permanent regression tests.
6. **Falsifiability & Benchmark Suite:**
   - **Adversarial synthetic tests:** Deliberately deceptive dummy workers (skipped tests, fake SHAs, altered assertions, protected-file edits, comment bloat) must be rejected 100% of the time.
   - **Paired Ablation Benchmarks (`Harbor` on `SWE-bench` / `Terminal-Bench`):** Measure **Resolved %**, **False-Accept Rate**, **Frontier Tokens Used**, and **Cost per Resolved Task** under controlled A/B/C runs.

### Phase 2 — Optional Companion Desktop UI (`Rust + Tauri`, Later)
- Visual setup wizard for non-technical users (*"Which AI tools do you pay for?"*, *"Save Limit / Balanced / Max Care"* preset dial, local LLM toggle, green/red Safe-to-Keep diff cards).
- Built only after Phase 1's CLI and MCP server emit stable structured JSON events.

## 4. Phase 1 Build Order

1. Package layout (`pyproject.toml`, `src/bellhop/`, MIT license) keeping legacy v0 PowerShell reference tests passing until replaced/migrated.
2. Cross-platform Git worktree + subprocess runner (`init`, `run`, `watch`, `clean`).
3. Provider adapter contract (`claude`, `codex`, `agy`, `local/openai-compatible` + `read-only` / `worktree-write` scopes + config schema).
4. Deterministic verification gate (`gate`) + adversarial cheat-test suite.
5. `FastMCP` server exposing Bellhop tools natively to Claude, Codex, Antigravity, and other MCP clients.
6. `Harbor` paired-ablation benchmark runner & clean README documentation pass.
