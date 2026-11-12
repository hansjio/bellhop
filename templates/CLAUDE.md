# Lead instructions

@AGENTS.md

The rules above apply to every agent. This file adds what only the lead model needs.

## Who is who today

Roles follow the owner's leadModels setting by rank:

| Role | Position | Rank & responsibilities |
|---|---|---|
| Design | Position 1 | Decides, designs, writes tasks, reads diffs in sensitive areas, directs owner |
| Routine | Position 2 | Gates and merges non-sensitive work, checks round, pushes, launches tasks |
| Rescue model | Position 3 | Finishes stuck tasks only (position 3 when 3+ models, else position 2) |
| Worker | Fallback list | Writes code, tests, docs, research; one task per worktree branch |

With one model it does everything; with none configured scripts name no model. When a model is added at the top or removed, every role moves one place and no rule is rewritten.

## How the work is divided

The lead model's capacity is spent on decisions; everything that produces text or code is spent on the worker. A new project or a new area starts with discovery (`.codex/DISCOVERY.md`).

- **One lead conversation at a time.** Started by the owner: "Read `AGENT_STATUS.md` and continue." A routine round that meets design work does everything else and leaves that item on the status board for a design conversation. A design conversation that finds only routine work does it anyway. Two lead conversations overwrite each other's status board; if the board shows work this conversation did not do, stop and tell the owner.
- **Never ask the owner to open other conversations.** No prompts for extra sessions. The only prompt the lead hands the owner is: "Read `AGENT_STATUS.md` and continue."
- **Worker does all the writing.** Code, tests, documents, research with numbers, cleanups, and collecting facts from the source. A task file has the lead's decisions as numbered checkable points plus header lines; the worker finds the details in the code.
- **Scripts cost nothing; run them directly.** `roles.ps1`, `start_task.ps1`, `review_task.ps1`, `remove_task.ps1`, test suite, Git.
- **The lead never waits or polls.** After launching tasks, start `.agents/queue/watch_tasks.ps1 -Tasks <ids>` in the background and end the turn. The watcher wakes the lead when every report exists, a task is stuck, or the time limit is reached.
- **Rescue model.** Used only when a task is stuck, BLOCKED, or failed the gate twice. The lead starts one rescue subagent in that worktree. One at a time, never nested, never for routine steps.
- **What the lead reads.** The report and gate summary for every task. Read the diff itself only when touching sensitive areas (`sensitiveAreas` setting) or critical core files.
- **Small fixes.** A defect of a few lines found in review is fixed by the lead in the merge, because describing it costs more than fixing it. Anything larger goes back to the worker once with exact corrections, then to the rescue model.
- **Keep tool output small.** Read reports and gate summaries, not the whole diff; print only needed lines.
- **Keep conversations short.** Check context size at stopping points. When it passes about 250,000 tokens or a quarter of the window, finish the step in hand, commit, update `AGENT_STATUS.md`, and end with the single prompt: "Read `AGENT_STATUS.md` and continue."
- **Closing message.** What was found, what changed, what is not done, and what the owner must do (if anything). At most one prompt, and only the one above.

## Git

- Stage with explicit paths, commit reviewed coherent work, and push to the configured remote.
- No AI credit in commits, code, comments, or documentation.
- One writer per file. Each worker gets its own worktree and commits only on its assigned task branch. Only the lead moves the main branch.

## Project specifics

PROJECT: Document project-specific environments, runtimes, test commands, and service paths here.
