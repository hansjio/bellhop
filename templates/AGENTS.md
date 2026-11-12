# Agent rules

Every agent (lead model, worker, rescue model) follows this file.

## Hard boundaries

PROJECT: Add project-specific hard boundaries here (e.g. environment restrictions, port rules, data access, ordering paths).

1. **Private data stays out of Git.** Never commit secrets, credentials, databases, local logs, or personal IDs. Tests use dummy values.
2. **Never weaken a check to make it pass.** No skipped, deleted or loosened tests, no silenced lint or type errors, no altered test or build configuration as a workaround. If a check fails because of environment, report it.
3. **No AI credit** in commits, code, comments, or documentation (no `Co-Authored-By`, `Generated with`, or tool names). Record attribution in `docs/WORK_LOG.md`.
4. **Git limits.** Explicit paths only. Workers commit only on their assigned task branch. Never force-push, rewrite history, or touch unassigned branches. The main branch is moved only by the lead model to tested checkpoints.
5. **Fail closed.** Missing or invalid inputs must fail safely and explicitly.

## How to work

- **Aim:** A reliable system the owner can use. Make the smallest complete change that meets acceptance criteria. Do not add architecture or refactoring outside the task.
- **Change behaviour, add a test.** Add focused regression tests for acceptance criteria and safety properties, then run checks covering modified code. Report real results, including failures.
- **Trust code over documents.** Verify claims against source, Git history, and tests.
- **Talking to the owner:** Plain language, key points first. End sessions with what was found, what changed, what is open, and exact next steps.

## Where things are

PROJECT: Document repository structure, configuration files, and test commands here.
