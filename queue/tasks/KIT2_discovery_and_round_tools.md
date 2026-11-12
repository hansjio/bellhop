# KIT2: the lead asks before it builds (scope questions and recommendations), and the tools proven on 2026-11-12 join the kit

- Web: no
- Allow: discovery/*; templates/*; queue/*.ps1; queue/README.md; queue/COMMON.md; queue/TEMPLATE.md; queue/kit.settings.example.json; install.ps1; README.md; tests/test_kit.py
- Pytest: tests/test_kit.py

## Why
Owner, 2026-11-12: in future projects neither the owner nor a client can explain the whole programme at the start. The lead must ask questions and give recommendations before building and while the project grows, so that scope is found out instead of guessed. Separately, three tools that were written by hand during one working day belong in the kit so the next project has them from the first day.

This kit is used in projects of any kind. Nothing in it may name a project, a product, a worker tool, a person, an account or a path from the project it came from.

## Change A: discovery, in its own folder `discovery/`
1. `discovery/DISCOVERY.md` is the rule the lead follows. Write it in plain language, at most 60 lines, from these decisions:
   - **When.** Before the first task of a project, and before any piece of work that changes what the user sees or can do. No task file is written until every open question for that piece has an answer or a recorded assumption in the scope file.
   - **Read first.** The lead reads what exists (code, documents, notes the owner gave) and never asks what it could have read.
   - **How to ask.** At most five questions in one round. Each question is one plain sentence, says what changes in the build depending on the answer, and gives the lead's recommended answer first. Offer choices where possible. "I do not know" and "you decide" are always valid answers: the lead then takes its own recommendation and records it as an assumption with the date.
   - **What to ask about** (pick what matters, never the whole list): who uses it and what a good result looks like to them; what it must never do (money, private data, safety); what already exists (accounts, devices, data sources, other software) and the limits of the place it runs; what is in and what is out for the first version; how the owner will know it works, in the owner's words; who decides what (owner or client); deadline, budget and running cost; what happens when it fails and who is told.
   - **Recommendations without being asked.** When the lead sees a better or cheaper way, a risk or a missing piece, it says so in at most three sentences (what, why, what it costs) and asks yes or no. It does not build a change of scope without a yes.
   - **Questions for someone else.** Questions only a client can answer are written as a short list the owner can forward unchanged: no internal names, no jargon.
   - **While the project runs.** Every answer and every change of scope is one dated line in the scope file (what changed, who asked). Each lead session ends with at most three open questions, the most important first.
   - **Do not.** Ask the same question twice; hold up work that does not depend on the answer; ask a second round before doing what the first round already allows; hide a guess as a fact.
2. `discovery/SCOPE.md` is the template of the scope file, with these sections and one line of guidance under each: Purpose; Users; Must do; Must never do; Out for now; Decisions (table: date, decision, who decided); Assumptions (table: date, assumption, why it was taken); Open questions for the owner; Waiting on the client; Changes (dated lines).
3. `discovery/QUESTIONS.md` is a question bank grouped under the eight headings of "What to ask about": about twenty questions, each with the plain question, why it matters, and an example of a recommended default. End it with one short worked example for an invented project (a booking page for a small sports club): five questions, the owner's answers, and the scope lines they became.
4. The lead's rule templates point to it: one line in `templates/CLAUDE.md` and one in `templates/COORDINATION.md` ("a new project or a new area starts with discovery"), and the status-board template gets a section "Open questions for the owner". `queue/TEMPLATE.md` gets an optional header comment `- Scope: <the line of the scope file this task serves>`.
5. `install.ps1` installs the three discovery files into the target project (rule next to the coordination file, scope file under `docs/`), and never overwrites a file that already exists. The README gets a section "Before building: discovery" of about ten lines and a table "What is in each folder".

## Change B: tools from one working day
Reference copies of the hand-written versions are in `.tmp/reference/` of this worktree. They come from another project: take the behaviour, not the names or paths.
6. `queue/start_task.ps1 -Resume`: for a task whose worker session was cut off (quota, closed window). It closes that task's window with the kit's own `close_window.ps1`, keeps the worktree, and starts a new session whose prompt says an earlier session was cut off, the work is in the folder, look at `git status`, `git diff` and `git log` first, keep what is correct, finish what is missing, run the checks, commit and write the report. The prompt text is a setting `resumePrompt` with that default.
7. `queue/watch_tasks.ps1` ends with a new exit code 5, "worker has no usage left", when the worker's log shows it. Two settings: `quotaLogGlob` (files to read) and `quotaPattern` (regular expression). Only lines written after the watch started count. It prints the matching line with anything that looks like an email address or a key removed. With either setting empty the check is off. Reason: six tasks sat idle for twenty minutes because "stuck" is only reported after 25.
8. New `queue/check_round.ps1 -Commit <sha>`: makes a clean detached worktree at that commit, runs the whole test command (new setting `fullTestCommand`), the web checks and an optional `webBuildCommand`, prints one line per check with its exit code, lists files the tests left outside `.tmp/`, writes logs under `.tmp/check_<sha>/` of the main checkout, and ends with `ROUND: clean` (exit 0) or `ROUND: FAILED` (exit 1). `-Remove` deletes the worktree afterwards. It changes nothing else.
9. Four rules, written for any project, go into `templates/COORDINATION.md` in at most twelve lines together: a report is a claim and is checked by a script before a round is pushed (`check_round.ps1`); the lead wakes once per round, not once per task; a worker that stops making progress is first checked for missing usage or a changed account before it is called stuck; tests never send a real notification, and a real test message is sent only by the lead, announced first, clearly marked as a test.
10. The README lists under "Not yet in the kit" the gate that checks a report against the facts (it is still being finished elsewhere).

## Do not
- Name any project, product, worker tool, broker, person, email address, account or absolute path from another project anywhere in the kit, including tests and examples. Worker commands stay in the settings file.
- Change what the gate (`review_task.ps1`) checks.
- Add an AI credit line anywhere.

## Acceptance (all in `tests/test_kit.py`)
1. Installing into a temporary repository puts the three discovery files in place, and an existing scope file there is left untouched.
2. `start_task.ps1` with a stub worker command writes a launcher with the normal prompt, and with `-Resume` one with the resume prompt.
3. `watch_tasks.ps1` exits 5 when a stub log gains a matching line after the start, and does not for a line that was already there.
4. `check_round.ps1` on a temporary repository prints `ROUND: clean` with a passing stub command, and `ROUND: FAILED` with exit 1 for a failing one and for a file left outside `.tmp/`.
5. A test searches every file of the kit for a list of words that must not appear (build the list in the test from parts, so the test file itself does not contain them) and for email-shaped and account-id-shaped text.
6. Tests are stable: each builds its repository in its own temporary folder, creates the first branch with `git init -b`, sets the Git user inside that repository, and starts every Git or kit process with the caller's `GIT_*` variables removed. Run the Pytest line three times in a row and paste the three result lines in the report.

## Checks to run
`E:\algorithmic-trading-system\.tmp\devvenv\Scripts\python.exe -m pytest tests/test_kit.py -q -p no:cacheprovider --basetemp .tmp\pt` (that interpreter is only a tool; do not write its path into any kit file). Write `.tmp\REPORT.md` in the format the task's first part describes.
