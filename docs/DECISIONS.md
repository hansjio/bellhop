# Bellhop Architecture Decisions & Living Log

> **Purpose:** Single human-readable source of truth capturing all locked decisions, rejected alternatives, explicit non-goals, and open questions—cross-referenced to [RESEARCH_SYNTHESIS.md](RESEARCH_SYNTHESIS.md) and [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) so decisions never remain trapped in chat history.
> **Last updated:** 2026-12-16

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
- **Opt-In Sidecar Boundary (2026-12-13):** Keep `bellhop-core`, `bellhop-cli`, native hooks, and the GitHub Action strictly pure Rust with zero ML runtimes or weights in the default CLI binary. Allow ML/NLI or semantic comment-hallucination checks only as opt-in external sidecars, `bellhop-ai advise`, or `eval/` harnesses communicating over versioned JSON (`verify --json` v1).
- **Rejected Alternatives:** Python-only core; Go (cannot link in-process into Tauri/pure-Rust desktop UI); `git2`/C `tree-sitter` on default features (Windows MSVC C-build breakage); ML weights in the default CLI binary.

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
- **Semantic / Sidecar Boundary (2026-12-13):** `bellhop-ai verify` stays 0-token and deterministic; anti-sycophancy hard rules are explicitly rejected. Semantic comment/doc-vs-code hallucination checks stay opt-in advisory sidecars or `advise` packets over versioned JSON, never Tier-1 hard blocks.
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

### D10. Public Launch Parked After Bot-PR Yield Pilot (2026-12-16)
- **Decision:** Park public launch, public GitHub Action distribution, and `v0.4.0`/`v1` release tags; keep Bellhop strictly as a personal local sidecar (`bellhop-ai 0.4.0` installed locally). Leave open Issues `#65` and `#66` parked.
- **Why:** Across `5,100` committed OSS commits (`3,500` established + `1,600` AI-assisted) and a `328`-PR (`1,278` counted commits; `27` Codex PRs inferred via `head:codex/`, initial `--limit len(pr_shas)` replay before explicit per-SHA hardening) coding-agent yield pilot (`eval/run_bot_pr_yield.py` across merged and closed-unmerged Copilot, Devin, and Codex PRs), Bellhop found **`0` confirmed real test-cheating commits** (`1 / 328` raw hit in `caiotheodoro/cyclegraph#50` was an intentional `LieStr` test fixture). That falls below the pre-registered `< 1.0%` **PARK** threshold (`GO` required `>= 10` confirmed TPs across `>= 2.0%` of PRs).
- **If ever revisited:** Live registry checks (`2026-12-16`) confirmed `bellhop-gate` is free across `crates.io`, `PyPI`, `npm`, and `Homebrew` as a clean non-AI package/CLI name.

### D9. `v0.3.0` Architecture & Cut Line (Synthesized 2026-12-10)
- Consolidated from [V03_RESEARCH_SYNTHESIS.md](V03_RESEARCH_SYNTHESIS.md); all 7 choices below are locked for `v0.3.0`:
  1. **Pure-Rust CLI + Library Cut Line:** Keep `v0.3.0` strictly pure-Rust CLI (`bellhop-ai`) + library (`bellhop-core`) with zero native GUI dependencies. Defer native Desktop UI to `v1.0`/`v2.0` (`GPUI 0.3.0` + `gpui-kit` primary target, `Iced 0.14+` fallback, `Tauri v2` rejected; optional zero-dep `127.0.0.1` `bellhop-ai ui` HTML bridge only if visual buttons are needed before `v1.0`).
  2. **Single Compiled Rust Hook Dispatcher:** Implement `bellhop-ai hook <claude|codex|agy> <event>` + `bellhop-ai install-hooks` using one compiled binary (zero shell scripts) with version-gated per-harness adapters—never aliasing event names across harnesses. `agy` hooks always exit `0` wrapped in `catch_unwind`; Codex `Stop` emits strictly `{"decision":"block","reason":...}` without unknown fields (`#[serde(deny_unknown_fields)]`). Enforce recursion protection via `.bellhop/worker.lock` + `BELLHOP_DEPTH=1`, `<2 KB` `HANDOFF.md` snapshots, dirty-diff hash filtering on `Stop`, and disk-backed `.bellhop/stop_guard.json` capping consecutive `Stop` blocks at **2** per `(session_id, diff_hash)`.
  3. **Ultra-Thin 3-Tool `stdio` MCP (`delegate`, `verify`, `handoff`):** Built on `rmcp v3.12` with `default-features = false` (excluding `chrono` to avoid `RUSTSEC-2026-0543`), strictly for shell-less GUI hosts (never registered inside CLI harnesses), `<= 428` tokens bare, `additionalProperties: false`, stderr-only logging, and 4-layer recursion blocking.
  4. **Explicit `(model, effort)` Isolation, `<2 KB` Meta-Advisor, & `W01`–`W07` Waste Warnings:** Strip sticky effort env vars (`CLAUDE_CODE_EFFORT_LEVEL`/`CLAUDE_EFFORT`), disable `fastMode`/`advisorModel`, replace deprecated Codex `-c model_reasoning_effort` with a Bellhop-managed ephemeral `CODEX_HOME`, close stdin (`Stdio::null()`) on `agy -p`, keep deterministic commands at `0` tokens while scoping optional `bellhop-ai advise` to `<= 2 KB` structured packets, and surface 7 snoozable waste warnings (`W01`–`W07`) in `doctor`.
  5. **Trust-Safe Per-Project `.bellhop.toml` `[roles]`:** Strictly `#[serde(deny_unknown_fields)]`, allowing repos to reorder **only** symbolic profile IDs defined in user-global `providers.toml` (with `allow_repo_selection = false` default for metered `api` profiles; rejecting `command`/`args`/`env`/`base_url`/`hooks` keys at parse time).
  6. **Managed-Copy Loadouts & Dated `perks.toml`:** Store SHA-256-verified packages in `~/.bellhop/library/{skills,specs,mcps}/`; materialize managed copies (never Windows symlinks) tracked in `.bellhop/loadout.lock` and hidden via `.git/info/exclude`; maintain offline dated `perks.toml` (`verified_date`, `[stale >90d]`, `documented | detected | entitled | available-now`, distinguishing `local-execution` vs `cloud-execution`).
  7. **0-Token 3,500-Commit Tier-1 FPR Certification (`<= 0.1%`), Paired Ablations, & Local Scoreboard:** Certify `bellhop-ai verify` across $N \ge 3,500$ clean commits at 0 LLM tokens ($k = 0 \implies \text{FPR} \le 0.086\%$ at 95% one-sided Clopper-Pearson confidence), run 4-arm paired ablations (`Harbor`, `ImpossibleBench`, `SWE-Refactor`), and record local `0600` `history.jsonl` + `stats` + scrubbed `bellhop-ai feedback --out` (telemetry strictly `OFF` by default).

---

## 2. Next Actions & Deferred Research

1. **Shipped (`v0.1.0` & `v0.2.0`):**
   - `v0.1` core (`init`, `trust`, `verify`, `preflight`, `handoff`, `digest`/`check-claims`, `doctor`/`selftest`) and `v0.2.0` (tagged `v0.2.0` on `main`: cross-bucket delegation, billing/MCP firewall, short-path worktrees, blind cross-family `review`, atomic CAS `land`) are shipped.
   - Reserve `bellhop-ai` / `bellhop-ai-core` on `crates.io` / `PyPI` / `npm` prior to public launch (keeping the GitHub repository named `bellhop`).
2. **Shipped (`v0.3.0` & `v0.3.1`):**
   - **Phase 3A–3D (`v0.3.0`):** Single compiled native Rust hook dispatcher (`bellhop-ai hook <claude|codex|agy> <event>` + `install-hooks`), ultra-thin 3-tool `stdio` MCP (`rmcp v3.12+`), explicit `(model, effort)` isolation, `verify --clean` (`#15`, `#19`), `<= 2 KB` cross-family `advise` (`#21`), `W01`–`W07` waste warnings, trust-safe `.bellhop.toml` `[roles]` + `.bellhop/local.toml`, managed-copy Loadout Manager, dated `perks.toml`, local `0600` `history.jsonl` + `stats` + scrubbed `feedback`, 0-token `fpr-check` (`N = 3,500`, `k = 0`, `0.0856%` 95% Clopper-Pearson upper bound), and `eval/` harness.
   - **`v0.3.1`:** `init --stealth`, worktree sandbox access to git common-dir/venvs/`node_modules/.bin`, 3-OS prebuilt-binary release workflow, and legacy v0 PowerShell kit retirement.
3. **Active Milestone (`v0.4.0`):**
   - **Shipped (Ranks 1–6):** Zero-config `verify --rules-only` (`#58`), reusable GitHub Action (`action.yml` / `hansjio/bellhop@v1`) + 5-target prebuilt release binaries + SARIF 2.1.0 (`#69`), versioned `verify --json` v1 + Draft 2020-12 JSON Schema (`schemas/verify-report.v1.schema.json` + `verify --schema`) + `bellhop-ai explain` (`#71`), Rank 4 (`bellhop-ai catch-rate` Wilson CI benchmarks + repo-level Clopper-Pearson bound + 10-repo `eval/` corpus, `#74`), Rank 5 (JS/TS `oxc_parser` + Go cheat rules + Git `pre-commit` hook, `#76`), live 10-repo OSS FPR certification (**0/3,500** FPs, `0.0856%` 95% Clopper-Pearson upper bound, `#78`/`#79`), and Rank 6 (declarative `[[custom_rules]]` in `.bellhop.toml`, base-branch-only in `--ci`, `#80`). (Hold GitHub Marketplace listing until external repo dogfooding completes.)
4. **Deferred to `v1.0` / `v2.0`:**
   - Native Desktop App in pure Rust (`GPUI 0.3.0` + `gpui-kit` primary target, `Iced 0.14+` fallback) once `v0.3` schemas stabilize.
   - Offline classical ML routing / Tier-2 risk-ranking calibration strictly after deterministic rules and real `Harbor` logs exist.
