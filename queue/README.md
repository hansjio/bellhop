# Worker task queue

One task file per piece of work, in `tasks/`. Each runs in its own worktree on its own branch. The lead reviews every branch before anything is merged.

## Commands (PowerShell, from anywhere)

    powershell -ExecutionPolicy Bypass -File .agents\queue\roles.ps1 [-Json]
    powershell -ExecutionPolicy Bypass -File .agents\queue\start_task.ps1 -Task T01 [-Worker <name>] [-Resume]
    powershell -ExecutionPolicy Bypass -File .agents\queue\review_task.ps1 -Task T01
    powershell -ExecutionPolicy Bypass -File .agents\queue\watch_tasks.ps1 -Tasks T01,T02 [-Next T03,T04]
    powershell -ExecutionPolicy Bypass -File .agents\queue\check_round.ps1 -Commit <sha> [-Remove]
    powershell -ExecutionPolicy Bypass -File .agents\queue\remove_task.ps1 -Task T01

- `roles` prints current role assignments (Design, Routine, Rescue) based on model rank and workers in fallback order. Use `-Json` for JSON format.
- `start_task` opens a visible worker window in an isolated worktree and branch. `-Worker <name>` overrides the task header. `-Resume` restarts a cut-off session. For manual tasks, writes `.tmp/QUESTION.md` and starts no window.
- `review_task` is the automatic review gate: scope, protected files, known bad patterns, sources for search/manual claims, and tests.
- `watch_tasks` waits in the background without model usage, closes finished task windows, starts queued tasks, and wakes the lead when done. For manual tasks, exits 0 once `.tmp/ANSWER.md` exists. On exit 5 (quota exhausted), reports task IDs and the next fallback worker of the same kind.
- `check_round` runs the full test suite and web build checks on a clean detached worktree at the given commit.
- `remove_task` closes the worker window, removes the worktree safely, and deletes the branch if merged.

## Task header: Worker line

Each task file can specify:
`- Worker: <name or kind>`

Kinds:
- `write`: standard coding and implementation tasks (default if omitted).
- `search`: answers from external sources. Every claim line in the report must include a source address and date read, or be placed under `UNSURE`.
- `manual`: external browser or web tasks with no CLI. Writes question to `.tmp/QUESTION.md`, owner provides answer in `.tmp/ANSWER.md`.

## Fallback order

When `watch_tasks.ps1` detects quota exhaustion (exit code 5), it outputs the task IDs and the next worker of the same kind in the `workers` list (e.g. `worker-b`). The lead restarts the task using:
`powershell -ExecutionPolicy Bypass -File .agents\queue\start_task.ps1 -Task <id> -Resume -Worker worker-b`

## Configuration keys (kit.settings.json)

- `leadModels`: List of lead models ordered strongest first (`name`, optional `note`). Position 1 = Design, Position 2 = Routine, Position 3 = Rescue (or Position 2 if fewer than 3).
- `sensitiveAreas`: List of string phrases; diffs in matching paths require review by the design lead.
- `workers`: List of named worker tools in fallback order (`name`, `kind` as `write`, `search`, or `manual`, `command`, optional `quotaLogGlob`, `quotaPattern`, `note`).
- `workerName`: Name of the worker displayed in window titles and report headers (legacy fallback when `workers` is empty).
- `workerCommand`: Command template executed to launch the worker on a task (supports `{prompt}`, `{model}`, `{modelArg}`).
- `branchPrefix`: Prefix used for git task branches (e.g. `task/`).
- `worktreeRoot`: Relative or absolute path where task worktrees are created (e.g. `.worktrees`).
- `pythonTestCommand`: Command used by the review gate to run test suites (e.g. `pytest`).
- `fullTestCommand`: Full test command run by check_round on detached worktree.
- `webDir`: Relative path to the web/frontend directory (e.g. `web`).
- `webCheckCommands`: List of commands executed when reviewing web tasks.
- `webInstallCommand`: Command to prepare dependencies in a task worktree.
- `webBuildCommand`: Optional build command run by check_round on web tasks.
- `defaultPrompt`: Initial prompt passed to a new worker session.
- `resumePrompt`: Prompt passed to a resumed worker session whose earlier run was cut off.
- `quotaLogGlob`: Glob pattern for worker log files monitored for quota exhaustion.
- `quotaPattern`: Regex matching log messages indicating depleted worker quota.
- `protectedPathPattern`: Regex matching paths that tasks may not touch unless explicitly allowed.
- `badPatterns`: Map of descriptive labels to regex patterns forbidden in diff additions.
- `maxRunning`: Optional cap on tasks the watcher starts from `-Next` while others run. `0` (the default) means no cap: every queued task starts as soon as it is listed. The real limit is that running tasks never share a file (see `templates/COORDINATION.md`); set a number only to protect a slow machine.
- `stallMinutes`: Minutes of inactivity before a running task is marked stuck.
- `timeoutMinutes`: Maximum duration in minutes before watch_tasks times out.
- `pollSeconds`: Interval in seconds between watcher status checks.
- `trustedWorkspacesJson`: Path to IDE/CLI settings file for registering trusted workspaces, if any.
