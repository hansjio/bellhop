# 5-Minute Hands-On Test Guide (For Trying `bellhop-ai` Yourself)

> **Who this is for:** Anyone who isn't used to terminal tools and wants a simple checklist to test `bellhop-ai` on a real project, spot confusing messages or bugs, and undo cleanly if needed.

---

## Before You Start (30 Seconds)

1. Open **PowerShell** (or the terminal inside **VS Code** / **Antigravity**: press `` Ctrl+` ``).
2. Confirm `bellhop-ai` is installed on your `$PATH` by typing:
   ```powershell
   bellhop-ai --version
   ```
   - **Good:** Prints `bellhop-ai 0.3.1` (or current version).
   - **Bad (report this!):** Says *"bellhop-ai is not recognized"*. Close and reopen your terminal first; if it still happens, tell me.

---

## Step 1 — Run the Built-In Self-Check (Safe Sandbox)
```powershell
bellhop-ai selftest
```
- **What this does:** Creates a tiny temporary practice folder, tests creating settings, approving a command, blocking a fake cheat, and writing a handoff note—then deletes the temporary folder.
- **What to look for:** Every line starts with `[OK]` and ends with `Selftest: PASS`.
- **Report if:** Any line says `[FAIL]` or crashes.

---

## Step 2 — Try It on Another Real Project Folder (Read-Only + Setup)

Move into your other project folder (for example `cd E:\your-other-project`):

```powershell
bellhop-ai doctor
bellhop-ai verify --rules-only --base HEAD~1   # zero-config rule scan; use `bellhop-ai explain <rule_id>` if a rule blocks
```
- **What to look for:**
  - `bellhop-ai doctor: HEALTHY`
  - **Important check:** Look at `sensitive env vars visible` or `Tracked .env file(s)`. If it warns about a tracked `.env` or invisible Unicode characters in `AGENTS.md`, that's a real issue it caught!

Now ask it what prompts make sense for that project:
```powershell
bellhop-ai preflight --suggest
```
- **What to look for:** Does it print 2–3 starter prompts that name **real files** and **real test commands** in that project?
- **Improvements to note:** Did it guess the wrong test command? Were the prompts confusing or unhelpful?

---

## Step 3 — Initialize & Verify That Project (Without Editing Any Code)

Create minimal `.bellhop.toml` settings in that project (or use `--stealth` on OSS/team repos to write `.bellhop/local.toml` without touching tracked files):
```powershell
bellhop-ai init
```
- **What to look for:** It should say `Initialized ...\ .bellhop.toml`, print the inferred `test_command`, and list any existing `AGENTS.md` / `SKILL.md` it respected **without overwriting them**.
- *(Undo later if you don't want to keep `.bellhop.toml`: just delete `.bellhop.toml`.)*

Now run the Truth Gate:
```powershell
bellhop-ai verify
```
- **What to look for:**
  1. First time only, if you're at a real terminal, it should ask:
     `Workspace Trust: approve '<test command>' for '...'? [y/N]:`
     Type `y` and press **Enter** (only if you recognize that test command!).
  2. If the repo has uncommitted edits right now, it will **block** (`dirty_worktree`) and tell you to commit or pass `bellhop-ai verify --allow-dirty`.
  3. On a clean run, look for:
     - `Checks passed — review diff (business logic & security unverified)`
     - Real test counts (`total=... passed=... failed=...`)
     - `Not checked:` reminder at the bottom.

---

## Step 4 — Generate a `<2 KB` Shift-Handoff Note
```powershell
bellhop-ai handoff --next "Describe what you want to work on next"
```
- **What to look for:** Prints `Wrote ...\.bellhop\HANDOFF.md (<2048 bytes)`. Open `.bellhop\HANDOFF.md` in VS Code and read it for 15 seconds:
  - Would a fresh AI chat understand where the project stands just from reading those ~15 lines?
  - Are any important rules missing?

---

## What to Tell Me When You Come Back

Just answer any of these in plain English—no technical formatting needed:
1. **Did anything fail or show a confusing error?** (Copy-paste the output.)
2. **Did `init` guess the right test command for your other project?**
3. **Which step felt tedious or clunky for someone new to the terminal?**
4. **Did `HANDOFF.md` and `preflight --suggest` actually feel useful, or noisy?**
