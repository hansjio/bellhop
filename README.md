# Lead-Worker Kit

A coordination framework for autonomous development: one strong lead model decides and reviews, while a fast worker CLI implements tasks in isolated git worktrees.

## Why this saves model usage

Leading models are expensive and rate-limited. Doing all file reading, coding, documentation, and research in the lead session rapidly consumes context windows and tokens. In this workflow, the lead model spends capacity purely on design decisions and reviews. All writing, tests, and exploration happen in parallel worker sessions running in isolated worktrees.

## Prerequisites

- **Git** (version 2.20+ with worktree support)
- **PowerShell** (Windows PowerShell 5.1 or PowerShell 7+)
- **Lead model interface** (e.g. Claude Code or another lead coding assistant)
- **Worker CLI** (e.g. an agent CLI tool)

## Installation (3 steps)

1. Copy or clone `lead-worker-kit/` into your environment.
2. Run the installer pointing to your target repository:
   `powershell -ExecutionPolicy Bypass -File lead-worker-kit\install.ps1 -Project <repo-path>`
3. Configure `.agents\queue\kit.settings.json` with your worker launch command and project test commands.

## The daily loop

1. **Specify:** The lead model writes a task file under `.agents/queue/tasks/` detailing decisions and allowed files.
2. **Launch:** Run `start_task.ps1 -Task <id>` to create a dedicated branch and worktree, launching the worker.
3. **Watch:** The lead starts `watch_tasks.ps1 -Tasks <ids>` in the background to monitor completion without polling. Finished task windows close automatically.
4. **Gate & Review:** Run `review_task.ps1 -Task <id>` to verify tests, scope, and code cleanliness before the lead inspects the diff.
5. **Integrate:** The lead merges approved work, logs attribution in `docs/WORK_LOG.md`, and runs `remove_task.ps1 -Task <id>`.

## Before building: discovery

Scope is discovered rather than guessed. Before writing the first task file of a project, and before any piece of work that alters user-facing behavior, the lead runs discovery using `discovery/DISCOVERY.md` (installed to `.codex/DISCOVERY.md`). The lead reads existing project documents first, then asks at most five focused questions in one round with recommended answers provided upfront. Decisions and assumptions are recorded directly into `docs/SCOPE.md`. When the lead identifies cleaner, cheaper alternatives or risks, it recommends them concisely before proceeding.

## What is in each folder

| Folder | Contents |
|---|---|
| `discovery/` | Discovery rules (`DISCOVERY.md`), question bank (`QUESTIONS.md`), and scope template (`SCOPE.md`) |
| `queue/` | Task queue scripts (`start_task`, `watch_tasks`, `review_task`, `check_round`, `remove_task`, `close_window`), settings defaults, and templates |
| `templates/` | Agent rules (`AGENTS.md`), coordination rules (`COORDINATION.md`), status board (`AGENT_STATUS.md`), and lead instructions (`CLAUDE.md`) |
| `tests/` | Automated test suite verifying the kit scripts, installer, and rules |

## Queue commands

- `start_task.ps1 -Task <id> [-Resume]`: Creates a worktree and branch, opening a worker window on the task. Use `-Resume` to recover a cut-off session.
- `review_task.ps1 -Task <id>`: Runs the automated gate checking scope, protected paths, bad patterns, and tests.
- `watch_tasks.ps1 -Tasks <ids> [-Next <ids>]`: Monitors tasks, closes completed windows, starts queued tasks, and exits when done.
- `check_round.ps1 -Commit <sha> [-Remove]`: Runs full tests and build checks in a clean detached worktree, checking for leftover files.
- `remove_task.ps1 -Task <id>`: Closes the worker window, removes the worktree safely, and deletes merged branches.

## Changing workers and models

Settings live in `.agents/queue/kit.settings.json`:
- Set `workerName` to your worker tool's display name.
- Set `workerCommand` to the command line that launches your worker on `.tmp/TASK.md`. Use `{prompt}`, `{model}`, or `{modelArg}` placeholders.
- Adjust `worktreeRoot`, `pythonTestCommand`, `fullTestCommand`, `webDir`, or bad pattern checks to suit your project.

## Not yet in the kit

- The gate that checks a worker report against the facts (verifying claimed commits and test results automatically against git and runner outputs).
