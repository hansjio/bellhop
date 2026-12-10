# Security Policy

## Supported Versions

Security fixes are applied to the `main` branch and the latest minor release line:

| Version | Supported |
|---|---|
| `0.2.x` / `main` | Yes |
| `< 0.2.0` | No |

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues or pull requests.

Report vulnerabilities privately via GitHub Security Advisories:

- [Open a private security advisory on GitHub](https://github.com/hansjio/bellhop/security/advisories/new)

Please include:

- A clear description of the vulnerability and affected component (`bellhop-core`, `bellhop-cli`, hooks, MCP, or `eval/`).
- Minimal steps to reproduce or a proof-of-concept using synthetic/scrubbed test data (never real secrets or `.env` files).
- Any suggested remediation if known.

You can expect an acknowledgment and initial triage update as soon as the maintainer reviews the advisory.

## Security Model & Explicit Non-Goals

Per [`docs/DECISIONS.md`](docs/DECISIONS.md) (Decision D6):

- **Not an OS kernel sandbox:** Bellhop's isolated Git worktrees separate branches and working directories, not `$HOME`, local credentials, or network access. Only run Bellhop on repositories you trust, or run inside an OS container/VM for untrusted code.
- **Workspace Trust:** Repo-configured test commands (`.bellhop.toml`) are blocked until explicitly approved by SHA-256 hash in `~/.config/bellhop-ai/approvals.toml`.
- **Billing & Secret Firewall:** Delegated workers run with a minimal environment allowlist, strip `*_API_KEY` and cloud credential variables on subscription routes, and block `.env` / secret-file reads in hooks.
- **No token extraction:** Bellhop never extracts OAuth tokens, proxies accounts, or bypasses provider terms of service.
