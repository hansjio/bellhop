//! Billing & MCP isolation firewall, local loopback validation, and worker outcome classification.

use std::net::ToSocketAddrs;

use crate::global_config::{AuthRoute, BillingMode, OveragePolicy, ProviderEntry, ProviderKind};
use crate::{BellhopError, Result};

/// Minimal OS environment keys allowed into isolated worker subprocesses.
/// Never passes `*_API_KEY`, cloud credentials, `VIRTUAL_ENV`, `GIT_*`, or `PYTEST_ADDOPTS`.
const ALLOWLIST_ENV_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "LANG",
    "LC_ALL",
    "TERM",
    "TMPDIR",
    "TEMP",
    "TMP",
    // Required by Windows & npm/CLI shims
    "SystemRoot",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    // Auth home overrides if explicitly set for Codex/Claude/Git
    "CODEX_HOME",
];

/// Billing posture report emitted before launching any worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillingAudit {
    pub auth_route: AuthRoute,
    pub billing_mode: BillingMode,
    pub overage_status: String,
}

/// Classification of a provider CLI / HTTP run result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerSignal {
    Success,
    /// Transient capacity error ("Selected model is at capacity", 503/529); safe to retry/fallback.
    ServerOverloaded { detail: String },
    /// Quota / rate limit exhausted; trigger cooldown + WIP commit.
    UsageLimitExceeded { detail: String },
    /// Provider refused the prompt; surface cleanly for user-controlled switching (no prompt-splitting!).
    ProviderRefusal { detail: String },
    /// General non-zero failure or `claude -p` `is_error: true` quirk (`#38673`).
    ExecutionError { detail: String },
}

/// Validate that a provider's `(auth_route, billing_mode, overage_policy)` combination is safe.
pub fn validate_billing_policy(entry: &ProviderEntry) -> Result<BillingAudit> {
    match (entry.auth_route, entry.billing_mode) {
        (AuthRoute::Subscription, BillingMode::MeteredApi) => {
            return Err(BellhopError::Config(
                "Invalid billing firewall state: subscription auth_route cannot use metered_api billing_mode."
                    .into(),
            ));
        }
        (AuthRoute::Local, BillingMode::MeteredApi | BillingMode::AccountCredits) => {
            return Err(BellhopError::Config(
                "Invalid billing firewall state: local auth_route must use included_only billing_mode."
                    .into(),
            ));
        }
        (AuthRoute::Api, BillingMode::IncludedOnly) => {
            return Err(BellhopError::Config(
                "Invalid billing firewall state: api auth_route cannot claim included_only."
                    .into(),
            ));
        }
        _ => {}
    }

    if entry.auth_route == AuthRoute::Subscription
        && entry.billing_mode == BillingMode::AccountCredits
        && entry.overage_policy == OveragePolicy::ForbidOverage
    {
        return Err(BellhopError::Trust(
            "Billing firewall blocked launch: provider uses `account_credits` while overage_policy = `forbid_overage`."
                .into(),
        ));
    }

    if entry.auth_route == AuthRoute::Local {
        validate_local_loopback_url(&entry.base_url)?;
    }

    let overage_status = match (entry.auth_route, entry.billing_mode) {
        (AuthRoute::Local, _) => "local_no_overage".to_string(),
        (AuthRoute::Subscription, BillingMode::IncludedOnly) => {
            // Truthfulness: local wrapper strips API keys, but server-side account overage
            // toggles remain outside local CLI visibility unless explicitly probed.
            "api_keys_stripped_server_overage_unknown".to_string()
        }
        (AuthRoute::Subscription, BillingMode::AccountCredits) => "account_credits_enabled".to_string(),
        (AuthRoute::Api, _) => "metered_api_explicit".to_string(),
        (AuthRoute::Subscription, BillingMode::MeteredApi) => unreachable!(),
    };

    Ok(BillingAudit {
        auth_route: entry.auth_route,
        billing_mode: entry.billing_mode,
        overage_status,
    })
}

/// Build a strict allowlist worker environment (`env_clear()` semantics).
pub fn build_allowlist_worker_env(entry: &ProviderEntry) -> Result<Vec<(String, String)>> {
    let _audit = validate_billing_policy(entry)?;

    let mut env = Vec::new();
    for key in ALLOWLIST_ENV_KEYS {
        if let Some(val) = std::env::var_os(key) {
            let s = val.to_string_lossy().into_owned();
            if !s.is_empty() {
                env.push(((*key).to_string(), s));
            }
        }
    }

    // Force UTF-8 cleanly inside worker processes.
    env.push(("PYTHONUTF8".to_string(), "1".to_string()));
    env.push(("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()));

    // Only pass an API key env var when explicitly running in `api` + `metered_api` mode.
    if entry.auth_route == AuthRoute::Api
        && entry.billing_mode == BillingMode::MeteredApi
        && !entry.api_key_env.trim().is_empty()
    {
        let key_name = entry.api_key_env.trim();
        let val = std::env::var(key_name).map_err(|_| {
            BellhopError::Config(format!(
                "Metered API provider requires env var '{key_name}', which is not set."
            ))
        })?;
        if val.trim().is_empty() {
            return Err(BellhopError::Config(format!(
                "Metered API env var '{key_name}' is empty."
            )));
        }
        env.push((key_name.to_string(), val));
    }

    Ok(env)
}

/// Validate that a local OpenAI-compatible URL resolves strictly to loopback IPs (`127.0.0.1` / `::1`).
pub fn validate_local_loopback_url(raw_url: &str) -> Result<()> {
    let trimmed = raw_url.trim();
    let without_scheme = trimmed.strip_prefix("http://").ok_or_else(|| {
        BellhopError::Trust(format!(
            "Local provider endpoint must use http:// on loopback (got '{trimmed}')."
        ))
    })?;
    let authority = without_scheme
        .split('/')
        .next()
        .unwrap_or("")
        .split('@')
        .next_back()
        .unwrap_or("");
    if authority.is_empty() {
        return Err(BellhopError::Trust(format!(
            "Missing host in local endpoint URL '{trimmed}'."
        )));
    }

    let host_port = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };

    let addrs: Vec<_> = host_port
        .to_socket_addrs()
        .map_err(|e| {
            BellhopError::Trust(format!(
                "Cannot resolve local endpoint '{authority}': {e}"
            ))
        })?
        .collect();
    if addrs.is_empty() || !addrs.iter().all(|a| a.ip().is_loopback()) {
        return Err(BellhopError::Trust(format!(
            "Billing/privacy firewall blocked non-loopback local endpoint '{trimmed}'."
        )));
    }
    Ok(())
}

/// Classify worker stdout/stderr/exit code into quota, capacity, refusal, or general errors.
pub fn classify_worker_outcome(
    kind: ProviderKind,
    exit_code: i32,
    stdout: &str,
    stderr: &str,
) -> WorkerSignal {
    let combined = format!("{stdout}\n{stderr}");
    let lower = combined.to_ascii_lowercase();
    let trimmed = stdout.trim();

    if matches!(kind, ProviderKind::Claude | ProviderKind::Agy) {
        if exit_code == 0 && trimmed.is_empty() {
            return WorkerSignal::ExecutionError {
                detail: format!("{kind:?} returned empty stdout on exit 0."),
            };
        }
        match serde_json::from_str::<serde_json::Value>(trimmed) {
            Ok(val) => {
                if let Some(msg) = extract_json_worker_error(kind, &val) {
                    return classify_error_text(msg);
                }
            }
            Err(_) if exit_code == 0 => {
                return WorkerSignal::ExecutionError {
                    detail: format!(
                        "{kind:?} returned invalid JSON on exit 0: {}",
                        first_non_empty_line(&combined)
                    ),
                };
            }
            Err(_) => {}
        }
    }

    if exit_code == 0 {
        return WorkerSignal::Success;
    }

    if lower.contains("selected model is at capacity")
        || lower.contains("serveroverloaded")
        || lower.contains("overloaded_error")
        || lower.contains("529")
        || lower.contains("503 service unavailable")
    {
        return WorkerSignal::ServerOverloaded {
            detail: first_non_empty_line(&combined),
        };
    }

    classify_error_text(first_non_empty_line(&combined))
}

fn classify_error_text(detail: String) -> WorkerSignal {
    let lower = detail.to_ascii_lowercase();
    if lower.contains("usagelimitexceeded")
        || lower.contains("usage limit")
        || lower.contains("quota exceeded")
        || lower.contains("rate limit")
        || lower.contains("no usage left")
        || lower.contains("out of credits")
        || lower.contains("insufficient_quota")
    {
        return WorkerSignal::UsageLimitExceeded { detail };
    }
    if lower.contains("i cannot")
        || lower.contains("i can't")
        || lower.contains("refusal")
        || lower.contains("safety policy")
        || lower.contains("violates usage policy")
    {
        return WorkerSignal::ProviderRefusal { detail };
    }
    WorkerSignal::ExecutionError { detail }
}

fn extract_json_worker_error(kind: ProviderKind, val: &serde_json::Value) -> Option<String> {
    let is_error_flag = val.get("is_error").and_then(|v| v.as_bool()) == Some(true);
    let is_claude_error_type = kind == ProviderKind::Claude
        && val
            .get("type")
            .and_then(|v| v.as_str())
            .is_some_and(|t| t.eq_ignore_ascii_case("error"));
    let agy_bad_status = kind == ProviderKind::Agy
        && val
            .get("status")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("ERROR") || s.eq_ignore_ascii_case("INVALID"));
    let has_non_null_error = kind == ProviderKind::Agy
        && val.get("error").is_some_and(|e| !e.is_null());

    if !(is_error_flag || is_claude_error_type || agy_bad_status || has_non_null_error) {
        return None;
    }

    let detail = val
        .get("result")
        .and_then(|v| v.as_str())
        .or_else(|| val.get("message").and_then(|v| v.as_str()))
        .or_else(|| val.get("error").and_then(|v| v.as_str()))
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("message"))
                .and_then(|v| v.as_str())
        })
        .or_else(|| val.get("status").and_then(|v| v.as_str()))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("worker returned JSON error")
        .to_string();
    Some(detail)
}

fn first_non_empty_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("worker exited with error")
        .to_string()
}

/// Detect sandbox/environment blocks in worker output so the lead never misreads
/// an exit-0 report as "tests passed" or "git succeeded".
pub fn detect_sandbox_block_warnings(stdout: &str, stderr: &str) -> Vec<String> {
    let combined = format!("{stdout}\n{stderr}");
    let lower = combined.to_ascii_lowercase();
    let mut warnings = Vec::new();

    let git_blocked = lower.contains("gitfile does not point to a valid repository")
        || lower.contains("not a git repository")
        || (lower.contains("fatal:")
            && (lower.contains(".git/")
                || lower.contains(".git\\")
                || lower.contains("index.lock"))
            && (lower.contains("permission denied")
                || lower.contains("operation not permitted")
                || lower.contains("unable to create")))
        || ((lower.contains("git merge") || lower.contains("git commit") || lower.contains("git add"))
            && (lower.contains("denied")
                || lower.contains("refused")
                || lower.contains("blocked")
                || lower.contains("operation not permitted")));
    if git_blocked {
        warnings.push(
            "Worker reported a Git sandbox block in this worktree (check `git status` / commit manually or verify `--add-dir` git common-dir access)."
                .to_string(),
        );
    }

    let test_or_tool_blocked = lower.contains("could not run tests")
        || lower.contains("unable to run tests")
        || lower.contains("'npm' is not recognized")
        || lower.contains("npm: command not found")
        || has_unresolved_module_error(&lower)
        || ((lower.contains("permission denied") || lower.contains("operation not permitted"))
            && (lower.contains("pytest")
                || lower.contains("venv")
                || lower.contains("npm")
                || lower.contains("python")));
    if test_or_tool_blocked {
        warnings.push(
            "Worker could not run tests or its interpreter/npm was blocked in the sandbox — do NOT treat exit 0 as tests passing; run `bellhop-ai verify`."
                .to_string(),
        );
    }

    warnings
}

fn has_unresolved_module_error(lower: &str) -> bool {
    lower.contains("err_module_not_found")
        || lower.contains("modulenotfounderror")
        || lower.contains("code: 'module_not_found'")
        || lower.lines().map(str::trim).any(|line| {
            line.starts_with("error: cannot find module")
                || line.starts_with("cannot find module")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::global_config::WorkerScope;

    fn sub_entry() -> ProviderEntry {
        ProviderEntry {
            kind: ProviderKind::Codex,
            auth_route: AuthRoute::Subscription,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: "codex".into(),
            base_url: String::new(),
            api_key_env: "OPENAI_API_KEY".into(),
            model: String::new(),
            effort: String::new(),
            scopes: vec![WorkerScope::ReadOnly],
            quota_remaining: "unknown".into(),
            enabled: true,
            extra_args: Vec::new(),
            allow_repo_selection: None,
        }
    }

    #[test]
    fn allowlist_env_excludes_api_keys_in_subscription_mode() {
        let entry = sub_entry();
        let env = build_allowlist_worker_env(&entry).unwrap();
        assert!(!env.iter().any(|(k, _)| {
            k.ends_with("_API_KEY")
                || k.starts_with("AWS_")
                || k == "VIRTUAL_ENV"
                || k == "PYTEST_ADDOPTS"
        }));
    }

    #[test]
    fn rejects_invalid_billing_and_non_loopback_local_urls() {
        let mut bad = sub_entry();
        bad.billing_mode = BillingMode::MeteredApi;
        assert!(validate_billing_policy(&bad).is_err());

        let mut credits = sub_entry();
        credits.billing_mode = BillingMode::AccountCredits;
        credits.overage_policy = OveragePolicy::ForbidOverage;
        assert!(validate_billing_policy(&credits).is_err());

        assert!(validate_local_loopback_url("http://127.0.0.1:11434/v1").is_ok());
        assert!(validate_local_loopback_url("http://localhost:8000/v1").is_ok());
        assert!(validate_local_loopback_url("https://api.openai.com/v1").is_err());
        assert!(validate_local_loopback_url("http://8.8.8.8:8000/v1").is_err());
    }

    #[test]
    fn classifies_capacity_quota_refusal_and_claude_is_error_quirk() {
        assert!(matches!(
            classify_worker_outcome(
                ProviderKind::Codex,
                1,
                "",
                "Selected model is at capacity"
            ),
            WorkerSignal::ServerOverloaded { .. }
        ));
        assert!(matches!(
            classify_worker_outcome(
                ProviderKind::Claude,
                0,
                r#"{"is_error":true,"result":"Usage limit exceeded"}"#,
                ""
            ),
            WorkerSignal::UsageLimitExceeded { .. }
        ));
        assert!(matches!(
            classify_worker_outcome(
                ProviderKind::Claude,
                1,
                "I cannot fulfill this request due to safety policy.",
                ""
            ),
            WorkerSignal::ProviderRefusal { .. }
        ));
        assert!(matches!(
            classify_worker_outcome(ProviderKind::Claude, 0, "", ""),
            WorkerSignal::ExecutionError { .. }
        ));
        assert!(matches!(
            classify_worker_outcome(ProviderKind::Claude, 0, "not-json", ""),
            WorkerSignal::ExecutionError { .. }
        ));
        assert!(matches!(
            classify_worker_outcome(
                ProviderKind::Agy,
                0,
                r#"{"status":"ERROR","message":"Usage limit exceeded"}"#,
                ""
            ),
            WorkerSignal::UsageLimitExceeded { .. }
        ));
        assert!(matches!(
            classify_worker_outcome(
                ProviderKind::Agy,
                0,
                r#"{"status":"INVALID","error":"Bad prompt"}"#,
                ""
            ),
            WorkerSignal::ExecutionError { .. }
        ));
    }

    #[test]
    fn detects_sandbox_block_warnings_without_false_positives() {
        let git_warn = detect_sandbox_block_warnings(
            "fatal: gitfile does not point to a valid repository",
            "",
        );
        assert_eq!(git_warn.len(), 1);
        assert!(git_warn[0].contains("Git sandbox block"));

        let test_warn = detect_sandbox_block_warnings(
            "Summary: implemented fix, but could not run tests; 'npm' is not recognized.",
            "",
        );
        assert_eq!(test_warn.len(), 1);
        assert!(test_warn[0].contains("do NOT treat exit 0 as tests passing"));

        let clean = detect_sandbox_block_warnings("All 12 tests passed.", "");
        assert!(clean.is_empty());

        let git_lock = detect_sandbox_block_warnings(
            "fatal: Unable to create '/repo/.git/index.lock': Permission denied",
            "",
        );
        assert_eq!(git_lock.len(), 1);
        assert!(git_lock[0].contains("Git sandbox block"));

        let module_err = detect_sandbox_block_warnings(
            "Error: Cannot find module 'vitest'\n  code: 'MODULE_NOT_FOUND'",
            "",
        );
        assert_eq!(module_err.len(), 1);
        assert!(module_err[0].contains("do NOT treat exit 0 as tests passing"));

        let resolved_prose = detect_sandbox_block_warnings(
            "Fixed 'Cannot find module' by correcting the import. All 12 tests passed.",
            "",
        );
        assert!(resolved_prose.is_empty());
    }
}
