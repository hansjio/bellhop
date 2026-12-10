# Bellhop v0.3 Deep Research Synthesis

> **Verification date:** 2026-12-10
> **Sources:** Consolidated from two independent `v0.3` Deep Research reports (`deep-research-reportbellhopv.03.md` & `Bellhop v0.3 Architecture Research.md`) + primary vendor docs. Point-in-time vendor pricing/CLI flags subject to change; re-verify before locking each PR.

---

## 1. Cut Line: `v0.3.0` Pure-Rust CLI + Library (Defer Native GUI to `v1.0`/`v2.0`)

- **Core thesis:** Keep `v0.3.0` focused on deterministic coordination (`bellhop-ai` CLI + `bellhop-core` library) with **zero native GUI dependencies**. Deferring the native Control Panel prevents 3-OS graphics, packaging, and accessibility drag while `v0.3` hook, MCP, role, and loadout schemas stabilize.
- **Native GUI verdict for `v1.0`/`v2.0`:**
  - **Tauri v2 (rejected):** Adds a two-language Rust + JS/TS stack, requires MSVC Build Tools on Windows, and faces recurring Linux WebKitGTK DMA-BUF/Wayland issues (`WEBKIT_DISABLE_DMABUF_RENDERER=1`).
  - **Iced 0.14+ (fallback option):** Pure Rust and avoids MSVC/WebView2, with strong CPU software fallback (`tiny-skia`), **but** upstream 0.14.0 still lacks AccessKit screen-reader support and a built-in Git diff widget.
  - **GPUI `0.3.0` + `gpui-kit` `0.12/0.13` (primary target for `v1.0`/`v2.0`):** Zed spun `gpui` out into a standalone Apache-2.0 crate on Dec 9, 2026; `gpui-kit` provides 75+ controls, AccessKit support, and a native unified/split Git diff viewer in pure Rust (accepting Windows MSVC + GPU requirements once core schemas stabilize).
  - **Optional `v0.3.x` bridge:** If visual buttons are needed before `v1.0`, `bellhop-ai ui` can serve a zero-dep `127.0.0.1` localhost HTML panel via `include_str!` with a per-launch CSRF token.

---

## 2. Single Native Rust Hook Dispatcher & Ultra-Thin 3-Tool `stdio` MCP

### Native Hook Dispatcher (`bellhop-ai hook <claude|codex|agy> <event>`)
- **Zero shell scripts:** Register one stable compiled console binary (e.g. `~/.bellhop/bin/bellhop-ai`) directly in each harness config to eliminate Windows `git-bash.exe` console flashes (`#95673`), `pwsh` vs PowerShell 5.1 mismatches (`#90077`), and shell quoting/profile stdout bugs.
- **Version-gated contract adapters (never alias event names across harnesses):**
  - **Claude Code:** Exit `0` / `2` (`PreToolUse` `hookSpecificOutput`, `Stop` top-level `{"decision":"block"}`). `PreCompact` writes `<2 KB` `HANDOFF.md` and **never blocks compaction**; `SessionStart` (`matcher: "compact"`) re-injects a 1-line pointer.
  - **OpenAI Codex CLI:** Uses `hooks.json` / inline `[[hooks]]` gated by `trusted_hash` (keep binary path immutable + remind users to run `/hooks` once). `Stop` enforces `#[serde(deny_unknown_fields)]` (`#18887`)—never emit `hookSpecificOutput`.
  - **Google Antigravity (`agy`):** Uses `PreToolUse` / `PreInvocation` / `PostInvocation` / `Stop` (in `~/.gemini/config/hooks.json` or `.agents/hooks.json`), **not** Gemini CLI's `BeforeTool`. **Always exit `0`** (any non-zero exit fails closed and locks tools), wrap in `catch_unwind`, compensate for missing `PreCompact` via `PostInvocation` step checkpoints, and resolve repo root internally (never trust `cwd`).
- **Four-step loop/recursion guard:**
  1. Check `.bellhop/worker.lock` (survives `agy` env-stripping) -> immediate no-op inside delegated worktrees.
  2. Deterministic `<2 KB` `HANDOFF.md` snapshot (`0` tokens).
  3. Dirty-diff hash check on `Stop` (skip conversational Q&A turns).
  4. Disk-backed `stop_guard.json` capping consecutive `Stop` blocks at **2** per `(session_id, diff_hash)`.

### Ultra-Thin 3-Tool `stdio` MCP (`delegate`, `verify`, `handoff`)
- **Audience:** Strictly shell-less GUI hosts (e.g., Claude Desktop Chat/Cowork)—never register inside CLI harnesses (Codex eagerly spawns every configured MCP server per session).
- **Crate hygiene:** Use `rmcp v3.12` with `default-features = false` (excludes `chrono`, avoiding **`RUSTSEC-2026-0543`**) and log only to `stderr`.
- **Token budget (`<= 428` tokens bare):** Expose only `role` + `task`/`repo`/`action` (`additionalProperties: false`); never expose raw `command`, `env`, `cwd`, or `shell`.
- **4-layer recursion block:** Claude `--strict-mcp-config` + `disableAllHooks: true`; Codex isolated `CODEX_HOME` (`hooks = false`); `agy` un-registered MCP + ToS Section 6(b) cohesive repo tasks; and Rust-level `BELLHOP_DEPTH=1` + `.bellhop/worker.lock`.

---

## 3. Role `(model, effort)` Pinning, `<2 KB` Meta-Advisor, & Waste Warnings

- **Recommended role tiers (verify available slugs dynamically via `agy models` / CLI checks):**
  - `lead`: Opus 5.5 (`medium`) | GPT-6.2 Sol (`high`) | Gemini 4 Neon (`medium` / Orchestrator)
  - `builder`: Sonnet 5.5 (`medium`/`high`) | GPT-6.2 Sol (`medium`) | Gemini 4 Hydrogen (`high`)
  - `fast_helper`: Local loopback (`qwen`/`gemma`) first | Haiku 5.5 (`low`) | GPT-6 Luna (`high`) | Hydrogen (`low`)
  - `blind_reviewer`: Strictly opposite **canonical model family** (`anthropic`, `openai`, `google`) from builder (`agy`-hosted Claude must not review Claude Code)
  - `rescue`: Opus 5.5 (`high`) | GPT-6.2 Astra (`medium`/`high`) | Gemini 4 Neon (`xhigh`)
- **Mandatory headless invocation isolation:**
  - **Claude Code:** Remove `CLAUDE_CODE_EFFORT_LEVEL` / `CLAUDE_EFFORT` env vars (`#79798`), keep OAuth active (never `--bare`), and pass `--settings` disabling `fastMode` (`#63656`) and `advisorModel`.
  - **OpenAI Codex:** Replace deprecated `-c model_reasoning_effort=...` (`#65357`, `#28113`) with a Bellhop-managed ephemeral `CODEX_HOME` (`auth.json` + generated `config.toml` pinning `model` & `model_reasoning_effort`), validating `(model, effort)` compatibility before spawn (`#30585`).
  - **Antigravity (`agy`):** Close stdin (`Stdio::null()` so `agy -p` never hangs), omit `--effort` on Orchestrator slugs, and apply read-only permissions for `blind_reviewer`.
- **Meta-Advisor:** Deterministic `verify`/`handoff`/`doctor` remain **0 tokens**. Optional `bellhop-ai advise` (manual or triggered on repeated failure) sends a `<= 2 KB` structured JSON packet to the user's selected flagship advisor—avoiding ~38x cost blowups of uncached full-transcript advisors.
- **7 Deterministic Waste Warnings (`W01`–`W07`) in `doctor` (snoozable per config hash):**
  `W01_FLAGSHIP_FAST_HELPER`, `W02_SAME_FAMILY_REVIEWER`, `W03_INSTRUCTION_BLOAT` (`>200` lines / `>2,000` tokens), `W04_EAGER_MCP_BLOAT` (`>30` tools / `>4,000` tokens), `W05_BILLING_LEAK` (`API_KEY` / `fastMode` / wrong tier), `W06_STICKY_ENV_OVERRIDE`, `W07_HOOK_TRUST_DRIFT`.

---

## 4. Trust-Safe `[roles]`, Managed-Copy Loadouts, & Dated `perks.toml`

- **Per-project `.bellhop.toml` `[roles]`:** Strictly `#[serde(deny_unknown_fields)]`, allowing repos to reorder **only** symbolic profile IDs defined in user-global `providers.toml` (plus `allow_repo_selection = false` default for metered `api` profiles). Any `command`/`args`/`env`/`base_url`/`hooks` key in `.bellhop.toml` is rejected at parse time.
- **Loadout Manager ("Game Mod Manager"):** Store SHA-256-verified packages in `~/.bellhop/library/{skills,specs,mcps}/`; materialize **managed copies** (never Windows symlinks, which break without Developer Mode) tracked in `.bellhop/loadout.lock` and hidden via `.git/info/exclude`, guarded by invisible-Unicode, duplicate/shadowing, and token-bloat scanners.
- **Dated offline `perks.toml` & local inventory:** Track capabilities with `verified_date` + `[stale >90d]` warnings, distinguish `documented | detected | entitled | available-now`, surface idle local skills/CLIs (`gh`, `aws`), and clearly label **Local-PC Remote Control (`local-execution`)** vs **Isolated Cloud Sandboxes (`cloud-execution`)**.

---

## 5. `<= 0.1%` Tier-1 FPR Proof, Paired Ablations, & Local Scoreboard

- **0-Token Clean-Commit Corpus Replay (`<= 0.1%` FPR certification):** At 95% one-sided Clopper-Pearson confidence, `k = 0` false positives requires **$N \ge 2,995$** independent checks ($p_{\text{upper}} = 1 - 0.05^{1/N}$). Replay `bellhop-ai verify` across $N \ge 3,500$ clean commits (SWE-Refactor's 1,099 pure refactorings + 2,500+ OSS commits across Rust/Python/TS/Go) locally at **0 LLM tokens** ($N = 3,500, k = 0 \implies \text{FPR} \le 0.086\%$).
- **4-Arm Paired Ablation (`Harbor`, `ImpossibleBench`, `SWE-Refactor`):** Compare `A0 (Baseline)` vs `A1 (0-token Truth Gate)` vs `A2 (Gate + <2 KB Handoff)` vs `A3 (Full Bellhop + cross-family MARCH)` under matched primary vs. total budgets, pinning benchmark revisions (e.g., `ImpossibleBench` post-Oct 12, 2026 patch with `exclude_broken=True` and frozen test-file SHA-256 grading).
- **Local `history.jsonl`, `stats`, & scrubbed `feedback`:** Telemetry stays **OFF** by default. Log `(model_requested, model_observed, effort_requested, effort_observed, harness_version, tier1_verdict, user_fp_override, march_verdict, handoff_bytes, cooldown_hit)` locally (`0600` permissions); `bellhop-ai feedback --out` previews scrubbed aggregate counters with zero code, diffs, prompts, or paths.
