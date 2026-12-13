# Bellhop Architecture & Staged Blueprint (`v0.1` -> `v2.0`)

> **Status:** Active pure-Rust build (`bellhop-core` + `bellhop-cli`, binary `bellhop-ai`), with `v0.1`–`v0.3.1` shipped and `v0.4.0` Ranks 1–3 (`--rules-only`, reusable GitHub Action + 5-target releases + SARIF, versioned `verify --json` + JSON Schema + `explain`) landed on `main`. Locked decisions live in [`docs/DECISIONS.md`](DECISIONS.md) and research findings in [`docs/RESEARCH_SYNTHESIS.md`](RESEARCH_SYNTHESIS.md).

## 1. What Bellhop Is

**Bellhop** is **not** another AI IDE, chat wrapper, or OS kernel sandbox replacing Claude, Codex, Antigravity, or Cursor.

It is an open-source (MIT) **CLI-first AI coding sidecar, Truth Gate, and `<2 KB` session handoff tool** that works alongside whichever AI harness you already use:

1. **Zero-Token Deterministic Truth Gate (`v0.1`):** Never trust an AI worker claiming *"All tests pass!"* Local host-side verification checks real Git commits, diff scope, host-executed tests across ecosystems (`pytest`, `vitest`/`jest`, `go test`, `cargo nextest`), protected-path safety, runner tampering, and invisible-Unicode prompt injection before changes land.
2. **Pre-Flight Gap Check & Dual-Track Handoff (`v0.1`):** Catches missing acceptance checks or risky scope with at most 3 crisp questions (`preflight`), maintains a `<2 KB` repo-reconciled AI handoff (`.bellhop/HANDOFF.md`), and builds plain-English human logs (`WORK_LOG.md`, SHA-anchored ADRs verified via `check-claims`).
3. **Controlled Cross-Bucket Delegation & Billing Firewall (`v0.2`):** Coordinates user-assigned roles across separate subscriptions (`Claude`, `Codex`, `Antigravity`/`agy`, `Gemini CLI`), pay-per-token APIs, and local LLMs (`oMLX`, `Ollama`, `LM Studio`) inside isolated Git worktrees with allowlist environments and atomic CAS landing.
4. **Native Hooks, Thin MCP, & Empirical Benchmarks (`v0.3`):** Adds native harness hooks (`PreToolUse`, `Stop`, `PreCompact`, `BeforeTool`), an optional 3-tool `stdio` MCP (`delegate`, `verify`, `handoff`) for shell-less hosts, local metrics, opt-in Subscription Perks Advisor, and `Harbor` paired ablations (`eval/` in Python 3.12+).

## 2. Crate & Binary Architecture (D1–D2)

- **Workspace:** Two-crate **synchronous pure-Rust workspace**:
  - `bellhop-core`: UI-agnostic core library (`GitRunner`, config & Workspace Trust, Two-Tier Gate, polyglot test normalizer, preflight, handoff, `check-claims`, `doctor`).
  - `bellhop-cli`: Thin CLI binary shipped as **`bellhop-ai`** (avoiding `$PATH` collisions with existing `bellhop` tools).
- **Zero-C Default Build Invariant:** No mandatory C/C++ compiler dependencies on default features. Uses installed `git` via one hardened `GitRunner` (`dunce::canonicalize`, `LC_ALL=C`, `-c core.quotepath=false -c core.longpaths=true -c gc.auto=0 -c maintenance.auto=false`, `-z`/`--porcelain=v2`), `quick-xml >= 0.42`, `serde_json`, `toml`/`toml_edit` (`schema_version = 1`), and `process-wrap`/`windows-sys`.
- **Evaluation Separation:** Offline `Harbor` / `ImpossibleBench` benchmark harnesses remain in Python 3.12+ inside `eval/` in later stages, keeping the runtime sidecar pure Rust.

## 3. Staged Roadmap (`v0.1` -> `v2.0`)

### `v0.1` — Standalone Truth Gate, Pre-Flight, Handoff, & Doctor (Shipped)
1. **`bellhop-ai init` & Workspace Trust:** Minimal `.bellhop.toml` (`schema_version = 1`), respecting existing `AGENTS.md`/`SKILL.md`/`CLAUDE.md`, backed by user-local `~/.config/bellhop-ai/approvals.toml` SHA-256 command approval before running any repo-defined command.
2. **`bellhop-ai verify` (Two-Tier Gate):**
   - **Tier-1 Hard Blocks (`<= 0.1%` FPR target, exit code 2):** Missing/mismatched SHA, dirty worktree outside scratch, protected-path/rules tampering, host test non-zero exit or zero tests collected (`pytest` exit 5, `numTotalTests == 0`), banned skip flags (`--passWithNoTests`, `-k`, `|| true`), `conftest.py`/`sitecustomize.py`/`.pth` result-rewriting hooks, `sys.exit(0)`/`os._exit(0)` in tests, `PYTEST_CURRENT_TEST`/`sys._getframe` in `src/`, invisible Unicode/bidi/tag characters in rules files.
   - **Tier-2 Advisory Warnings (never block alone):** `skip`/`xfail`/`.only`, assertion-count drops, `assert True`, broad `except: pass`, mocks of unit under test, snapshot edits, lint ignores, comment/docstring phrasing.
   - **Polyglot Test-Proof Normalization:** `pytest` (`--junitxml` + out-of-repo nonce probe plugin scrubbing `PYTEST_ADDOPTS`), `vitest`/`jest` (`--ci --no-cache --json --outputFile`), `go test -count=1 -json`, `cargo nextest` JUnit + `cargo test --doc`, bypassing `turbo`/`nx` caches.
   - **Escape Hatch & CI:** Human-TTY-only `--unverified --reason ...` (persists `UNVERIFIED` audit trail, disabled in `--ci`), fork-safe `verify --ci` reading base-commit config.
3. **`bellhop-ai preflight`:** Stage 0–2 deterministic silence on clear mechanical prompts; asks at most 3 questions with defaults + 1-line Anti-Goals boundary on broad/risky prompts, writing `.bellhop/active-spec.json`.
4. **`bellhop-ai handoff` & `check-claims` / Human Digest:** `<2 KB` repo-reconciled `.bellhop/HANDOFF.md` + plain-English `WORK_LOG.md` and SHA-anchored ADRs checked against real repo paths and symbols (`UNTOUCHED | LINE_SHIFTED_ONLY | STALE`).
5. **`bellhop-ai doctor` & `selftest`:** Billing/API-key env leak audit, invisible-Unicode rules scanner, and sandboxed self-test proving local gate enforcement.
6. **Adversarial Cheat Regression Suite & Clean-Refactor FPR Suite:** Deterministic blocking of simulated deceivers alongside clean-refactor false-positive checks.

### `v0.2` — Cross-Bucket Delegation, Billing/MCP Firewall, & Safe Landing (Shipped)
- User-configurable role assignment (`Lead / Architect`, `Builder`, `Fast Helper`, `Blind Reviewer`, `Rescue`).
- `auth_route` + `billing_mode` firewall, minimal allowlist env, live MCP-canary isolation tests, explicit `"unknown"` quota reporting, cooldown + WIP commits, and user-controlled over-refusal switching.
- Short-path Windows worktrees (`<= 240` path guard), Win32 Job Objects / POSIX `killpg`, Tier-1 provider adapters (`claude`, `codex`, `agy`, local `oMLX`/`Ollama`/`LM Studio`), blind cross-family review (`MARCH` isolation), and atomic `bellhop-ai land` (`git update-ref` CAS + mandatory post-rebase re-verify).

### `v0.3` & `v0.3.1` — Hooks, Thin MCP, Scoreboard, Perks, & Stealth Init (Shipped)
- Native harness hooks (`PreToolUse`, `Stop`, `PreCompact`, `SessionStart`), optional 3-tool `stdio` MCP (`delegate`, `verify`, `handoff`), allowlist-only local stats (`history.jsonl`), `bellhop-ai feedback`, opt-in Perks Advisor, managed-copy Loadout Manager, `init --stealth` (`.bellhop/local.toml`), 0-token Clopper-Pearson `fpr-check`, and `Harbor` paired ablations (`eval/`).

### `v0.4` — Zero-Config Adoption, Reusable CI Action, & Machine-Readable API (In Progress)
- **Shipped (Ranks 1–3):**
  - Zero-config `bellhop-ai verify --rules-only` (no `.bellhop.toml` or Workspace Trust needed; explicitly reports incomplete verification).
  - Reusable GitHub Action (`action.yml`, `hansjio/bellhop@v1`) + 5-target prebuilt release binaries with `SHA256SUMS.txt` and build provenance attestations (`.github/workflows/release.yml`) + SARIF 2.1.0 inline PR annotations.
  - Versioned `verify --json` v1 contract (`$schema`, `schema_version`, `tool_version`, `exit_code`, `verification_complete`, enriched `GateFinding`), Draft 2020-12 JSON Schema (`schemas/verify-report.v1.schema.json` + `bellhop-ai verify --schema`), and `bellhop-ai explain <rule_id>` / `--list`.
- **Queued (Ranks 4–6):** Catch-rate benchmarks (Wilson CI) + broader multi-repo FPR, JS/TS (`oxc`) + Go rules + standard Git `pre-commit` hook, and declarative custom rules in `.bellhop.toml`.

### `v1.0` — Contract Freeze & 3-OS Certification
- Stabilize CLI flags, `.bellhop.toml` (`schema_version`), JSON receipts, and Windows/macOS/Linux CI release artifacts (`cargo-dist` with `msvc-crt-static = true` on Windows).

### `v2.0` — Native Desktop App (Explicitly No Browser Tab)
- Native OS window (`GPUI 0.3.0` + `gpui-kit` primary target, `Iced 0.14+` fallback; `Tauri v2` rejected per `D9`) linking `bellhop-core` directly in-process: zero-TOML 3-preset setup, Workspace Trust modal, Billing-Route badges, Live Activity monitor, Anti-Automation-Bias Diff Review Cards, and 1-click `<2 KB` handoff.
