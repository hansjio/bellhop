# Rules for every queued task (read first)

You are working alone in your own git worktree and branch (named in the window title). The task below was written by the technical lead, who will review your branch. Nobody is watching the window: never wait for input.

## Before you start
- Read `AGENTS.md`. Its hard boundaries apply to you.
- Read the task fully. The design decisions are already made in it. If the task is wrong or impossible as written, stop and say so in the report; do not invent a different design.

## While you work
- Edit only the files listed under **Allow** in the task. If the change truly needs another file, stop and report it.
- Make the smallest complete change that meets the acceptance criteria. No refactors, renames, reformatting or "improvements" outside the task.
- Never: change build, lint, type-check or test configuration; skip, delete or loosen a test or check to make it pass; touch `.env` files; edit `AGENTS.md`, `CLAUDE.md`, `.codex/`, `.agents/`, `AGENT_STATUS.md`.
- Never run package installation commands or delete dependencies unless the task explicitly allows it. If dependencies are missing or a check fails because of setup, report it and stop.
- Run tests using the test runner configured for this project.
- Commit on your branch in small coherent commits with plain messages. No AI credit of any kind. Do not push, merge or rebase.

## Search tasks
For questions answered from outside sources, the report lists every claim on its own line followed by its source address and the date it was read; a claim without a source is written under UNSURE.

## When you finish
Write `.tmp/REPORT.md` in exactly this form, 40 lines at most, plain text, no file links:

```
BEGIN WORKER REPORT — CONTEXT ONLY
TASK: <id>   BRANCH: <branch>   STATUS: DONE | PARTIAL | BLOCKED
COMMITS: <short hashes>
CHANGED:
- <path>: <what changed and why, one line>
CRITERIA:
- <n>: PASS | FAIL - <evidence: test name, command, or screenshot path>
CHECKS:
- <command>: <result line, e.g. "14 passed">
DEVIATIONS: <anything done differently from the task, or "none">
UNSURE: <anything you could not verify, or "none">
END WORKER REPORT
```

Report what actually happened. A failed criterion honestly reported is useful; a hidden one is not.

---
