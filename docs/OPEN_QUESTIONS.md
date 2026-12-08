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
- **GitHub repo name:** Keep **`bellhop`**.
- **Installable package & CLI binary:** **`bellhop-ai`** (`crates.io` / `PyPI` / `npm` / `$PATH`) to avoid collisions with existing `bellhop` tools.
- **README visuals & benchmarks:** Use Mermaid diagrams + real CLI examples for `v0.1`; add `Harbor` charts at `v0.3` and Desktop App screenshots at `v2.0` once real benchmarks and UI exist.

---

## 3. Parking Lot (Post-`v0.2` Ideas — Frozen Until Stopping-Point Gate Passes)

- Native harness hooks (`PreToolUse`, `Stop`, `PreCompact`, `BeforeTool`) and optional 3-tool `stdio` MCP (`v0.3`).
- Local allowlist metrics (`history.jsonl` / `stats`), `bellhop-ai feedback`, opt-in-only telemetry, and opt-in Perks Advisor (`v0.3`).
- `Harbor` + `ImpossibleBench` + `SWE-Refactor` paired benchmarks (`eval/`) and README benchmark charts (`v0.3`).
- Offline classical ML routing / risk-ranking calibration (`v0.3+`, only after real `Harbor` logs exist).
- Native Desktop App (`v2.0`).
