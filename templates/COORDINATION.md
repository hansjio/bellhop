# Coordination and workflow

The rules every agent follows are in `AGENTS.md`; this file is the workflow.

## Roles

| Who | Does | Does not |
|---|---|---|
| **Owner** | Sets outcomes and priorities; approves external decisions | Read diffs or approve routine steps |
| **Design lead** | Position 1: decides, designs, writes task files, sensitive area diffs | Write code or tests directly |
| **Routine lead** | Position 2: gates and merges non-sensitive work, pushes, status board | Make design choices |
| **Worker** | All writing: code, tests, docs, research; commits on task branch | Push, merge, or make design choices |
| **Rescue model** | Finishes a task that is stuck, BLOCKED, or failed gate twice | Routine work; anything owner must start |

Conversations do not share memory. The repository is the shared memory: committed files, `AGENT_STATUS.md`, queue files, and `docs/WORK_LOG.md`.

## The loop

A new project or a new area starts with discovery (`.codex/DISCOVERY.md`).

1. **Specify.** The lead model writes a task file in `.agents/queue/tasks/`: header lines (`Allow`, `Pytest`, `Worker`, etc.) and decisions as numbered, checkable points.
2. **Launch.** `.agents/queue/start_task.ps1 -Task <id>` creates the worktree and branch. After launching, start `watch_tasks.ps1 -Tasks <ids>` in the background and end the turn. The lead never waits or polls manually.
3. **Implement.** The worker follows instructions, commits on its task branch, and writes `.tmp/REPORT.md` (at most 40 lines; or `.tmp/ANSWER.md` for manual tasks).
4. **Gate.** `.agents/queue/review_task.ps1 -Task <id>` checks scope, protected files, bad patterns, commit messages, sources for search/manual tasks, and runs test commands.
5. **Review.** The lead model reads the report and gate summary. Diff is read only for critical changes or sensitive areas. Small defects (few lines) are fixed in the merge; larger issues go back to the worker once, then to the rescue model.
6. **Integrate.** Merge into the target branch, append to `docs/WORK_LOG.md`, and run `remove_task.ps1 -Task <id>`.

**There is no fixed number of workers, whichever model leads.** Launch every task whose files are free. The only limits:

1. Tasks running at the same time never change the same file (one writer per file). Declare each task's files in its `Allow` line so overlap is visible before launch.
2. A task that needs another task's result waits until that one is merged.
3. The lead's review keeps up: when finished branches wait unreviewed, launch fewer, not more.
4. The machine stays responsive for anything else it runs (for example a live system the project operates).

Tasks in the same area (for example two engine tasks, or two front-end tasks) may run together when their files are disjoint. Reviews, research, documents and new-file tasks are the easiest to add beside code tasks. If test suites stall or interfere when several run at once, that is a defect in the tests (shared state, network access, shared locks), not a reason for a worker cap: fix it with a task, and until then run the lead's final check with a stall timeout and rerun it when workers finish.

## Four rules for rounds and workers

1. A report is a claim and is checked by a script before a round is pushed (`check_round.ps1`).
2. The lead wakes once per round, not once per task.
3. A worker that stops making progress is first checked for missing usage or a changed account before it is called stuck.
4. Tests never send a real notification, and a real test message is sent only by the lead, announced first, clearly marked as a test.

## Review checklist (after the gate)

1. Does the change do what the task said, and only that?
2. Does it weaken any checks or silence lint/type errors?
3. Is each new test able to fail (checks behaviour, not only mocks)?
4. Anything invented: rules or wording that claims behaviour the code lacks?

## Using model capacity well

- **One lead conversation at a time.** If `AGENT_STATUS.md` shows work from another conversation, stop and notify the owner.
- **Keep tool output small.** Check reports and gate summaries first; print only necessary lines.
- **Keep conversations short.** At ~250,000 tokens or a quarter of context, commit progress, update `AGENT_STATUS.md`, and output the single prompt: "Read `AGENT_STATUS.md` and continue."
- **Closing message:** State findings, changes made, pending items, and any owner actions. The closing message names the model for the next conversation (design or routine), taken from `roles.ps1`.

PROJECT: Add project-specific review criteria and operational drills here.
