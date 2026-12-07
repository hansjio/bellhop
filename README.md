# bellhop

An open-source (MIT) **AI coding sidecar & verification gate** (`MCP + CLI`) that works alongside whatever AI app you already use (`Claude`, `Codex`, `Antigravity`, `Cursor`, `Gemini CLI`, or local LLMs).

> **Project status:** Transitioning from v0 Windows PowerShell scripts (`queue/`, `install.ps1`) to Phase 1 (cross-platform Python 3.10+ CLI + `FastMCP` sidecar). See [`docs/BLUEPRINT.md`](docs/BLUEPRINT.md) for the full rebuild plan.

## Why bellhop

- **Stretch every usage bucket you already pay for:** Keep your strongest model focused on architecture, decisions, and review while delegating implementation, exploration, retries, and cross-checks to separate subscriptions (`Codex`, `Gemini`/`Antigravity`, `Claude`), cheap APIs, or a local LLM (`Ollama`, `LM Studio`, `oMLX`) — or lower tiers within a single subscription.
- **Never trust "All tests pass!" blindly:** Workers run inside isolated Git worktrees, and a **zero-token deterministic gate** verifies actual commits, diff scope, executed tests, new-test failure on the base commit, protected paths, and sourced research claims before changes land.
- **No harness lock-in:** bellhop augments your existing app instead of replacing it, while respecting each repo's own `AGENTS.md`, `SKILL.md`, and project settings.

---

## v0 PowerShell Kit (Legacy Reference in `queue/`)

The current v0 scripts in `queue/` are Windows PowerShell scripts proven on an earlier pilot project. They remain runnable while Phase 1 replaces them with cross-platform Python (`src/bellhop/`):

### Prerequisites (v0)
- **Git** (2.20+ with worktree support)
- **PowerShell** (Windows PowerShell 5.1 or PowerShell 7+)
- **Lead model interface** and **Worker CLI**

### Quick Install (v0)
1. Clone `bellhop/` into your environment.
2. Run the installer pointing to a target repository:
   `powershell -ExecutionPolicy Bypass -File bellhop\install.ps1 -Project <repo-path>`
3. Configure `.agents\queue\kit.settings.json` with your worker command and project test commands.

### Folder Overview (Current)

| Folder | Contents |
|---|---|
| `docs/` | Architecture blueprint & Phase 1 build plan (`BLUEPRINT.md`) |
| `discovery/` | Scope discovery guide (`DISCOVERY.md`), question bank (`QUESTIONS.md`), and scope template (`SCOPE.md`) |
| `queue/` | v0 PowerShell orchestration scripts (`roles`, `start_task`, `watch_tasks`, `review_task`, `check_round`, `remove_task`, `close_window`) |
| `templates/` | Starter coordination templates (`AGENTS.md`, `COORDINATION.md`, `AGENT_STATUS.md`, `CLAUDE.md`, `WORK_LOG.md`) |
| `tests/` | Automated suite verifying the v0 scripts, installer, and hygiene rules (`pytest`) |

### Engineering Lessons Carried Into Phase 1

Lessons distilled from v0 pilot rounds and architecture review:
1. **Separate versioned package:** Downstream projects pin releases and store repo-specific test commands, sensitive paths, and rules in project config rather than modifying core verifier files.
2. **Usage-aware roles:** Rank lead roles and worker fallback lists by capability and remaining limit; mark unmeasurable quotas as `"unknown"` rather than guessing.
3. **Mechanical checks first (0 tokens):** Verify new tests fail on the base commit, compare reported commits/files/test counts directly against git and test runner output, and ignore whitespace noise in sensitive diffs.
4. **Reuse before building:** Every build task checks existing repo helpers, official docs, and established permissive open-source packages before inventing custom code.
5. **Cross-family review & plain-language docs:** Have a different model family double-check sensitive diffs, keep long documentation concise until release sweeps, and measure rounds empirically via paired benchmarks (`Harbor` / `SWE-bench`).
6. **Respect provider terms:** Multi-provider routing is for coordinating tools and endpoints you legitimately hold; never hardcode credentials or private data into Git.

## License

MIT — see [`LICENSE`](LICENSE).
