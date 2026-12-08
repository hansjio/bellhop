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

    // Detect `claude -p` exit 0 with `is_error: true` or overage rejection (`#38673`).
    if kind == ProviderKind::Claude
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim())
        && val.get("is_error").and_then(|v| v.as_bool()) == Some(true)
    {
        let msg = val
            .get("result")
            .and_then(|v| v.as_str())
            .unwrap_or("Claude returned is_error=true")
            .to_string();
        return classify_error_text(msg);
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

fn first_non_empty_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("worker exited with error")
        .to_string()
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
    }
}
