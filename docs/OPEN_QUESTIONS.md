# bellhop Open Questions & Discussion Log

> **Purpose:** Persistent founder inbox so questions, ideas, and recommended defaults from chat sessions are never lost when messages queue or chats reset. Review and edit your answers here anytime—or let the assistant proceed with the **Recommended Default** until you override it.
> **Last updated:** 2026-12-09

---

## 1. Open Questions Waiting for Your Input (Optional Overrides)

| ID | Question | Recommended Default (Active Unless You Override) | Status |
|---|---|---|---|
| **Q1** | Should we keep Rust files compact (~150–400 lines per file) before `v0.2` so humans and AI models only need small reads? | **Yes — split `verify.rs` and `test_normalizer.rs` into small submodules now.** | Done (`4054738`) |
| **Q2** | Should we publish a GitHub Release tag (`v0.1.0`) right now, or dogfood `v0.1` privately on `e:\bellhop` and a test repo first? | **Dogfood `v0.1` privately first**, then tag `v0.1.0` once you've tried the CLI yourself (`bellhop-ai selftest`, `preflight --suggest`, `verify`, `handoff`). | Approved default (dogfooding) |
| **Q3** | For **opt-in-only telemetry (`v0.3+`)** and **verified auto-updates (`v0.3+`/`v1.0+`)**, should telemetry stay `default = OFF` with allowlist-only anonymized rule counts (zero code/paths/secrets/prompts), and updates require checksum/signature verification? | **Yes (`default = OFF`, allowlist-only metrics, signed `cargo-dist` releases).** | Locked in `DECISIONS.md` |
| **Q4** | When should we run the next full **Deep Research** round? | **Wait until right before `v0.3`/`v2.0`** (covering Anti-"Meat-Proxy" UX, `perks.toml`, per-project skill/spec/MCP "Mod-Manager" loadouts & conflict detection, `Tauri v2` vs `GPUI`/`Iced`, and ML routing/relevance calibration after `Harbor` data exists). | Deferred to `v0.3`/`v2.0` |
| **Q5** | How would you like to kick off **`v0.2`** (cross-bucket delegation, billing/MCP firewall, short-path Windows worktrees, blind cross-family review, atomic `land`)? | Run `bellhop-ai handoff` on `e:\bellhop` and start a clean fresh session anchored by `.bellhop/HANDOFF.md` + `docs/DECISIONS.md`. | Done (`v0.2` implemented & tested) |

---

## 2. Key Session Discussions Captured (Not Trapped in Chat)

### A. Toolchain & Editing in VS Code (Plain-English Summary)
- **Compiler & Helper:** `Rustlang.Rustup` (`rustc 1.100.1`, `cargo 1.100.1`, `x86_64-pc-windows-gnu`) is installed under `%USERPROFILE%\.cargo\bin`, pairing with the existing WinLibs GCC/binutils linker on your machine (no multi-GB Visual Studio install required).
- **IDE / Editor:** Open `e:\bellhop` in Antigravity or regular **VS Code** (with the free `rust-analyzer` extension for inline tooltips and red squiggles). Run `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` after edits; Git (`git diff` / `git checkout -- <file>`) acts as your undo net.

### B. Novice-Aligned Starter Prompts (`v0.1` `preflight --suggest`)
- Beginners often don't know where a repo stands or what to ask first. `bellhop-ai preflight --suggest` inspects real disk/Git state (`README.md`, `AGENTS.md`, `.bellhop/HANDOFF.md`, dirty files, `test_command`) at **0 AI tokens** and outputs ready-to-paste, grounded prompts instead of leaving users with a blank box.

### C. Stopping the "Meat Proxy" Trap
- Avoid turning programmers into either a **copy-paste courier** (solved via automated `verify` + `<2 KB` `handoff` + `preflight`, and `v0.2`/`v0.3` delegation/hooks) or a **rubber-stamp button** (solved by never printing `"SAFE TO MERGE"`, surfacing `Human Review Focus` cues + `Not checked` items, collapsing worker narratives, and keeping plain-English `WORK_LOG.md` digests).

### D. Where Classical ML / AI Engineering Fits (and Where It Doesn't)
- **Deterministic forever:** Tier-1 Truth Gate rules (`verify`) stay exact code (`<= 0.1%` FPR target, `<10 ms`).
- **Offline Classical ML (`v0.3+`, only if benchmarks prove value):** Collect feature counts + outcomes in `eval/` (`Harbor`, `ImpossibleBench`, `SWE-Refactor`), train lightweight logistic regression / trees in Python, and export only tiny weights to Rust—never bundling heavy ML runtimes into `bellhop-ai`.

### E. Naming, Releases, Screenshots, & Benchmarks
- **App, Product, & Repo Name:** **Bellhop** (remove `bellhop-ai` from app branding, headings, and prose).
- **Install Package & CLI Binary:** **`bellhop-ai`** (`crates.io` / `PyPI` / `npm` / `$PATH` / installer) solely to avoid collisions with unrelated existing `bellhop` tools.
- **README visuals & benchmarks:** Use Mermaid diagrams + real CLI examples for `v0.1`; add `Harbor` charts at `v0.3` and Desktop App screenshots at `v2.0` once real benchmarks and UI exist.
- **Semantic Versioning (`SemVer`) & doc updates:** Follow strict SemVer (`0.1.x` patches -> `0.2.0` after external dogfooding + PR merge -> `0.3.0` -> `1.0.0`). Update `README.md`, `Cargo.toml`, and `WORK_LOG.md` (via `bellhop-ai digest`) with every release.

### F. Git, GitHub PRs, & Primary Agent Workflow
- **Repo branching workflow:** Work on feature branches (`feat/...`, `fix/...`), open a **Pull Request** into `main`, require 3-OS CI (`ci.yml`) + PR `bellhop-ai verify --ci` to pass before merging, and enable GitHub Branch Protection on `main`. External contributors use forks + PRs; direct pushes to `main` are avoided once CI exists.
- **Switching primary agent to Codex:** Once you switch primary coding work to Codex, enforce cross-family blind review (`bellhop-ai review` via `claude` after `claude auth login`, or `agy`) so Codex never grades its own work.
- **Repo layout & `.gitignore` clarity:** Keep compiled outputs (`target/`), session scratch (`.bellhop/`, `.worktrees/`, `.tmp/`), caches (`.pytest_cache/`, `__pycache__/`), and personal `kit.settings.json` gitignored. Legacy PowerShell kit files (`queue/`, `templates/`, `install.ps1`, `tests/test_kit.py`) remain tracked until `v0.2` external dogfooding validates replacement.

### G. Dogfooding Guardrails & Automation Controls
- **Avoid dogfooding blind spots:** Pair internal dogfooding on `e:\bellhop` with testing on separate external projects (e.g., an unrelated repo), run 3-OS GitHub Actions CI (`ubuntu-latest`, `macos-latest`, `windows-latest`), and honor the D7 stopping-point gate in `docs/DECISIONS.md` to prevent feature creep.
- **Automation with user on/off toggles (`v0.3`):** Native hooks and optional MCP run checks automatically, while per-feature config flags (and `v2.0` presets) let users turn opinionated or per-prompt features (`preflight`, blind `review`, `Perks`, scope warnings) on or off without disabling fast 0-token safety gates.

### H. Silent Rule Drift, Conflicting Skills/Rules, & Token-Trap Prompts
- **Markdown rules/skills are advisory suggestions only:** LLMs can forget, ignore, or silently override `AGENTS.md`/`SKILL.md` (`arXiv:2612.03914`). Bellhop counters this with **deterministic Rust enforcement** (`protected_paths` blocks on `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `SKILL.md`, `.agents/**`, `.claude/**`, `.codex/**`, `.cursor/**`, `.bellhop.toml`), explicit `"Do NOT"` constraints pinned in `.bellhop/HANDOFF.md`, cross-family blind `review` (`FLAG_SPEC_CONTRADICTION`), and never letting any model family grade its own diffs.
- **Third-party skill packs & Claude usage:** Users do not need large downloaded skill/agent packs (which often add >20% token bloat and cross-file conflicts). Keeping one lean root rule file + deterministic Bellhop checks + cross-family review lets users use Claude (or Codex/Agy) safely under guardrails rather than relying on unverified self-reports.
- **Solving unknown unknowns across domains (e.g., web image optimization, PNG vs. WebP/AVIF, lazy loading):** Run a 1-question kickoff prompt *with your AI coding assistant* before coding (*"List the top 5 unknown unknowns beginners miss for a project like this—architecture, performance/assets, security, tests, deployment—before writing code"*) alongside Bellhop's repo-safety checks (`doctor`, `init`, `preflight`).
- **Evidence & Citation Registry:** All papers, CVEs, benchmarks, and source references used for design decisions or public docs/talks are stored in [REFERENCES.md](REFERENCES.md).

### I. Proactive Reminders, Contributor Visibility, & Cross-Repo Feedback Loop
- **Proactive long-chat / context-rot reminders:** Both Bellhop (`PreCompact`/session hooks in `v0.3`) and our repo agent rules must proactively remind the user before long conversations lose context—not wait for the user to notice truncation or token drain.
- **External dogfooding readiness (`v0.1` ready now, `v0.2` staged):** Run `v0.1` (`doctor`, `preflight --suggest`, `init`, `verify`, `handoff`) on an external project (a separate private/work repo outside `bellhop`) immediately; test `v0.2` (`delegate --scope worktree-write` -> `review` -> `land`) carefully on a disposable branch first. Report scrubbed terminal outputs/friction (never `.env` or secrets) back to `e:\bellhop` manually now, and via `bellhop-ai feedback` in `v0.3`.
- **Deep Research timing:** Keep Q4 deferred until *after* external-repo dogfooding exposes real gaps (only small targeted web checks—such as verifying official GitHub `Co-Authored-By` bot emails—before `v0.3`).
- **Dogfooding UX polish resolved:** `bellhop-ai verify` prints `Running <test_command>...` before launching tests so slow suites do not look hung, and `bellhop-ai init` warns when `.bellhop/` is not ignored by Git.

### J. Hybrid Handoff Design (Deterministic Facts + AI Semantic Planning)
- **Split responsibilities cleanly:** Neither pure AI summaries nor pure Git scripts work well alone. Pure AI handoffs forget negative constraints (`arXiv:2610.31778`), guess stale SHAs, or bloat past 2 KB; pure deterministic scripts know exact Git/test facts at 0 tokens but cannot know *why* a task is happening or what nuanced conversation decision comes next.
- **How Hybrid Handoff works:**
  1. **AI contributes semantic planning:** Before ending or resetting a chat, the AI distills the conversation's intent, agreed decisions (recording lasting ones in `docs/OPEN_QUESTIONS.md` or `docs/DECISIONS.md`), and the next atomic step into a short `--next "..."` string.
  2. **Bellhop (`bellhop-ai handoff --verify --next "..."`) owns deterministic truth:** It injects real `branch`, `HEAD` SHA, `base_sha`, verified test status, and pinned `## Pinned Do-Not Constraints` directly from Git/disk, enforces the `<= 2048`-byte cap in `.bellhop/HANDOFF.md`, and optionally writes a plain-English `WORK_LOG.md` entry (`digest`) checked by `check-claims`.
  3. **`v0.3` automation hook:** Native `PreCompact`/session hooks will trigger this hybrid handoff automatically before long chats lose context.

### K. Session Scoping, Conversation Naming, & Gemini `v0.1`/`v0.2` Audit
- **One version/fix per conversation:** Keep each AI chat scoped to a single milestone, minor version, or targeted fix so progress and resets stay clean.
- **Periodic conversation renaming:** Periodically rename chats to match active work using `YYYY-MM-DD | <version> - <short topic>` (e.g., `2026-12-09 | v0.1.x-v0.2 - Dogfood UX Polish & Guardrails`). In Antigravity, rename directly via `ConversationService/UpdateConversation`; in other apps/web chats, output the suggested title for the user.
- **Audit of Gemini web suggestions against `v0.1`/`v0.2`:**
  - *Already built:* Claude avoids `--bare` (keeps OAuth active via `--strict-mcp-config`) and catches `is_error: true` on exit `0`; `CODEX_HOME` is in `ALLOWLIST_ENV_KEYS`; `agy` already uses `--mode plan`/`accept-edits` with hard OS timeouts.
  - *Small `v0.1`/`v0.2` fixes landed on `fix/dogfood-ux-and-handoff-docs`:* (1) TTY-only `\x07` completion chime on `verify`/`delegate`/`review`, (2) math/ML/eval/auth `Human Review Focus` header in `verify` & `review`, (3) `--no-session-persistence` on Claude workers + empty/invalid/error JSON checks, (4) `agy` `--print-timeout` + JSON `ERROR`/`INVALID` status parsing.

### L. Skills, Specs, & the "Game Mod Manager" Loadout Vision (`v0.3+` / `v2.0`)
- **Why giant packs hurt vs. 1 small focused helper:** Avoid dumping huge overlapping packs (`Superpowers`, `BMAD`) into every repo (>20% token bloat per `arXiv:2602.11988`, plus rule conflicts with `AGENTS.md` and Bellhop's `preflight`/`verify`). Tiny single-purpose tools (`Context7` for live docs, `Repomix`, or borrowing `Ponytail`'s 6-rung YAGNI/stdlib simplicity ladder) are fine selectively if kept lean.
- **Keep inside Bellhop (not a separate competing app mid-`v0.1`/`v0.2`):** Expand Bellhop's `v0.3+`/`v2.0` **Rule/Skill/MCP Auditor** into a **Per-Project Loadout Manager** (like a game mod manager): keep one central library of skills, specs (`Spec-Kit`/`GSD`-style), and MCPs; toggle them **on/off per project** (cleanly syncing/removing files across `.claude/`, `.codex/`, `.agents/`, `.mcp.json`); deterministically detect rule conflicts, duplicate MCPs, token bloat, and Unicode smuggling; and rank stack relevance (`Cargo.toml`, `pyproject.toml`, `package.json`, etc.) deterministically first before any optional ML/AI semantic conflict check.
- **Opt-in online skill/MCP discovery & pinned updates (`v0.3+`/`v2.0`):** When a project lacks local skills/MCPs (or updates exist), optionally search trusted registries (`skills.sh`, `VoltAgent/awesome-agent-skills`, `anthropics/skills`, `modelcontextprotocol/servers`) aligned to the detected stack, but require `[y/N]` approval + Unicode/bloat audit + pinned ref/hash before activating so upstream edits never silently inject prompts.
- **User reports on model regressions & orchestrator cache/quota traps (2026-12-10):** Community reports (`r/ClaudeCode` + Anthropic Sep 2025 / Apr 2026 postmortems) highlight (a) silent quality drops where models ignore specs, introduce regressions, or fake tests, (b) "Orchestrator" auto-swaps blowing prompt caches (`~3x` token burn when pushing huge parent context to workers instead of Bellhop's lean `<2 KB` / stripped-diff handoffs), and (c) user demand for an independent workload-aware quality tracker (matching `v0.3`'s local `history.jsonl` scoreboard + `Harbor` + opt-in allowlist metrics).

### M. External Dogfooding Catches, Dual-Repo Workflow, & Local MoE Hardware (`2026-12-10`)
- **First external dogfooding (external Python repo):** `doctor`, `preflight --suggest`, `init` (triggered `.bellhop/` gitignore warning), `verify`, and `setup --no-probe --dry-run` worked cleanly, and exposed 2 real `v0.1.x` fixes for next session: (1) `init` inferred `"python -m pytest"` (global Python `3.15.1`) instead of detecting `.venv\Scripts\python.exe` (`3.12.14`), and (2) `protected_paths` `"AGENTS.md"` missed nested `web/AGENTS.md` (needs `**/AGENTS.md`), while `.agents/**` emitted 20+ repetitive lines on legacy `.agents/queue/tasks/*.md`. (`v0.2` write-delegation paused safely because the external branch had 66 uncommitted WIP files.)
- **Dual-repo workflow & local RTX 3060 12GB reality check:** Running Project A (external Python repo with Claude Code) + Project B (`bellhop` with Antigravity) works cleanly if each repo keeps its own session and cross-repo notes pass explicitly via `bellhop-ai feedback` (later) or plain handoffs—never two AIs editing the same branch simultaneously. On local LLMs, `Qwen4-35B-A3B` (`ISTA-DASLab` `GSQ-RCO` ~15.5 GB + `Strata` + `DFlash2`) is real on RTX 3060 12GB **only if paired with plenty of system RAM (32–64GB+)** for offloaded experts/KV tables and **1 local session at a time** (avoiding KV-cache thrashing). Good fit for Bellhop's `local_http` `fast_helper` or read-only checks.

---

## 3. Parking Lot (Post-`v0.2` Ideas — Frozen Until Stopping-Point Gate Passes)

- Native harness hooks (`PreToolUse`, `Stop`, `PreCompact`, `BeforeTool`) with per-feature on/off toggles, proactive **long-session / context-reset reminders**, and optional 3-tool `stdio` MCP (`v0.3`).
- **Toggleable GitHub Contributors AI co-author visibility + private model scoreboard:** Extend `git_attribution` so users can toggle showing recognized model/provider bot accounts in GitHub commits & Contributors sidebar (`Co-Authored-By:`), paired with local `history.jsonl` / `stats` tracking actual model pass/fail/cheat rates (`v0.3`).
- **Explicit human rule-edit approval UX + rule/skill conflict & bloat auditor** (`doctor` / `verify`): show plain-English diff + scan for contradicting/stale/bloated rules across `.claude/`, `.codex/`, `.agents/`, `AGENTS.md`, and `SKILL.md` with `[y/N]` confirmation instead of forcing workarounds (`v0.2` polish / `v0.3`).
- **Token-trap prompt guardrail** (`bellhop-ai preflight`): warn users before executing instructions that ban search/CLI tools (e.g., *"no PowerShell / no grep"*) and accidentally force full-repo reads that burn context and quota (`v0.3+`).
- **Human-first README & visual-evidence advisory (`v0.3+`):** Flag AI-slop documentation (marketing fluff, unverified claims, missing runnable examples/diagrams/screenshots) and nudge toward Mermaid diagrams, real terminal examples, or verified UI screenshots (`README.md` checks—without turning Bellhop into a marketing generator).
- User-facing **scope-creep guardrail warnings** (alerting users when a requested feature drifts outside their active milestone/spec, while letting them proceed if explicitly confirmed) (`v0.3+`).
- Optional **Git/GitHub PR & SemVer release hygiene checks** (`v0.3+`).
- Local allowlist metrics (`history.jsonl` / `stats`), `bellhop-ai feedback` (scrubbed feedback packet for cross-project dogfooding), opt-in-only telemetry, and opt-in **Perks & Harness Capabilities Advisor** (`v0.3`)—reminding users of BOTH subscription perks (Colab, Deep Research, credits) AND already-installed harness tools, skills, extensions, MCP servers, and slash commands (`/plan`, `/compact`, `/schedule`, etc.) they may forget exist.
- `Harbor` + `ImpossibleBench` + `SWE-Refactor` paired benchmarks (`eval/`) and README benchmark charts (`v0.3`).
- Offline classical ML routing / risk-ranking calibration (`v0.3+`, only after real `Harbor` logs exist).
- Native Desktop App with beginner 3-preset toggle UX (`v2.0`).
- **GUI-app companion & unified live-progress / token-quota dashboard (`v0.3` / `v2.0`):** Explore letting users who prefer GUI apps (Claude Desktop, Codex App, Antigravity IDE, Cursor) work from one central Bellhop view—either via `v0.3` 3-tool MCP / harness bridges from inside those apps or `v2.0` Desktop App live worker status cards—while surfacing real provider-exposed token/quota usage (e.g., `agy usage --json`, local LLM counters, never fabricated estimates or OAuth token scraping).
- **Standardized conversation-naming helper (`v0.3+`):** Have `bellhop-ai preflight` / `handoff` emit a copy-pasteable `Suggested Chat Title: YYYY-MM-DD | <version> - <topic>` (and hook into harness rename APIs/skills where available) so every AI app stays cleanly organized by version and date.
- **Global-vs-Repo memory/rules hygiene check (`doctor` / `init`, `v0.3+`):** Help users separate portable style preferences (e.g., *"explain in plain English; teach me the why"*) in global/account memory from project-specific truth inside each repo (`AGENTS.md`, `docs/DECISIONS.md`, `.bellhop/HANDOFF.md`), preventing cross-project memory bleed—plus cross-harness rule pointer checks across `.claude/`, `CLAUDE.md`, `GEMINI.md`, and `AGENTS.md`.
- **Model/Harness/Effort Advisor (`v0.3+` / `v2.0`, inside Bellhop):** Extend the Perks & Harness Capabilities Advisor + local `history.jsonl` scoreboard so Bellhop recommends *which* configured model, reasoning effort, or harness/app fits a task (e.g., math/research vs. routine polish vs. quota conservation)—directly addressing real developer pain around silent model regressions, quota burn, and rule-ignoring (while staying ToS-safe via official CLIs rather than Hermes-style OAuth token bridging; optional playful `"Concierge"` / `"Sommelier"` UI naming idea kept in mind for `v2.0`).
- **Environment-bound remote control & `/rc` orchestrator pairing (`v0.3+` / `v2.0`):** Studied `pingdotgg/t3code` (clean reference for environment-bound host execution + authenticated RPC + LAN/Tailscale remote control over BYOS official CLIs) and `router-for-me/CLIProxyAPI` (explicitly rejected for OAuth token extraction/proxying/multi-account pooling per D6; safe takeaway is unified cooldown/health handling already modeled in `firewall.rs`). Keep remote control (`/rc` or `t3code`) on the 1 primary interactive orchestrator while Bellhop delegates headless worktrees underneath.
- **Per-Project AI Loadout ("Game Mod Manager") & Relevance/Conflict Engine (`v0.3+` / `v2.0`):** Let users keep a central library of skills (`skills.sh`), specs, and MCPs, toggle them cleanly on/off per project without leaving stale files behind, flag rule/tool conflicts and token-budget bloat, rank stack alignment (`Rust`, `Python/ML`, `TS/Web`, etc.), and support opt-in online discovery/updates from curated registries gated by `[y/N]` trust + Unicode/diff audit + pinned hashes.
