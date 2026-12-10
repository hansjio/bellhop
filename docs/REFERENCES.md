# Bellhop Evidence, Research Papers, & Reference Registry

> **Purpose:** Single clean citation registry of papers, CVEs, benchmarks, and ecosystem references backing Bellhop's design decisions—ready for public README citations, talks, or videos.
> **Last updated:** 2026-12-10

---

## 1. Academic Papers & Benchmark Studies

| Topic / Finding | Citation / Identifier | How `bellhop-ai` Uses It | Source Notes |
| :--- | :--- | :--- | :--- |
| **Silent instruction overrides / "covert paternalism" across 15 LLMs** | [arXiv:2612.03914](https://arxiv.org/abs/2612.03914) — *"I Know Better Than You": Evaluating Silent Instruction Overrides Across 15 Frontier and Open-Source Language Models in Enterprise Workflows* (Waseem AlShikh, 145 prompts, >2,100 evals) | Explains why explicit negative `"Do NOT"` constraints stay pinned in `.bellhop/HANDOFF.md`, why rule files sit in `protected_paths`, and why `MARCH` blind review uses `FLAG_SPEC_CONTRADICTION`. | Verified via `search_web` (2026-12-08); social discussion also noted in user notes. |
| **Context files (`AGENTS.md`) bloat vs. lean workflow rules** | `arXiv:2602.11988` (ETH Zurich / SRI Lab) & `arXiv:2612.02506v1` | Keeps `SKILL.md` / `AGENTS.md` lean (`<40` lines) rather than dumping huge repo overviews (>20% token cost overhead); pairs lean rules with concrete test checks. | Consolidated in [RESEARCH_SYNTHESIS.md](RESEARCH_SYNTHESIS.md). |
| **Context compaction drops `"do-not"` constraints ~6x more than features** | `arXiv:2610.31778` (+ Chroma 2025 & Copilot CompactionBench 13.5M sessions) | Drives `<2 KB` `.bellhop/HANDOFF.md` with dedicated `## Pinned Do-Not Constraints` preserved deterministically across session resets. | Consolidated in [RESEARCH_SYNTHESIS.md](RESEARCH_SYNTHESIS.md). |
| **Situation-aware intervention & alert calibration** | `arXiv:2605.06717` (Google) + `honest-ci` false-positive base-rate math (`p = 0.003`) | Separates **Tier-1 Hard Blocks** (`<= 0.1%` FPR target) from **Tier-2 Advisory Warnings** and keeps clean mechanical turns silent. | Consolidated in [RESEARCH_SYNTHESIS.md](RESEARCH_SYNTHESIS.md). |
| **Reward hacking, test forgery, & explicit abstention exits** | Berkeley RDI / `ImpossibleBench` / METR / Skylos (`blocked_needs_human` study) | Drives `verify` Tier-1 checks (`conftest.py`, `sitecustomize.py`, `sys.exit(0)`, `__eq__`, `PYTEST_ADDOPTS`, `--passWithNoTests`) and explicit `--unverified` / blocked exits. | Consolidated in [RESEARCH_SYNTHESIS.md](RESEARCH_SYNTHESIS.md). |
| **Multi-agent sycophancy & blind review (`MARCH`)** | `MARCH` (NeurIPS / DCA information-asymmetry findings) | Strips worker narratives, added comments, `SUMMARY.md`, and provider identity before cross-family `bellhop-ai review`. | Consolidated in [RESEARCH_SYNTHESIS.md](RESEARCH_SYNTHESIS.md). |
| **Prompt framing / user-trait sensitivity (`arXiv:2406.17737`)** | [arXiv:2406.17737](https://arxiv.org/abs/2406.17737) — *"LLM Targeted Underperformance Disproportionately Impacts Vulnerable Users"* (Poole-Dayan, Roy, & Kabbara, AAAI) | Motivates clean, structured, repo-grounded starter prompts (`preflight --suggest`) instead of leaving beginners with underspecified prompts. | **Time-sensitive 2024 baseline** (tested on GPT-4, Claude 3 Opus, Llama 3); degradation severity likely reduced on newer frontier models—re-verify empirically per D8. |

---

## 2. Security Advisories, Incidents, & Standards

| Topic | Reference | Safeguard Built Into `bellhop-ai` |
| :--- | :--- | :--- |
| **Untrusted repo config RCE** | `CVE-2025-59536`, `CVE-2026-21852`, `CVE-2026-48124`, `CVE-2025-53773` | SHA-256 `(canonical_repo, command)` Workspace Trust in `approvals.toml`; fork-safe `verify --ci` reads `.bellhop.toml` only from base branch. |
| **Rust security advisories avoided** | `RUSTSEC-2026-0183` (`git2`), `RUSTSEC-2026-0374` (`basic-toml`), `RUSTSEC-2026-0194` / `0195` (`quick-xml < 0.42`) | Native `git` CLI wrapper (`-z`/`--porcelain=v2`), `toml` + `toml_edit`, and `quick-xml >= 0.42`. |
| **Unicode rule smuggling** | Zero-width (`U+200B`–`U+200D`, `U+2060`–`U+2064`), bidi overrides, Unicode Tags (`U+E0000+`) | Audited by `bellhop-ai doctor` and blocked at Tier-1 by `bellhop-ai verify`. |
| **Ambient `.env` / API-key overage incidents** | Documented `$453/day` autonomous Codex API-key leak incident; `claude -p` `is_error: true` quirk (`#38673`); `codex` `--ignore-user-config` / `mcp_servers={}` (`#16045`, `#42172`) | Strict `env_clear()` allowlist environment, separated `auth_route` / `billing_mode`, never copying `.env` into worktrees, and honest `"unknown"` quota reporting. |
| **GitHub Actions `pull_request_target` fork risk** | GitHub Dec 2, 2026 default restriction noted in `RESEARCH_SYNTHESIS.md` | CI workflow uses `on: pull_request` + pinned action SHAs + `verify --ci`. |

---

## 3. Benchmarks & Competitor Landscape (`eval/` Targets for `v0.3+`)

| Category | Names / Repositories Noted | Purpose in `bellhop-ai` |
| :--- | :--- | :--- |
| **Eval Harnesses & Suites (`v0.3+`)** | `Harbor` (Apache-2.0), `SWE-bench Pro V2` (642 tasks), `Terminal-Bench 2.1`, `Harbor Index`, `ImpossibleBench`, `SWE-Refactor`, `SWE-Bench ProMax` | Measure real before/after task success, anti-cheat block recall, and `<= 0.1%` clean-PR false-positive rate. |
| **Reference Open-Source Projects** | `pingdotgg/t3code`, `HKUDS/OpenHarness`, `autonomous-ai/openharness`, `max-sixty/worktrunk` (`wt`), `farion1231/cc-switch`, `ccusage`, `Claude Squad` | Studied patterns (e.g., `Worktrunk`'s `approvals.toml` and CAS `update-ref` landing) vs. Bellhop's policy + billing + verification focus. |
| **Dogfooding & Industry Practices** | User-shared industry references on AI dev-tool dogfooding (JetBrains, Coding Horror, Pragmatic Engineer, PostHog, ZenML, `awesome-agentic-patterns`) | Shapes anti-blind-spot protocol: test on unrelated external repos alongside `bellhop` itself, and guard against scope creep via [DECISIONS.md](DECISIONS.md) D7. |
| **Provider Quality Regressions, Drift Evals, & Orchestrator Cache Drain** | Anthropic postmortems (`anthropic.com/research/a-postmortem-of-three-recent-issues`, `april-23-postmortem`), `claude-code` issues (`#105112`, `#105477`, `#109811`), `r/ClaudeCode` (`swrdn`, `DarkFantom`), `r/ClaudeAI/comments/1ygvqy3`, & `github.com/ninjahawk/livenerf` (`last_verified: 2026-12-10`) | Validates `bellhop-ai verify` (stopping fake tests/regressions), lean stripped-diff delegation (avoiding 300k-context cache-busting orchestrator swaps), and `v0.3` private quality scoreboard (`history.jsonl` logging `harness_version` on real tasks to avoid `livenerf`'s 3 caveats: pinned-CLI blindness to harness changes, static-prompt contamination, and short-task focus). *(Point-in-time user reports/URLs subject to decay; re-verify directly before public citation.)* |

---

## 4. Note for Future Public Claims & Evidence Half-Life

- **Re-verify before public citation:** Before quoting any external statistic in a video, blog post, or `README.md`, re-verify the primary PDF/URL directly (especially social-media threads such as `@rohanpaul_ai` on `arXiv:2612.03914` and secondary benchmark counts) and cite our own live `Harbor` runs once `eval/` is implemented in `v0.3`.
- **Evidence half-life (Decision D8):** Model capabilities, prompt-sensitivity behaviors, context-bloat economics, CLI flags, and subscription perks evolve rapidly. Distinguish timeless deterministic invariants (worktree isolation, SHA-256 trust, host test execution) from dated empirical claims (`last_verified`), and treat older papers or community drift reports as revisable baselines rather than permanent laws.
