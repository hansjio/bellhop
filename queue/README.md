# Worker task queue

One task file per piece of work, in `tasks/`. Each runs in its own worktree on its own branch. The lead reviews every branch before anything is merged.

## Commands (PowerShell, from anywhere)

    powershell -ExecutionPolicy Bypass -File .agents\queue\start_task.ps1 -Task T01 [-Resume]
    powershell -ExecutionPolicy Bypass -File .agents\queue\review_task.ps1 -Task T01
    powershell -ExecutionPolicy Bypass -File .agents\queue\watch_tasks.ps1 -Tasks T01,T02 [-Next T03,T04]
    powershell -ExecutionPolicy Bypass -File .agents\queue\check_round.ps1 -Commit <sha> [-Remove]
    powershell -ExecutionPolicy Bypass -File .agents\queue\remove_task.ps1 -Task T01

- `start_task` opens a visible worker window in an isolated worktree and branch. `-Resume` restarts a cut-off session.
- `review_task` is the automatic review gate: scope, protected files, known bad patterns, and tests.
- `watch_tasks` waits in the background without model usage, closes finished task windows, starts queued tasks, and wakes the lead when done.
- `check_round` runs the full test suite and web build checks on a clean detached worktree at the given commit.
- `remove_task` closes the worker window, removes the worktree safely, and deletes the branch if merged.

## Configuration keys (kit.settings.json)

- `workerName`: Name of the worker displayed in window titles and report headers.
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
- `maxRunning`: Maximum number of concurrent tasks allowed to run simultaneously.
- `stallMinutes`: Minutes of inactivity before a running task is marked stuck.
- `timeoutMinutes`: Maximum duration in minutes before watch_tasks times out.
- `pollSeconds`: Interval in seconds between watcher status checks.
- `trustedWorkspacesJson`: Path to IDE/CLI settings file for registering trusted workspaces, if any.
