# Agent status board

The one file a session reads first. Keep it short: update your row when starting or finishing work. History goes in `docs/WORK_LOG.md`; workflow is in `.codex/COORDINATION.md`.

## Capacity

| Role | Tool / model | Status | Checked |
|---|---|---|---|
| Design | | Active | |
| Routine | | Standby | |
| Rescue | | Standby | |
| Worker | | Available | |

## Running now

| Task | Worker | Branch | State |
|---|---|---|---|
| | | | |

## Next

Next lead conversation: design | routine (reason: project initialized or design needed)

**How this project is run:** One lead conversation at a time. It decides, writes task files, launches workers, starts `watch_tasks.ps1` in the background, gates, and merges. The owner opens no other conversations and pastes no other prompts.

**The one prompt to continue:** "Read `AGENT_STATUS.md` and continue."

## Open questions for the owner

At most three prioritized questions requiring clarification before dependent tasks are written.

PROJECT: List ordered next tasks and pending checks below.
