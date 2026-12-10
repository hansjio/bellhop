# Bellhop Architecture Decisions & Living Log

> **Purpose:** Single human-readable source of truth capturing all locked decisions, rejected alternatives, explicit non-goals, and open questions—cross-referenced to [RESEARCH_SYNTHESIS.md](RESEARCH_SYNTHESIS.md) and [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) so decisions never remain trapped in chat history.
> **Last updated:** 2026-12-10

---

## 1. Locked Product & Architecture Decisions

### D1. Product & Repo Name: **Bellhop** (Install Package & CLI Binary: `bellhop-ai`)
- **Decision:** The product, app, Desktop UI, and GitHub repository name are strictly **Bellhop** (without `-ai` in branding or titles), while using **`bellhop-ai`** solely as the installable package identifier (`crates.io` / `PyPI` / `npm` / installer) and `$PATH` CLI binary (`bellhop-ai`).
- **Why:** Having multiple GitHub repos share a short memorable name (`bellhop`) is normal and fine, whereas installable package registries and `$PATH` must not collide: live HTTP checks (2026-12-08) returned `404` for `bellhop-ai` across `crates.io`, `PyPI`, and `npm`, whereas bare `bellhop` is occupied on PyPI/crates.io and PyPI's `bellhop-py` + Acoustic Toolbox already install `bellhop` on `$PATH` (`bh` is also taken on PyPI).

### D2. Core Language & Crate Architecture: Pure-Rust `bellhop-core` + `bellhop-cli`
- **Decision:** Build `v0.1` as a two-crate **synchronous pure-Rust workspace** (`bellhop-core` library + thin `bellhop-cli` binary, zero mandatory C/C++ deps on default features), keeping Python 3.12+ strictly inside `eval/` for `Harbor` / `ImpossibleBench`.
- **Why:**
  - Single static binary (<10 ms startup) clears synchronous hook budgets and avoids `VIRTUAL_ENV` leakage or `3.10` EOL.
  - Zero-C default build (native `git` CLI runner with `dunce::canonicalize` + `LC_ALL=C` + `-c gc.auto=0` rather than `git2`/`libgit2` or C `tree-sitter` grammars; `quick-xml >= 0.42` + `serde_json`; `process-wrap`/`windows-sys`; `oxc_parser` behind optional/pure-Rust trait; `msvc-crt-static = true` on Windows releases via `cargo-dist`).
  - `bellhop-core` links directly in-process into `v2.0`'s Desktop App with zero rewrites.
- **Rejected Alternatives:** Python-only core; Go (cannot link in-process into Tauri/pure-Rust desktop UI); `git2`/C `tree-sitter` on default features (Windows MSVC C-build breakage).

### D3. Integration Shape: CLI-First + Native Hooks + Minimal Skill + Optional 3-Tool MCP
- **Decision:** Make the **`bellhop-ai` Rust CLI** the sole authoritative policy, billing, worktree, and verification engine. Pair it with:
  1. **Native harness hooks** (`PreToolUse`, `Stop`, `PreCompact`, `BeforeTool`) for zero-command automatic enforcement where supported.
  2. **Minimal `<40`-line `SKILL.md`** for lightweight discovery without bloating context.
  3. **Optional ultra-thin 3-tool `stdio` MCP (`delegate`, `verify`, `handoff`)** reserved strictly for shell-less hosts (e.g., Claude Desktop Chat tab).
- **Rejected Alternatives:** Heavy MCP-first server (bloats tool schemas, hits tool caps, risks MCP recursion); verbose `AGENTS.md` repo tours (>20% inference cost overhead).

### D4. Staged Release Roadmap (`v0.1` -> `v2.0`) — Truth Gate + Handoff First
- **`v0.1` — Standalone Truth Gate, Pre-Flight Gap Check, & Dual-Track Handoff:**
  - `bellhop-ai verify` (Two-Tier Gate: **Tier-1 Hard Blocks** vs. **Tier-2 Advisory Warnings**, polyglot outcome normalization), Workspace Trust (`~/.config/bellhop-ai/approvals.toml` SHA-256 command approval), human-TTY-only `--unverified --reason ...` escape hatch, and fork-safe `verify --ci`.
  - Pre-Flight Gap Check (catches missing acceptance checks / risky scope with 1–3 crisp questions before coding starts, plus zero-token repo-grounded starter prompt suggestions for novices via `preflight`/`handoff`).
  - Dual documentation: `<2 KB` AI `.bellhop/HANDOFF.md` + orderly plain-English Human Digest (`WORK_LOG.md` / anchored ADRs checked via `check_claims`).
  - `bellhop-ai doctor` (billing/API-key leak audit, invisible-Unicode rules scanner) + 1-command `selftest` proving Bellhop works locally.
  - Baseline adversarial cheat-test regression suite.
- **`v0.2` — Controlled Cross-Bucket Delegation, Billing/MCP Firewall, & Safe Landing:**
  - **User-configurable role assignment:** Users explicitly assign which provider/model/effort handles **Lead / Architect**, **Builder**, **Fast Helper**, **Blind Reviewer**, and **Rescue** (defaults avoid same-provider `claude -p` due to reported ~1.8x quota drain).
  - **Billing & MCP Firewall:** Separate `auth_route` (`subscription | local | api`) and `billing_mode` (`included_only | account_credits | metered_api`); minimal allowlist worker env; strip `*_API_KEY`/WIF vars from subscription buckets; never copy `.env`; live MCP-canary isolation tests; explicit `"unknown"` quota reporting; cooldown + WIP commit on quota hits; over-refusal detection with user-controlled cross-provider switching.
  - **Isolated Worktrees & Landing:** Short Windows worktree roots (`<= 240` path guard), `-c gc.auto=0 -c maintenance.auto=false`, Win32 Job Objects / POSIX `killpg`, Tier-1 adapters (`claude`, `codex`, `agy`, local `oMLX`/`Ollama`/`LM Studio`), and atomic `bellhop-ai land` (3-arg `git update-ref` CAS + mandatory re-verify after rebase).
- **`v0.3` — Hooks, Thin MCP, Scoreboard, Perks Advisor, & Empirical Harbor Benchmarks:**
  - Native hooks + optional 3-tool MCP + local allowlist-only `history.jsonl` / `stats` (showing honest *"With vs. Without Bellhop AI"* metrics: blocked cheats/bugs, offloaded turns, reset chats saved) + `bellhop-ai feedback` (scrubbed local friction log) + `Harbor` paired ablations.
  - **Opt-In-Only Telemetry & Verified Auto-Updates (`v0.3+` / `v1.0+`):** Telemetry/crash/rule-friction sharing defaults strictly to **OFF** and requires explicit user opt-in (allowlist-only anonymized counts/rule IDs, never source code, paths, secrets, or prompts). Updates use signed/checksum-verified releases (`cargo-dist` + GitHub Attestations) via explicit `bellhop-ai update` or opt-in version checks without silently mutating repo `.bellhop.toml`.
  - **Subscription Perks & Harness Capabilities Advisor (`v0.3+`, opt-in):** Lightweight dated catalog (`last_verified` + official plan doc links) mapping user-declared plans (e.g., Google AI Pro -> Gemini Web Deep Research / `agy` / Colab; ChatGPT Plus -> Web Deep Research / Codex; Claude -> Max API credits / Desktop; local LLMs) **plus scanning the user's already-installed harness tools, skills, MCP servers, extensions, and slash commands** (`/plan`, `/compact`, `/schedule`, etc.) to gentle, 0-token situational nudges (*"Consider Web Deep Research or `/plan` before deciding"*, *"You already have X skill/MCP installed"*). Opt-in refresh only (`never` silent background scraping; clearly marks unverified/stale dates).
- **`v1.0` — Contract Freeze & 3-OS Certification.**
- **`v2.0` — Native Desktop App (Explicitly NO Browser Tab):**
  - Must be a **native Desktop App** (`Iced` or `Tauri v2` — pending Part 3 verdict), never requiring users to open a browser URL.
  - Beginner-friendly **Zero-TOML 3-Preset Setup** (*Private/Safe*, *Balanced*, *Power*), official CLI/app sign-in flows (never OAuth token extraction), Workspace Trust modal, Billing-Route badges, Live Activity/Cooldown monitor, Anti-Automation-Bias Diff Review Cards (*"Checks passed — review diff"*, collapsed worker narrative, "Not checked" box), and 1-click `<2 KB` handoff.

### D5. Anti-Echo-Chamber, Refusal, & Git Attribution Policies
- **Blind Cross-Family Review:** Strip worker narratives/reports before second review (`MARCH` information-asymmetry principle); pass only task spec, raw `git diff`, and raw host-run test output with an adversarial bug-hunting prompt. Never average away reviewer disagreements. Ground task briefs and docs against real symbols via `check_claims`.
- **Two-Tier Gate Calibration:** Hard-block only deterministic tampering (`<= 0.1%` FPR target); surface stylistic/refactor heuristics (`skip` with reason, assertion ratios, broad `except`) as advisories. Never print `"SAFE TO MERGE"`. Surface 1–2 pointed human review questions based on changed surfaces (anti-"meat-proxy" human judgment cues) alongside collapsed worker narratives.
- **Provider Refusals:** Surface refusals cleanly and allow user-controlled provider switching or user-clarified benign context. **Explicitly forbidden:** Automated guardrail-evasion prompt-splitting.
- **Configurable Git Attribution (`git_attribution`):** Per-repo setting supporting `off` (default clean commits), `forbid` (hard-blocks `Co-Authored-By`/`Generated with`), `trailer` (`Assisted-By:` via `git interpret-trailers`), or `co-author` (`Co-Authored-By:`).

### D6. Explicit Day-One Non-Goals & Limitations
- Not an OS kernel sandbox (Git worktrees isolate branches, not `$HOME`/network; untrusted repos require containers/VMs).
- Not a semantic correctness oracle (green checks never replace human diff review).
- Never fabricates undocumented subscription quotas (`"unknown"` stays `"unknown"`).
- Never extracts OAuth tokens, proxies accounts, or rotates multi-account pools.
- Never embeds a code editor or competing chat composer.
- Never silently phones home with cloud telemetry.

### D7. Engineering, Stopping-Point, & Anti-Scope-Creep Rules
- Proactively run `search_web` and draft Deep Research prompts before building unfamiliar capabilities, security boundaries, errors, or shifting CLI specs.
- Keep `README.md` strictly aligned with what is actually implemented and tested; dogfood privately -> small dev alpha -> public launch only after real Harbor/FPR evidence.
- **Anti-Scope-Creep & Stopping-Point Gate:**
  1. New feature ideas go into [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) under *"Parking Lot"*—never implemented mid-milestone unless fixing a blocking defect or tiny (`<= 25` LOC) deterministic safeguard.
  2. Never bump a SemVer milestone (`v0.2.0`, `v0.3.0`, etc.) or start the next milestone until: (a) 3-OS CI (`windows`, `ubuntu`, `macos`) passes, (b) real external tools (not only mocks) pass end-to-end, and (c) human dogfooding validates an external repository.

### D8. Evidence Half-Life & Anti-Staleness Principle
- **Separate timeless invariants from fast-decaying model heuristics:**
  - *Timeless / slow-changing:* Deterministic safety & workflow primitives (isolated worktrees, SHA-256 Workspace Trust, host-run tests, `<2 KB` deterministic handoffs, cross-family structural separation).
  - *Time-sensitive / fast-decaying:* Prompt-sensitivity findings (e.g., older-generation framing/proficiency degradation), context-file bloat thresholds, per-role `(model, effort)` recommendations, CLI hook schemas, and subscription perk tables (`perks.toml`).
- **Anti-staleness rule:** Stamp every time-sensitive assumption with `verified_date`, keep opinionated heuristics toggleable/overridable in config rather than hardcoded forever, and continuously re-validate assumptions against live empirical runs (`v0.3` local `history.jsonl` and `Harbor` ablations) instead of treating past studies or user reports as permanent truth.

---

## 2. Next Actions & Deferred Research

1. **Immediate Next Steps (`v0.1` -> `v0.2`):**
   - `v0.1` core Rust workspace (`bellhop-core` + `bellhop-cli`: `init`, `trust`, `verify`, `preflight`, `handoff`, `digest`/`check-claims`, `doctor`/`selftest`) is built and tested on `feat/phase1-core`.
   - Reserve `bellhop-ai` / `bellhop-ai-core` on `crates.io` / `PyPI` / `npm` prior to public launch (keeping the GitHub repository named `bellhop`).
2. **Deferred to Future Research Round (before `v0.3`/`v2.0`):**
   - Anti-"meat-proxy" & novice-aligned prompt UX patterns (how diff review focus cues and grounded starter prompts reduce automation bias).
   - Low-maintenance catalog design (`perks.toml` / `models.dev`-style registry) and non-annoying situational nudge UX for non-CLI subscription perks (Web Deep Research, Google Colab, NotebookLM, Flow/image gen, monthly AI Studio/API credits).
   - Final `v2.0` Desktop UI validation spike (`Tauri v2` Linux WebKitGTK vs `GPUI`+`gpui-kit` / `Iced 0.14+` accessibility & diff rendering) before building `v2.0` screens.
   - Offline classical ML routing / Tier-2 risk-ranking calibration using `eval/` `Harbor` logs (strictly after simple deterministic rules + `Harbor` baseline data exist).
