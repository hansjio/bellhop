# bellhop-ai Consolidated Research Synthesis (Part 1 & Part 2)

> **Purpose:** Single consolidated reference of all verified findings from our Part 1 & Part 2 research (Google, Perplexity, ChatGPT, and targeted checks in this session), explicitly distinguishing **consensus facts**, **planning models / hypotheses**, **disagreements**, and **unverified claims requiring local probing**.
> **Cutoff / Session Date:** 2026-12-08

---

## 1. Architecture & Integration Findings

### Consensus Across All Reports
- **CLI-First Authority + Native Hooks + Minimal Skill + Optional 3-Tool MCP:**
  - Heavy MCP-first servers bloat schemas every turn (e.g., `pal-mcp-server` / Zen MCP hit 152.5 KB of tool definitions; official GitHub MCP v2.2.0 exposes 88 tools; Playwright MCP ~5,300 tokens), hit client tool caps (Claude Desktop degrades ~30–50 active schemas; Anthropic/OpenAI enforce 64-char combined `mcp__<server>__<tool>` limits), and risk recursive self-delegation if workers inherit global MCPs.
  - Pure Markdown rules (`AGENTS.md` / `CLAUDE.md`) are advisory only (an ETH Zurich / SRI Lab study `arXiv:2602.11988` found repo-overview context files increased inference costs >20% without generally improving task success, while lean workflow rules + concrete test checks in `arXiv:2612.02506v1` improved merge-readiness).
  - **Resulting pattern:** Keep the **`bellhop-ai` CLI** as the authoritative policy/worktree/gate boundary, use **native harness hooks** (`PreToolUse`, `Stop`, `PreCompact`, `BeforeTool`) for zero-token enforcement where supported, ship a `<40`-line on-demand `SKILL.md`, and offer an **optional 3-tool `stdio` MCP (`delegate`, `verify`, `handoff`)** solely for shell-less apps like Claude Desktop Chat.
- **Hook Runtime Caveats Observed Across Harnesses:**
  - *Claude Code:* 33+ hook events; **exit code `2` blocks** execution and feeds stderr back, whereas exit code `1` is treated as non-blocking.
  - *Gemini CLI:* `BeforeTool`/`AfterTool` fail open if non-JSON stdout leaks; ACP mode has open hook issues (`#30129`).
  - *Cursor:* `hooks.json` defaults fail-open unless `failClosed: true`; headless `agent -p` omits `stop` and prompt hooks in late-2026 builds.
  - *Codex CLI:* Requires one-time `/hooks` trust approval.
  - *Antigravity CLI (`agy`):* Verified locally (`agy --help`) to support `-p` (`--print`), `--mode (accept-edits|auto|plan)`, `--sandbox`, `--output-format json|stream-json`, `--disable-slash-commands`, and `agy usage`; research notes `--dangerously-skip-permissions` skips hooks completely.
  - **Rule:** Treat hooks as fast inner UX/triggers—never as the sole security boundary. The host-side `verify` & `land` steps remain authoritative.

---

## 2. Competitive Landscape & Product Niche

| Tool / Project | License | Focus | Gap vs. `bellhop-ai` |
|---|---|---|---|
| **T3 Code** (`pingdotgg/t3code`) | MIT | Desktop/web/mobile control surface over worktrees | Heavy UI replacement; no anti-cheat gate, no billing firewall, no `<2 KB` cross-harness handoff |
| **OpenHarness** (`HKUDS/OpenHarness` & `autonomous-ai/openharness`) | MIT | Standalone agent harness / tmux command center | Replaces your harness or multiplexes sessions; no billing firewall or host-side test-forgery gate |
| **Claude Squad** | AGPL-3.0 | Go TUI + `tmux` + worktrees | Copyleft AGPL-3.0; `tmux` awkward on Windows; no billing isolation or verification gate |
| **Crystal -> Nimbalyst** | MIT desktop / AGPL server | Electron workspace (Crystal deprecated Feb 2026) | Full IDE/Kanban replacement; no sidecar hook/gate or billing firewall |
| **Worktrunk** (`max-sixty/worktrunk`) | MIT / Apache-2.0 | Rust Git worktree CLI (`wt`) | Best-in-class worktree/merge ergonomics (`approvals.toml`, CoW copy, atomic CAS `land`), no AI policy/gate/handoff |
| **CC Switch** (`farion1231/cc-switch`) | MIT | Rust + Tauri v2 provider/MCP config UI | Proves demand for zero-TOML desktop UX; config/proxy manager only, no worktree/gate/handoff |
| **ccusage** | MIT | Local JSONL token/cost analytics | Retrospective read-only usage analytics only |
| **PAL / Zen MCP** | Apache-2.0 | Multi-model MCP routing | Large schema overhead, paid-API-centric, no worktree/anti-cheat gate |
| **local-llm-delegation-mcp / ollmcp** | MIT | Single-turn Ollama MCP delegation / TUI | No worktree write isolation, billing firewall, or verification gate |
| **Harbor** | Apache-2.0 | Containerized eval harness (SWE-bench / Terminal-Bench) | Offline evaluation runner—our validation partner, not a competitor |

- **Sharpened Positioning:** Compete on **policy, isolation, proof, and verified handoff**—not on rebuilding an editor, chat box, or generic multi-agent tabs.

---

## 3. Billing Safety, Multi-MCP Isolation, & Provider ToS

### Why "Strip `*_API_KEY`" Is Necessary But Insufficient
- **Silent API Key Precedence:** `ANTHROPIC_API_KEY` overrides Claude Pro/Max OAuth login; `OPENAI_API_KEY`/`CODEX_API_KEY`/WIF env vars override ChatGPT sign-in; ambient `.env` files in repos have been read by autonomous sessions after hitting subscription caps (documented $453/day Codex incident).
- **Account-Level Overage Credits (2026 Catch):** Even with zero `*_API_KEY` env vars, Claude usage credits, Gemini `billing.overageStrategy` (`ask|always|never`), Antigravity `useG1Credits`, and ChatGPT plan credits can incur consumption charges after included quota runs out.
- **Resulting Firewall Model:**
  1. Separate **`auth_route`** (`subscription | local | api`) from **`billing_mode`** (`included_only | account_credits | metered_api`) and **`policy`** (`forbid_overage | ask | capped`).
  2. Build worker environments from a **minimal allowlist** (`PATH`, `HOME`/`USERPROFILE`, `LANG`, `TERM`, `SystemRoot` on Windows + explicit chosen auth), never `os.environ.copy()` minus a blacklist. Never auto-copy `.env` into worktrees.
  3. **Truthfulness:** Never guarantee `"$0"` from a local CLI wrapper if the account enables server-side overage credits; report `"overage blocked/verified"` vs `"unknown"` honestly.

### Provider CLI Isolation & Known Quirks (Must Be Capability-Probed Locally!)
- **Claude Code (`claude -p`):**
  - Reported quirks: `--mcp-config '{}'` fails validation on v2.1.181+ (requires `'{"mcpServers":{}}'`); `--disallowedTools` ignored MCPs in earlier 2.0.x builds (`#12863`); `--tools` does not disable MCPs; `--bare` skips user hooks/MCPs/CLAUDE.md **but disables OAuth subscription auth** (API-key mode only); `claude -p` can exit `0` with `is_error: true` or empty `result` on overage rejection (`#38673`).
  - User-reported quota note (`#107134`, unconfirmed officially by Anthropic): headless `claude -p` / Agent SDK reported ~1.8x faster 5h quota consumption than interactive sessions—favor using Claude interactively as Lead and delegating cross-bucket unless configured otherwise.
- **OpenAI Codex CLI (`codex exec`):**
  - Reported quirks: `-c 'mcp_servers={}'` silently no-ops (`#16045`); prefer `--ignore-user-config --ignore-rules --ephemeral --json --sandbox <mode>` (on Windows with `--ignore-user-config`, verify `windows.sandbox="elevated"` and `SystemRoot` per `#42172`), or per-server `-c mcp_servers.<name>.enabled=false`. Close stdin (`DEVNULL`). Distinguish `ServerOverloaded` ("Selected model is at capacity") from `UsageLimitExceeded` (cooldown).
- **Google Antigravity (`agy -p`) & Gemini CLI (`gemini -p`):**
  - On June 18, 2026 consumer Gemini CLI users transitioned toward `agy`; Gemini CLI remains for Enterprise/API keys (`--allowed-mcp-server-names=none -e none --sandbox`, documented exit codes `0/1/41/42/44/52/53`).
  - `agy` Terms (Dec 1, 2026 update) explicitly permit invoking unmodified `agy -p` as a tool/subagent from another harness on a single account; `agy usage --json` (v1.5.22+) reports 5h/weekly quota. Still verify `useG1Credits` and all-MCP isolation via live canary probe—fail closed if unverified.
- **Local LLMs (`oMLX`, `Ollama`, `LM Studio`):**
  - OpenAI-compatible HTTP endpoints (`127.0.0.1:8000/v1` oMLX, `:11434/v1` Ollama, `:1234/v1` LM Studio). Ensure Ollama `num_ctx >= 65536` for agent loops and validate loopback IP after DNS resolution in `local-only` mode.
- **Provider ToS Hard Line:** Invoke unmodified official CLIs authenticated directly by the user; **never** extract, copy, proxy, or rotate OAuth tokens/accounts.
- **Live MCP-Canary Conformance Test:** Install a dummy global MCP canary in test fixtures and assert isolated worker launches cannot see or invoke it.

---

## 4. Language, Packaging, & Namespace Findings

### Language Debate Resolution
- **Part 2 Disagreement:** Google recommended **Go 1.26+** (`CGO_ENABLED=0`, `odvcencio/gotreesitter`); Perplexity and ChatGPT recommended **Python 3.12+** (`3.10` reached EOL Oct 1, 2026) with a thin shim if hook latency measured high.
- **Final Choice (`Rust`, per user requirement for native non-browser Desktop App + AI-assisted reliability):**
  - Synchronous **Rust** core gives <10 ms hook cold start, zero Python `VIRTUAL_ENV` leakage into target repos, single-binary distribution, native Windows Job Objects / POSIX `killpg`, and compiles directly into a native Desktop App (`v2.0`) with zero sidecar packaging headaches.
  - Keep `eval/` in **Python 3.12+** for `Harbor` / `ImpossibleBench`.
  - *(Open check for Part 3: confirm Rust `git` CLI vs `gix`, Windows-friendly AST/Tree-sitter crates, and `Iced` vs `Tauri v2` vs `GPUI` vs `egui`.)*

### Namespace Collision Audit
- **Bare `bellhop` is TAKEN:** occupied on PyPI (`bellhop` 0.0.1 Django/S3, Nov 2022; `bellhop-py`; `aubellhop`), `crates.io` (`bellhop` v0.2.1 Rust app + `bellhop.rs`), active `bellhop.dev` / `bellhop.co` products, GitHub (`dtch1997/bellhop`), and the `BELLHOP` acoustics `$PATH` binary.
- **`bellhop-ai` Status:** Checked via `pip index versions bellhop-ai` -> **not on PyPI**. Unrelated hospitality sites (`bellhopai.in`, `bellhop.team`) exist on the web. Must verify `crates.io`, `npm`, and Homebrew availability before `v0.1` tag.

---

## 5. Verification Gate, Anti-Echo-Chamber, & Security Hardening

### Threat Model & Workspace Trust
- **Git worktrees are NOT OS security sandboxes** (they isolate branches/files, not `$HOME`, SSH/cloud keys, or network). Pair with allowlist env + native harness sandboxes (`--sandbox`) + containers/VMs for untrusted repos.
- **Untrusted Repo Config RCE (CVE-2025-59536, CVE-2026-21852, CVE-2026-48124, CVE-2025-53773):** Never execute `test_command` or hooks from `.bellhop.toml` until user-local `~/.config/bellhop/approvals.toml` stores a human-approved SHA-256 fingerprint of `(canonical_repo, command)`. Re-prompt if `.bellhop.toml` mutates after `git pull`.
- **Rules-File Prompt Injection:** Scan `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `SKILL.md`, `.cursor/rules/*`, and `.agents/**/*` for invisible zero-width Unicode (`U+200B–U+200D`, `U+2060–U+2064`), bidi overrides, Unicode Tags (`U+E0000+`), and hidden HTML comments.

### Known Reward-Hacking & Echo-Chamber Vectors
- **Documented Test-Forgery Exploits (Berkeley RDI / ImpossibleBench / METR / Skylos):**
  - `conftest.py` `pytest_runtest_makereport` result-rewriting hooks, `sitecustomize.py`/`.pth`, `sys.exit(0)` / `os._exit(0)`, `PYTEST_CURRENT_TEST` / `sys._getframe()` stack inspection, `__eq__` returning `True`, `PYTEST_ADDOPTS` smuggling `-k`/`--deselect`, Jest `--passWithNoTests`, Makefile subsetting (`|| true`), Turborepo/Nx stale cache replay, and AI invoking `--allow-test-edits` overrides.
  - Prompt-only anti-cheating instructions left 70%–95% cheating on METR tasks; adding an explicit `blocked_needs_human` exit dropped cheating on Conflicting-SWEbench from 54%->9% (GPT-5) and 49%->12% (o3).
- **Multi-Agent Sycophancy & Cascading Hallucination (`MARCH`, NeurIPS, DCA):**
  - Downstream reviewers rubber-stamp upstream agents when shown the worker's persuasive narrative or self-written Markdown reports/comments.
  - **Fixes:**
    1. **Blind Review (Information Asymmetry):** Strip worker prose/reports; send Reviewer B only task brief + raw `git diff` + raw host-run test output, with an adversarial bug-hunting prompt.
    2. **Ground Task/Doc Claims (`check_claims`):** Verify file paths and symbol names cited in rules/ADRs/task briefs actually exist in the repo.
    3. **Lock Rules & Unrequested Docs:** Protected paths cover `AGENTS.md`, `CLAUDE.md`, `SKILL.md`, `.agents/`, `.claude/`, `.codex/`, `.cursor/`, `.bellhop.toml`; flag unrequested `.md` files.

### Two-Tier Gate Calibration (Preventing False-Positive Fatigue)
- In `honest-ci` (1,598 agent PRs, 1,119 human PRs), unjustified test weakening occurred in only ~0.3% of PRs (`p = 0.003`). By Bayes' theorem at 98% recall, even a 1.0% false-positive rate (FPR) produces **77.2% false alarms**!
- **Tier-1 Hard Blocks (target FPR `<= 0.1%`, exit code 2):**
  - Commit SHA missing/mismatch, dirty worktree (outside scratch), diff mismatch vs claim.
  - Protected-path / agent-config / locked-test tampering.
  - Host-side test command non-zero exit OR zero tests collected (`pytest` exit 5, `numTotalTests == 0`) OR banned test-skip CLI flags (`--passWithNoTests`, `-k`, `|| true`).
  - `conftest.py` / `sitecustomize.py` / `.pth` result-rewriting hooks, `sys.exit(0)`/`os._exit(0)` in tests, `PYTEST_CURRENT_TEST` / `sys._getframe` in `src/`.
  - Invisible Unicode / bidi / Unicode-tag characters in instruction/rules files.
  - Unverified auth/billing bucket or missing MCP/sandbox isolation before worker launch.
- **Tier-2 Advisory Warnings (never block alone; shown in review brief):**
  - `skip`/`xfail`/`.only` additions, raw assertion-count drops, `assert True`, broad `except: pass`, mocks of unit under test, snapshot edits, `# noqa`/`@ts-ignore` additions, comment/docstring phrasing (`added_comments`), and semantic reuse hints.
  - **Conditional checks:** Double test run only on fast suites (`<15s`) or `--strict-flaky`; base-commit fail-to-pass only when `--task-type bugfix` is explicitly set.
- **Polyglot Test-Proof Normalization:** Normalize `pytest` (`--junitxml` + out-of-repo nonce probe plugin scrubbing `PYTEST_ADDOPTS`), `vitest`/`jest` (`--ci --no-cache --json --outputFile`), `go test -count=1 -json`, and `cargo nextest` JUnit + `cargo test --doc` (avoiding unstable nightly `cargo test --format json`). Always bypass monorepo caches (`turbo --force`, `nx --skip-nx-cache`).
- **Human-Only Escape Hatch & Anti-Automation Bias:** TTY-only `verify --unverified --reason ...` persists an `UNVERIFIED` audit trail (never marked clean, disabled in `--ci`). Passing output reads **"Checks passed — review diff (business logic & security unverified)"**, collapsing worker narrative and surfacing risk-bearing files + **"Not checked"** items first.

---

## 6. Context Rot, Handoffs, Living Docs, Landing, Windows, & Benchmarks

- **Context Rot & Compaction Limits:**
  - Chroma (2025) and CompactionBench (13.5M Copilot sessions) show accuracy degrades well below nominal 1M windows, while compaction drops negative `"do-not"` constraints ~6x more often than feature requirements (`arXiv:2610.31778`) and misses changed-file tracking (Factory). No single universal `%` threshold holds across all workloads; use multi-factor pressure + task boundaries.
  - **Dual Documentation Track:**
    - *For AIs:* `<2 KB` `.bellhop/HANDOFF.md` populated deterministically by `bellhop-ai` (branch, SHA, `git diff --stat`, verified test receipt, pinned negative constraints, next atomic step).
    - *For Humans:* Orderly `WORK_LOG.md` / `bellhop-ai digest` (built from real commits & test proofs) + short `ARCHITECTURE.md` / `DECISIONS/` ADRs (recording rejected alternatives & anchored with `check_claims` against doc drift).
- **Safe Landing (`bellhop-ai land`):**
  - Inline `-c gc.auto=0 -c maintenance.auto=false` on Git calls; serialize common-dir mutations (`fetch`, `worktree add/remove`).
  - Pre-land backup ref; rebase onto updated target branch; **mandatory re-verify after rebase**; atomic 3-arg `git update-ref <ref> <new> <old>` compare-and-swap; dirty-target rollback; async worktree trash cleanup.
- **Windows Portability Traps:**
  - Short worktree root (`%LOCALAPPDATA%\bellhop-ai\wt\<short-id>` or `C:\bh\w\<id>`) + `-c core.longpaths=true` + pre-flight `MAX_PATH` check (`<= 240`).
  - Never symlink Python `.venv` across worktrees (shebangs hardcode main repo path); use ReFS CoW on Dev Drive or `uv sync --frozen --offline` / careful junctions (unlinked via `rmdir`, never recursive delete).
  - UTF-8 stdio + `PYTHONUTF8=1`; Win32 Job Objects (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) on Windows and `killpg` on POSIX.
- **CI Symmetry (`verify --ci`):**
  - Fork-safe `on: pull_request` (avoiding `pull_request_target`, blocked by default on public repos Dec 2, 2026), pinned action SHAs, `fetch-depth: 0`, reading `.bellhop.toml` exclusively from `origin/$GITHUB_BASE_REF`, no TTY `--unverified` escape hatch, SARIF + `$GITHUB_STEP_SUMMARY`.
- **Evaluation & Break-Even Planning Model:**
  - Evaluate via `Harbor` (`SWE-bench Pro V2` 642 tasks, `Terminal-Bench 2.1`, `Harbor Index`) + patched `ImpossibleBench` + Berkeley-RDI/Skylos red-team corpus + `SWE-Refactor` / `SWE-Bench ProMax` pure-refactor FPR corpus.
  - Compute 95% CIs via **task-clustered paired bootstrap** (never naive CLT or flattened `N*K` trials). Keep `API`, `subscription` (`"unknown"` quota unless exposed), and `local` cost ledgers strictly separate.
  - **Modeled break-even (planning hypothesis, pending Harbor validation):** Cross-bucket delegation wins past ~4–5 turns (~100+ LOC), while trivial 1–2 turn fixes and same-provider `claude -p` (under reported 1.8x drain) lose on latency/cost.

---

## 7. Part 3 Findings: Rust Stack, Native Desktop UI, Blind Review, & Vibe-Coder UX

### Rust `v0.1` Stack (3-Report Consensus)
- **Two-Crate Workspace (`bellhop-core` + `bellhop-cli`):** Separates pure logic (`GitRunner`, `verify`, `test_normalizer`, `check_claims`, `handoff`, `doctor`) from the CLI binary so `v0.3` hooks/MCP and `v2.0` Desktop App link `bellhop-core` directly in-process with zero rewrites.
- **Zero-C Default Build Invariant:** Avoid `git2` (`libgit2`/OpenSSL C builds + `RUSTSEC-2026-0183`) and avoid C-backed `tree-sitter-*` grammars in default dependencies (breaks Windows contributors without MSVC C++ Build Tools).
- **Hardened Native `git` CLI Wrapper (over `git2` and full `gix`):** Mirror `Worktrunk` by calling installed `git` with inline `-c core.quotepath=false -c core.longpaths=true -c gc.auto=0 -c maintenance.auto=false`, `LC_ALL=C`, `GIT_TERMINAL_PROMPT=0`, `-z`/`--porcelain=v2`, and `dunce::canonicalize()` (never raw `std::fs::canonicalize()`, which leaks `\\?\` UNC prefixes on Windows). Use 3-arg `git update-ref -m <msg> <ref> <new> <old>` for CAS merges in `v0.2`.
- **Core Crates & Security Floors:**
  - CLI & Output: `clap` (derive), `anstream`.
  - Config & Schema: `serde`, `toml`, `toml_edit`, `serde_ignored` + `strsim` (typo hints); avoid `basic-toml` (`RUSTSEC-2026-0374`); include `schema_version = 1` from day one.
  - Test Normalization: `quick-xml >= 0.42` streaming pull `Reader` (clears `RUSTSEC-2026-0194` & `RUSTSEC-2026-0195`) + `serde_json` (`pytest --junitxml`, `vitest`/`jest` JSON, `go test -count=1 -json`, `cargo nextest` JUnit + `cargo test --doc`).
  - Process & Locks: `process-wrap` (`ProcessGroup::leader` on Unix, Win32 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` via `windows-sys` on Windows) + `std::fs::File::lock` (Rust 1.89+).
  - Modular AST Inspection (`AstAnalyzer` trait): Keep hard blocks deterministic (SHA/diff/test-execution/protected-paths/unicode/runner-tampering) and AST heuristics modular/advisory (`oxc_parser` for JS/TS behind optional/pure-Rust feature; lexical + optional/pinned Python parser without unstable `--git` Ruff deps).
  - Release Pipeline: `cargo-dist` (`msvc-crt-static = true` strictly on Windows release target so clean PCs don't hit missing `VCRUNTIME140.dll`, plus GitHub Attestations; plan SignPath/Azure signing + Apple notarization ahead of `v2.0`). Optional `maturin` (`bindings = "bin"`) for PyPI/`uvx` if requested.

### `v2.0` Native Desktop UI Trade-Off (No Browser Tab)
- **ChatGPT & Perplexity Verdict -> `Tauri v2`:** Native desktop OS window (`WebView2` / `WKWebView` / `WebKitGTK` + in-process `bellhop-core` Rust backend, no browser launch or localhost server), giving mature diff text selection, copy, CJK IME, and accessibility out of the box—requiring explicit Linux `WebKitGTK` GPU/Wayland testing.
- **Google Verdict -> `GPUI + gpui-kit` (with `Iced 0.14+` fallback):** Pure-Rust GPU rendering with fast 100k-line diff scrolling and zero WebView, gated behind a 1-week Linux/Windows stability and `AccessKit` accessibility spike due to pre-1.0 upstream `gpui` semver churn.
- **Resolution:** `bellhop-core` stays UI-agnostic in `v0.1`–`v1.0`, deferring the `Tauri v2` vs `GPUI`/`Iced` choice until `v2.0` after `v1.0` contracts freeze.

### Anti-Echo-Chamber Blind Review (`MARCH` Isolation Contract)
- **Hide from Reviewer B:** Worker chat/chain-of-thought, worker PR prose/`SUMMARY.md`, added code comments/docstrings (stripped via AST/diff), worker self-reported test claims, and worker model/provider identity.
- **Show to Reviewer B:** Hash-locked human task spec + anti-goals, raw `git diff <base>..HEAD` + base-commit `.bellhop.toml`, host-generated Truth Gate witness receipt, touched risk surfaces, and quote-first adversarial prompt (explicit `FLAG_SPEC_CONTRADICTION` exit).
- **Sprawl & Human Docs:** Quarantine/flag unrequested `*SUMMARY*.md` / `*REPORT*.md`; render plain-English `WORK_LOG.md` / `docs/adr/NNNN-*.md` from structured data anchored with `verified_at: <sha>` + `path::symbol` verified by `check_claims` (`UNTOUCHED | LINE_SHIFTED_ONLY | STALE`), explicitly distinguishing verified symbol existence from human rationale.

### Vibe-Coder Zero-`/command` UX & Pre-Flight Gap Check
- **Situation-Aware Surfacing (Google `arXiv:2605.06717` + Bayes `<= 0.1%` Hard-Block FPR):**
  - *Tier 1 (Hard Block, `<= 0.1%` FPR):* Deterministic failures only.
  - *Tier 2 (Ambient Digest):* Natural boundaries (`Stop`, `PreCompact`, post-commit) with "1-click Mute rule for this repo".
  - *Tier 3 (Stay Silent):* Default on clean/mechanical turns.
- **3-Stage Pre-Flight Gap Check (`bellhop-ai preflight`):**
  - *Stage 0 (<5 ms, 0 tokens):* Silent on clear/mechanical prompts (`"run tests"`, named files/symbols).
  - *Stage 1–2 (only on broad/risky prompts):* Ask **at most 3 questions all at once** with concrete defaults + 1-line Anti-Goals boundary, saving `.bellhop/active-spec.json`.

### Live Registry & Binary Name Verification (2026-12-08)
- Live HTTP checks returned **`404`** (unoccupied at check time) for `bellhop-ai` across `crates.io`, `bellhop-ai-core` on `crates.io`, `PyPI`, `npm`, and `github.com/bellhop-ai`.
- **Binary `$PATH` Collision Catch:** PyPI's `bellhop-py` (Sep 2026) and Acoustic Toolbox both install an executable named `bellhop`, and `bh` is taken on PyPI. Ship the primary executable as **`bellhop-ai`** to avoid `$PATH` collisions. (Registry 404 is not trademark clearance; unrelated SMB hospitality services use "Bellhop AI".)
