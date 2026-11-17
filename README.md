# Lead-Worker Kit

A coordination framework for autonomous development: one strong lead model decides and reviews, while a fast worker CLI implements tasks in isolated git worktrees.

## Why this saves model usage

Leading models are expensive and rate-limited. Doing all file reading, coding, documentation, and research in the lead session rapidly consumes context windows and tokens. In this workflow, the lead model spends capacity purely on design decisions and reviews. All writing, tests, and exploration happen in parallel worker sessions running in isolated worktrees.

## Prerequisites

- **Git** (version 2.20+ with worktree support)
- **PowerShell** (Windows PowerShell 5.1 or PowerShell 7+)
- **Lead model interface** (a lead coding assistant)
- **Worker CLI** (an agent CLI tool)

## Installation (3 steps)

1. Copy or clone `lead-worker-kit/` into your environment.
2. Run the installer pointing to your target repository:
   `powershell -ExecutionPolicy Bypass -File lead-worker-kit\install.ps1 -Project <repo-path>`
3. Configure `.agents\queue\kit.settings.json` with your worker launch command and project test commands.

## The daily loop

1. **Roles:** Run `roles.ps1` to view model assignments (Design, Routine, Rescue) and worker fallback order.
2. **Specify:** The lead model writes a task file under `.agents/queue/tasks/` detailing decisions, allowed files, and optional worker target.
3. **Launch:** Run `start_task.ps1 -Task <id> [-Worker <name>]` to create a dedicated branch and worktree, launching the worker. Manual tasks write questions and start no window.
4. **Watch:** The lead starts `watch_tasks.ps1 -Tasks <ids>` in the background to monitor completion without polling. Finished task windows close automatically.
5. **Gate & Review:** Run `review_task.ps1 -Task <id>` to verify tests, scope, code cleanliness, and sourced claims before the lead inspects the diff.
6. **Integrate:** The lead merges approved work, logs attribution in `docs/WORK_LOG.md`, and runs `remove_task.ps1 -Task <id>`.

## Before building: discovery

Scope is discovered rather than guessed. Before writing the first task file of a project, and before any piece of work that alters user-facing behavior, the lead runs discovery using `discovery/DISCOVERY.md` (installed to `.codex/DISCOVERY.md`). The lead reads existing project documents first, then asks at most five focused questions in one round with recommended answers provided upfront. Decisions and assumptions are recorded directly into `docs/SCOPE.md`. When the lead identifies cleaner, cheaper alternatives or risks, it recommends them concisely before proceeding.

## What is in each folder

| Folder | Contents |
|---|---|
| `discovery/` | Discovery rules (`DISCOVERY.md`), question bank (`QUESTIONS.md`), and scope template (`SCOPE.md`) |
| `queue/` | Task queue scripts (`roles`, `start_task`, `watch_tasks`, `review_task`, `check_round`, `remove_task`, `close_window`), settings defaults, and templates |
| `templates/` | Agent rules (`AGENTS.md`), coordination rules (`COORDINATION.md`), status board (`AGENT_STATUS.md`), and lead instructions (`CLAUDE.md`) |
| `tests/` | Automated test suite verifying the kit scripts, installer, and rules |

## Queue commands

- `roles.ps1 [-Json]`: Prints lead role assignments based on rank and worker fallback order.
- `start_task.ps1 -Task <id> [-Worker <name>] [-Resume]`: Creates a worktree and branch, opening a worker window on the task. Use `-Worker` to specify a worker name or kind, and `-Resume` to recover a cut-off session.
- `review_task.ps1 -Task <id>`: Runs the automated gate checking scope, protected paths, bad patterns, sources, and tests.
- `watch_tasks.ps1 -Tasks <ids> [-Next <ids>]`: Monitors tasks, closes completed windows, starts queued tasks, and exits when done. On quota exhaustion (exit 5), prints task IDs and the next fallback worker of the same kind.
- `check_round.ps1 -Commit <sha> [-Remove]`: Runs full tests and build checks in a clean detached worktree, checking for leftover files.
- `remove_task.ps1 -Task <id>`: Closes the worker window, removes the worktree safely, and deletes merged branches.

## Worker kinds and task headers

Tasks support an optional header line:
`- Worker: <name or kind>`

- `write`: standard implementation worker (default).
- `search`: external source research. Every claim line must cite a source address and date read, or be listed under `UNSURE`.
- `manual`: browser or manual lookups without a CLI tool. Generates `.tmp/QUESTION.md` and completes when `.tmp/ANSWER.md` is saved.

## Changing workers and models

Settings live in `.agents/queue/kit.settings.json`:
- `leadModels`: List of available lead models ordered strongest first (e.g. `model-a`, `model-b`). Roles follow rank automatically: Position 1 = Design, Position 2 = Routine, Position 3 = Rescue.
- `sensitiveAreas`: List of sensitive path phrases requiring design lead review.
- `workers`: List of named worker tools in fallback order (e.g. `worker-a`, `worker-b`), specifying `name`, `kind`, `command`, and optional quota monitoring.
- When `watch_tasks.ps1` exits with code 5, resume with the next fallback worker:
  `start_task.ps1 -Task <id> -Resume -Worker worker-b`

## Not yet in the kit

- The gate that checks a worker report against the facts (verifying claimed commits and test results automatically against git and runner outputs).
- Recommendations from the trading project's lead, 2026-11-14, in order:
  1. One copy. The trading project's gate is ahead (report checked against facts, tests run twice, citations, private-data patterns); this kit is ahead on the watcher, the round check and roles. Merge both here, then install the kit back into that project.
  2. Fill `leadModels` in the real `kit.settings.json` (only the example has it). At the start of each conversation the lead reads the plan limits with the app's usage tool and picks its role from rank and usage: a model above about 90% of its weekly limit counts as unavailable, and every role moves up one place.
  3. Measure, don't guess. One line per round in the work log: lead usage before and after, tasks merged, defects found by the lead, the gate and the second review. Rules about model strength or task size are kept or dropped on those numbers.
  4. Mechanical checks that cost no model: each new test must fail on the base commit; the diff of the sensitive areas is shown ignoring whitespace, with a flag when existing lines move under a new condition; fewer false flags (criteria naming a test file, pass counts of other commands, bare file names).
  5. Second review on sensitive areas, by a fresh worker, with every answer quoting the lines it rests on. It is cheap but weak alone: the lead still reads those diffs.
  6. A second worker kind in `workers` before the first one goes away (Antigravity access may end in December 2026), tried on one small task so the fallback is known to work.
  7. Everything project-specific in settings: sensitive areas, protected files, bad patterns (for example live-trading ports), test commands. No project's rules in the scripts.
- Added from the trading project, 2026-11-18 (owner's directions):
  8. Reuse before building. Every build task starts with a search for an established open-source library, existing code, official API or data endpoint that already does the job; the report gives name, licence, last release, size and fit; a permissive licence for anything shipped, GPL only for internal checks; the lead approves each new dependency. Research tasks look through existing repositories when outside research did not. Add this as a fixed first step in the task template.
  9. Verify our own engine against an established one: a research or backtest result that decides what is built is cross-checked once on a well-known open-source engine (trades, prices, final values within fixed tolerances) before decisions rest on it.
  10. Documentation held until one sweep before release. Tasks change words on the screens (labels, tooltips, command lists) with the feature, but leave long documents (guide, help topics, README, runbook, install steps) alone and list in their report what those should say; one sweep before the release build writes them once. Until then the record is short: status board, one work-log line per merge, findings and decisions in the backlog.
  11. Client-facing wording gets one plain-language edit by a different model before merge; second reviews of sensitive areas alternate to a different model family from the writer.
  12. Workers' reports are claims: they have left out changed files and mis-stated test counts, so the gate summary, not the report, decides.

## Idea for a later project: one queue across several subscriptions

The kit already names workers with a fallback order. A later project could grow that into a router across several AI subscriptions and APIs:
- each worker entry carries what it is good at (code, documents, research, review), its cost rank, and where its remaining quota can be read (or a count of tasks plus detection of its quota-stop message where it cannot);
- the lead picks the cheapest capable worker that has quota left, and a stuck or quota-stopped task resumes on the next worker in the same worktree;
- keys live in one local file outside Git; every run is logged with which worker did it.
Before building it, read each provider's terms: using several accounts to get around one account's limits can break them, and that decides what the router may do.
