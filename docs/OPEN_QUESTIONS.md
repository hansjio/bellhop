# bellhop Open Questions & Discussion Log

> **Purpose:** Persistent founder inbox so questions, ideas, and recommended defaults from chat sessions are never lost when messages queue or chats reset. Review and edit your answers here anytime—or let the assistant proceed with the **Recommended Default** until you override it.
> **Last updated:** 2026-12-08

---

## 1. Open Questions Waiting for Your Input (Optional Overrides)

| ID | Question | Recommended Default (Active Unless You Override) | Status |
|---|---|---|---|
| **Q1** | Should we keep Rust files compact (~150–400 lines per file) before `v0.2` so humans and AI models only need small reads? | **Yes — split `verify.rs` and `test_normalizer.rs` into small submodules now.** | Done (`4054738`) |
| **Q2** | Should we publish a GitHub Release tag (`v0.1.0`) right now, or dogfood `v0.1` privately on `e:\bellhop` and a test repo first? | **Dogfood `v0.1` privately first**, then tag `v0.1.0` once you've tried the CLI yourself (`bellhop-ai selftest`, `preflight --suggest`, `verify`, `handoff`). | Approved default (dogfooding) |
| **Q3** | For **opt-in-only telemetry (`v0.3+`)** and **verified auto-updates (`v0.3+`/`v1.0+`)**, should telemetry stay `default = OFF` with allowlist-only anonymized rule counts (zero code/paths/secrets/prompts), and updates require checksum/signature verification? | **Yes (`default = OFF`, allowlist-only metrics, signed `cargo-dist` releases).** | Locked in `DECISIONS.md` |
| **Q4** | When should we run the next full **Deep Research** round? | **Wait until right before `v0.3`/`v2.0`** (covering Anti-"Meat-Proxy" UX, `perks.toml`, `Tauri v2` vs `GPUI`/`Iced`, and ML routing calibration after `Harbor` data exists). | Deferred to `v0.3`/`v2.0` |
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

---

## 3. Parking Lot (Post-`v0.2` Ideas — Frozen Until Stopping-Point Gate Passes)

- Native harness hooks (`PreToolUse`, `Stop`, `PreCompact`, `BeforeTool`) with per-feature on/off toggles, proactive **long-session / context-reset reminders**, and optional 3-tool `stdio` MCP (`v0.3`).
- **Toggleable GitHub Contributors AI co-author visibility + private model scoreboard:** Extend `git_attribution` so users can toggle showing recognized model/provider bot accounts in GitHub commits & Contributors sidebar (`Co-Authored-By:`), paired with local `history.jsonl` / `stats` tracking actual model pass/fail/cheat rates (`v0.3`).
- **Explicit human rule-edit approval UX + rule/skill conflict & bloat auditor** (`doctor` / `verify`): show plain-English diff + scan for contradicting/stale/bloated rules across `.claude/`, `.codex/`, `.agents/`, `AGENTS.md`, and `SKILL.md` with `[y/N]` confirmation instead of forcing workarounds (`v0.2` polish / `v0.3`).
- **Token-trap prompt guardrail** (`bellhop-ai preflight`): warn users before executing instructions that ban search/CLI tools (e.g., *"no PowerShell / no grep"*) and accidentally force full-repo reads that burn context and quota (`v0.3+`).
- **Dogfooding UX polish (`v0.1`/`v0.2` bugfix queue):** Print live status before running tests in `bellhop-ai verify` (`Running <test_command>...`) so users do not mistake running tests for a hang, and warn in `bellhop-ai init` if `.bellhop/` is not yet in the external repo's `.gitignore`.
- **Human-first README & visual-evidence advisory (`v0.3+`):** Flag AI-slop documentation (marketing fluff, unverified claims, missing runnable examples/diagrams/screenshots) and nudge toward Mermaid diagrams, real terminal examples, or verified UI screenshots (`README.md` checks—without turning Bellhop into a marketing generator).
- User-facing **scope-creep guardrail warnings** (alerting users when a requested feature drifts outside their active milestone/spec, while letting them proceed if explicitly confirmed) (`v0.3+`).
- Optional **Git/GitHub PR & SemVer release hygiene checks** (`v0.3+`).
- Local allowlist metrics (`history.jsonl` / `stats`), `bellhop-ai feedback` (scrubbed feedback packet for cross-project dogfooding), opt-in-only telemetry, and opt-in **Perks & Harness Capabilities Advisor** (`v0.3`)—reminding users of BOTH subscription perks (Colab, Deep Research, credits) AND already-installed harness tools, skills, extensions, MCP servers, and slash commands (`/plan`, `/compact`, `/schedule`, etc.) they may forget exist.
- `Harbor` + `ImpossibleBench` + `SWE-Refactor` paired benchmarks (`eval/`) and README benchmark charts (`v0.3`).
- Offline classical ML routing / risk-ranking calibration (`v0.3+`, only after real `Harbor` logs exist).
- Native Desktop App with beginner 3-preset toggle UX (`v2.0`).
