# Bellhop Agent Rules

Bellhop (`bellhop-ai` CLI) is a pure-Rust AI coding sidecar (`crates/bellhop-core` + `crates/bellhop-cli`): Two-Tier Truth Gate, `<2 KB` handoff, and cross-subscription delegation.

## Session Start & Memory
- Before proposing changes or editing code, read `.bellhop/HANDOFF.md`, `docs/DECISIONS.md`, and `docs/OPEN_QUESTIONS.md`.
- Respect the active milestone scope freeze (`docs/DECISIONS.md` D7): park out-of-scope ideas separately instead of building them mid-milestone.
- Proactively warn the user before long chats risk context rot; prepare a Hybrid Handoff (`bellhop-ai handoff --next "..."`) before resetting.
- Scope each chat to one version/fix. On turn 1 of interactive sessions, BEFORE substantive work (including read-only/planning/Q&A turns), ALWAYS rename it to `YYYY-MM-DD | <version/area> - <topic>` via the available rename skill/API (Antigravity: `conversations` -> `ConversationService/UpdateConversation`; pre-authorized metadata-only action), or emit `Suggested chat title: <title>` only if unavailable/failing; skip in headless CLI runs (`claude -p`, `codex exec`, `agy -p`) and keep the title stable afterward unless the user asks to rename.

## Git, Delegation, & Verification Workflow
- Never commit or push directly to `main`; use small, single-purpose feature/fix branches (`feat/...`, `fix/...`, `docs/...`, `chore/...`) with Conventional Commits.
- Track bugs, dogfood gaps, and milestone slices in labeled, scrubbed GitHub Issues (`gh issue create --label <bug|enhancement|documentation>` (matching repo labels; scrubbed of private repo paths/secrets)) and link PRs with `Fixes #<n>` or `Refs #<n>`.
- Stage exact files (`git add <file>`, never blind `git add -A`); post a brief PR code-review checklist (`gh pr review --comment`), wait for CI to pass, then squash-merge and delete the branch.
- Do NOT edit protected files (`AGENTS.md`, `CLAUDE.md`, `.bellhop.toml`, `.env*`) unless explicitly instructed by the human.
- Never weaken/skip tests or claim unverified checks passed.
- Delegate to subagents/workers only for multi-file/heavy tasks, cheaper models, separate subscription buckets, or noisy exploration isolation (skip same-provider subagents for tiny 1–2 file edits); give tight scope (goal, target files, test command), keep workers off `main`/`.env`, and verify their diff and tests independently.

## Code & Explanation Standards
- Keep Rust files compact (~150–400 lines) with zero mandatory C/C++ deps on default features.
- Preserve existing comments and docstrings unrelated to your changes.
- Verify edits with:
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `python -m pytest tests/test_kit.py` (when touching repo/kit hygiene)
- Keep user explanations plain English and beginner-friendly.
