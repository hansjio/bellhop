# KIT3: roles follow the owner's models by rank, several named workers with a fallback order, and a search worker

- Web: no
- Allow: queue/*.ps1; queue/README.md; queue/COMMON.md; queue/TEMPLATE.md; queue/kit.settings.example.json; templates/*; install.ps1; README.md; tests/test_kit.py; .gitignore
- Pytest: tests/test_kit.py

## Why
The owner's subscriptions change: a stronger lead model appears or goes away, a worker runs out of usage, a new tool can search the web with sources. Today the kit knows one worker (one command line) and says nothing about which lead model does which kind of conversation, so every such change means rewriting rules by hand. The owner decided on 2026-11-13 that lead work is split in two kinds and that roles move with the models, by rank.

## Change
1. New settings key `leadModels`: a list, strongest first, of the lead models the owner has. Each entry: `name` (free text, what the owner picks in his app) and optional `note`. Empty by default.
2. Roles are positions in that list, never names. Position 1: design conversations (decides what is built, writes new task files, reads every diff in the areas named by a new settings key `sensitiveAreas`, a list of plain phrases, answers the owner on direction). Position 2: routine rounds (gate and merge of work outside the sensitive areas, round check, push, launching task files already written, status board). Rescue subagent: position 3 when there are three or more, else position 2. With one model it does everything; with none configured the scripts say so and name no model.
3. New script `queue/roles.ps1`: prints, from the settings, one line per role with the model that holds it now ("Design: <name>", "Routine: <name>", "Rescue: <name>", then one line per worker with its kind and order). The lead reads who does what from this script, never from memory. `-Json` prints the same as JSON.
4. `templates/CLAUDE.md`: replace the single "Lead model" row and its rule with the two kinds of conversation of point 2, written by rank; state that when a model is added at the top or removed, every role moves one place and no rule is rewritten; a routine round that meets design work does everything else and leaves that item on the status board for a design conversation; a design conversation that finds only routine work does it anyway. Keep the file's length within 15 lines of today's.
5. `templates/AGENT_STATUS.md`: a line "Next lead conversation: design | routine" with a reason, and the roles table filled by `install.ps1` from `roles.ps1` (blank when nothing is configured). `templates/COORDINATION.md`: the closing message names the model for the next conversation, taken from `roles.ps1`.
6. New settings key `workers`: a list of named workers, in fallback order. Each: `name`, `kind` (`write`, `search` or `manual`), `command` (same placeholders as `workerCommand` today), optional `quotaLogGlob`, `quotaPattern`, `note`. The old keys `workerName`, `workerCommand`, `quotaLogGlob`, `quotaPattern` keep working: when `workers` is empty they are read as one worker of kind `write`.
7. Task header gains an optional line `- Worker: <name or kind>`. No line means the first `write` worker. `start_task.ps1` starts the named worker, or the first worker of the named kind; an unknown name stops with a clear message and changes nothing. `-Worker <name>` on the command line overrides the header.
8. Fallback: when `watch_tasks.ps1` ends with exit 5 (worker has no usage left) it prints the task ids and the next worker of the same kind in the list; `start_task.ps1 -Resume -Worker <name>` restarts the task with that worker. The watcher does not switch by itself.
9. Kind `search`: for questions answered from outside sources. `queue/COMMON.md` gains a short section for it: the report lists every claim on its own line followed by its source address and the date it was read; a claim without a source is written under UNSURE. `review_task.ps1` flags a search task whose report has a claim line without a source. `queue/TEMPLATE.md` shows the header line.
10. Kind `manual`: for a tool that has no command line (a website). `start_task.ps1` writes the question from the task file to `.tmp/QUESTION.md` in the worktree, opens that file for the owner, prints one line saying where to save the answer (`.tmp/ANSWER.md`), and starts no window. The watcher treats the task as done when `.tmp/ANSWER.md` exists and never reports it stuck. The gate applies the source rule of point 9 to the answer.
11. `watch_tasks.ps1`: the "stuck" check also counts a change of the newest file under the worktree's `.tmp` folder as activity (a worker that drafts there first was reported stuck after 25 minutes while working).
12. `kit.settings.example.json`, `queue/README.md` and `README.md` describe the new keys, `roles.ps1`, the `Worker:` line, the three kinds and the fallback step. Examples use neutral names such as `model-a`, `worker-a`; the existing forbidden-words and ASCII tests still pass unchanged.
13. `.gitignore`: add `kit.settings.json` (a machine's own settings are not part of the kit).

## Do not
- No product, company or model name anywhere in the kit's files.
- Do not make the watcher or the launcher choose a lead model or start a lead conversation; the owner starts those.
- Do not remove or rename an existing settings key or script switch.

## Acceptance
1. `roles.ps1` with three, two, one and zero lead models prints the roles of point 2; removing the first entry moves every role one place (one test per case).
2. With only the old keys set, every existing test passes unchanged and `roles.ps1` shows one `write` worker.
3. `start_task.ps1` picks the worker from the header, from `-Worker`, and by kind; an unknown name stops with a message and creates no worktree.
4. A `manual` task writes `.tmp/QUESTION.md`, starts no window, and the watcher exits 0 once `.tmp/ANSWER.md` exists.
5. The gate flags a `search` report with one unsourced claim and passes one where every claim has a source.
6. The watcher does not report a task stuck while a file under its `.tmp` changes.
7. After exit 5 the watcher's output names the next worker of the same kind, or says there is none.
8. `tests/test_kit.py` passes three times in a row.

## Checks to run
The Pytest line above, three times; report the three result lines.
