# Safe Quota & Cooldown Visibility Research (Claude, Codex, Antigravity)

> **Verified date:** 2026-12-10
> **Decision boundary:** Bellhop Decision **D6** strictly forbids extracting/copying vendor OAuth tokens, running multi-account rotation pools, or fabricating quota numbers (`"unknown"` stays `"unknown"`). Any quota/cooldown visibility in `bellhop-ai providers` must rely **only** on first-party local CLI subcommands, native harness telemetry hooks/status lines, local session files, or Bellhop's own observed `UsageLimitExceeded` / `ServerOverloaded` cooldown timestamps.

---

## 1. Per-Harness Local Quota & Cooldown Signals (Verified 2026-12-10)

| Harness / Provider | Safe Local Signal | What It Exposes | Limitations / Gotchas | Risk vs. Decision D6 |
|---|---|---|---|---|
| **Google Antigravity (`agy`)** | `agy usage --json` (`--output-format json`) — verified in local `agy usage --help` | First-party account quota usage command | Needs schema capture on live signed-in account; runs as short CLI subprocess | **Zero risk** (official CLI subcommand) |
| **Claude Code (`claude` v2.1.80+)** | Native `statusLine` command JSON piped on `stdin` (`~/.claude/settings.json`) | `rate_limits.five_hour.{used_percentage, resets_at}` and `rate_limits.seven_day.{used_percentage, resets_at}` populated from `anthropic-ratelimit-unified-*` headers | Only fires inside interactive `claude` renders after first API call; **headless `claude -p`** does not drive `statusLine` | **Low risk** if Bellhop offers an opt-in `statusLine` cache writer/tee (`~/.bellhop/quota_cache.json`) without intercepting `ANTHROPIC_BASE_URL` |
| **OpenAI Codex CLI (`codex`)** | 1) Local `$CODEX_HOME/sessions/**/rollout-*.jsonl` (`token_count` events)<br>2) Codex `app-server` RPC `account/rateLimits/read` (used by `pingdotgg/t3code`) | Rolling primary (5-hour) and secondary (7-day) limit windows + token counts (`input_tokens`, `output_tokens`, cached) | Non-interactive `codex exec` historically writes `rate_limits: null` in JSONL (`token_count`), whereas interactive/app-server modes populate limit windows | **Low risk** (local file read or official `codex app-server` protocol, zero token extraction) |
| **Bellhop Cooldown Tracker (All)** | Local `~/.config/bellhop-ai/cooldowns.json` written by `firewall.rs` | Observed `UsageLimitExceeded` / `ServerOverloaded` timestamp, `retry_after` / `resets_at` parsed from error text, and `cooldown_until` | Reactive (only knows after a hit or cached statusLine/session read), never guesses remaining `%` | **Zero risk** (100% local Bellhop state) |

---

## 2. What `pingdotgg/t3code` Does vs. What Bellhop Should Reject

1. **Safe pattern worth adopting (`t3code`):**
   - Queries official Codex `app-server` (`account/rateLimits/read`) to display primary/secondary usage windows alongside active session state without scraping OAuth tokens.
   - Reads local session/event streams and treats missing/null rate limits honestly instead of inventing numbers.
2. **Patterns Bellhop explicitly rejects (Decision D6):**
   - **Local HTTP MITM proxies via `ANTHROPIC_BASE_URL` / `OPENAI_BASE_URL`:** Even on `127.0.0.1`, redirecting official CLIs through a custom base URL can break TLS/auth expectations, cause Codex/Claude regressions, or look like proxy interception (`CLIProxyAPI` pattern).
   - **OAuth token extraction / account pool rotation:** Reading `~/.claude/.credentials.json` or `~/.codex/auth.json` bearer tokens directly to call undocumented web billing endpoints violates Decision D6 and risks account suspension.

---

## 3. Recommended Phased Implementation for `bellhop-ai providers`

1. **Immediate (zero-risk, 0-token):**
   - Add **local cooldown tracking** (`UsageLimitExceeded` -> record `cooldown_until` / `last_limit_hit` per provider name) so `providers` & `roles` show `cooldown (until HH:MM)` instead of blindly retrying a rate-limited bucket.
   - Add **safe `agy usage --json` parser** (behind `providers --probe-quota` or cached with short TTL) to display real Antigravity quota instead of `"unknown"`.
2. **Next (after verifying exact JSON schemas below):**
   - Optional opt-in `bellhop-ai statusline-tee` for Claude Code `statusLine` that forwards stdin to the user's status line while caching `rate_limits.{five_hour,seven_day}` into `~/.bellhop/quota_cache.json` with `timestamp`.
   - Read latest `$CODEX_HOME/sessions/**/rollout-*.jsonl` `token_count.rate_limits` (skipping when `null`) and optionally probe `codex app-server` `account/rateLimits/read` only when `--probe-quota` is explicitly requested.

---

## 4. Deep Research Prompt (Ready to Paste for Schema Verification)

Use this focused prompt before implementing live Claude/Codex/Antigravity quota parsers in `bellhop-core`:

> **Prompt:**
> Research the exact **2026** local quota and rate-limit interfaces exposed by **official CLIs only** (no OAuth token extraction, no `ANTHROPIC_BASE_URL` MITM proxying, no undocumented web cookies):
> 1. **Google Antigravity CLI (`agy`):** Exact JSON schema of `agy usage --json` (top-level keys, per-model/pool fields, percentage vs. remaining credits, reset timestamps, error JSON on unauthenticated/offline state).
> 2. **Anthropic Claude Code CLI (`claude`):** Exact `statusLine` stdin JSON schema in Claude Code `v2.1.80+` (`rate_limits.five_hour`, `rate_limits.seven_day`, field types, epoch seconds vs. ISO-8601, and whether `claude -p` JSON output includes any `rate_limits` or `usage` headers/fields).
> 3. **OpenAI Codex CLI (`codex`) & `pingdotgg/t3code`:** Exact schema of `codex app-server` `account/rateLimits/read` JSON-RPC method, whether `codex exec --json` emits `rate_limits`, and exact JSONL fields in `~/.codex/sessions/**/rollout-*.jsonl` (`token_count` payload, `primary` / `secondary` window fields, `resets_at`).
> 4. **Cross-OS paths & staleness:** Confirm Windows (`%USERPROFILE%`) vs. macOS/Linux paths and any vendor ToS caveats for local read-only polling. Cite primary vendor docs, GitHub issues/PRs, or source files with exact URLs and verification dates.
