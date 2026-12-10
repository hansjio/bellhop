//! Tier-1 provider adapters (`claude`, `codex`, `agy`, `gemini`, and local OpenAI-compatible HTTP).

pub mod cli_adapters;
pub mod local_http;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use tempfile::TempDir;

use crate::firewall::{
    BillingAudit, WorkerSignal, build_allowlist_worker_env, classify_worker_outcome,
    validate_billing_policy,
};
use crate::global_config::{
    AuthRoute, BillingMode, GlobalConfig, OveragePolicy, ProviderEntry, ProviderKind, WorkerScope,
};
use crate::process::run_argv_allowlist_env;
use crate::{BellhopError, Result};

/// Request sent to a configured provider bucket.
#[derive(Debug, Clone)]
pub struct ProviderRequest {
    pub prompt: String,
    pub scope: WorkerScope,
    pub model_override: Option<String>,
    pub effort_override: Option<String>,
    pub timeout_secs: u64,
}

/// Canonical model family (`"anthropic"`, `"openai"`, `"google"`, or `"local"`).
/// Ensures cross-family blind review never pairs `agy`-hosted Claude with `claude` CLI.
pub fn canonical_model_family(kind: ProviderKind, model: &str) -> &'static str {
    let m = model.trim().to_ascii_lowercase();
    if m.contains("claude") || m.contains("sonnet") || m.contains("opus") || m.contains("haiku") {
        return "anthropic";
    }
    if m.contains("gpt")
        || m.contains("codex")
        || m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.contains("sol")
        || m.contains("astra")
        || m.contains("luna")
    {
        return "openai";
    }
    if m.contains("gemini") || m.contains("neon") || m.contains("hydrogen") {
        return "google";
    }
    match kind {
        ProviderKind::Claude => "anthropic",
        ProviderKind::Codex => "openai",
        ProviderKind::Agy | ProviderKind::Gemini => "google",
        ProviderKind::OpenaiCompatible => "local",
    }
}

/// Structured execution result from a provider run.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderResult {
    pub provider: String,
    pub kind: ProviderKind,
    pub model: String,
    pub effort: String,
    pub scope: WorkerScope,
    pub billing_audit: String,
    pub quota_remaining: String,
    pub exit_code: i32,
    pub timed_out: bool,
    pub duration_ms: u64,
    pub signal: String,
    pub output: String,
    pub stderr: String,
}

/// Execute `req` against `entry` inside `workdir`, enforcing scope, billing firewall,
/// allowlist environment, and MCP isolation.
pub fn run_provider(
    name: &str,
    entry: &ProviderEntry,
    req: &ProviderRequest,
    workdir: &Path,
) -> Result<ProviderResult> {
    if !entry.enabled {
        return Err(BellhopError::Config(format!(
            "Provider '{name}' is disabled in config.toml."
        )));
    }
    if !entry.scopes.contains(&req.scope) {
        return Err(BellhopError::Trust(format!(
            "Provider '{name}' is not permitted for scope {:?}.",
            req.scope
        )));
    }

    let audit: BillingAudit = validate_billing_policy(entry)?;
    let mut allowlist_env = build_allowlist_worker_env(entry)?;
    let _worker_lock = crate::hooks::guard::WorkerLockGuard::acquire(workdir, name).ok();
    allowlist_env.retain(|(k, _)| k != "BELLHOP_DEPTH");
    allowlist_env.push(("BELLHOP_DEPTH".to_string(), "1".to_string()));

    if entry.kind == ProviderKind::OpenaiCompatible {
        return local_http::run_openai_compatible(name, entry, req, &audit);
    }

    let scratch = TempDir::new()?;
    if entry.kind == ProviderKind::Codex {
        let codex_home = cli_adapters::prepare_ephemeral_codex_home(entry, req, scratch.path())?;
        allowlist_env.retain(|(k, _)| k != "CODEX_HOME");
        allowlist_env.push((
            "CODEX_HOME".to_string(),
            codex_home.to_string_lossy().into_owned(),
        ));
    }
    let (argv, stdin_prompt) = cli_adapters::build_isolated_cli_argv(entry, req, scratch.path())?;
    let out = run_argv_allowlist_env(
        &argv,
        workdir,
        Some(Duration::from_secs(req.timeout_secs)),
        &allowlist_env,
        stdin_prompt.as_deref(),
    )?;

    let signal = classify_worker_outcome(entry.kind, out.exit_code, &out.stdout, &out.stderr);
    let signal_label = match &signal {
        WorkerSignal::Success => "success".to_string(),
        WorkerSignal::ServerOverloaded { detail } => format!("server_overloaded: {detail}"),
        WorkerSignal::UsageLimitExceeded { detail } => format!("usage_limit_exceeded: {detail}"),
        WorkerSignal::ProviderRefusal { detail } => format!("provider_refusal: {detail}"),
        WorkerSignal::ExecutionError { detail } => format!("execution_error: {detail}"),
    };

    let resolved_model = req
        .model_override
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(entry.model.trim());
    let resolved_effort = req
        .effort_override
        .as_deref()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or(entry.effort.trim());
    let model_label = resolved_label(resolved_model);
    let effort_label = resolved_label(resolved_effort);

    Ok(ProviderResult {
        provider: name.to_string(),
        kind: entry.kind,
        model: model_label,
        effort: effort_label,
        scope: req.scope,
        billing_audit: audit.overage_status,
        quota_remaining: entry.quota_remaining.clone(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
        signal: signal_label,
        output: out.stdout,
        stderr: out.stderr,
    })
}

fn resolved_label(val: &str) -> String {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        "<cli-default>".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Resolve an executable on `PATH` (handling Windows `.exe`/`.cmd`/`.bat` shims).
pub fn resolve_executable(cmd_name: &str) -> Option<PathBuf> {
    let trimmed = cmd_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = PathBuf::from(trimmed);
    if direct.is_file() {
        return Some(direct);
    }

    let path_env = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let candidates: Vec<String> = if Path::new(trimmed).extension().is_none() {
        vec![
            format!("{trimmed}.exe"),
            format!("{trimmed}.cmd"),
            format!("{trimmed}.bat"),
            trimmed.to_string(),
        ]
    } else {
        vec![trimmed.to_string()]
    };
    #[cfg(not(windows))]
    let candidates = vec![trimmed.to_string()];

    for dir in std::env::split_paths(&path_env) {
        for cand in &candidates {
            let full = dir.join(cand);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

/// Detect installed CLI tools and optionally probe local OpenAI-compatible HTTP servers.
pub fn detect_installed_providers(probe_local: bool) -> BTreeMap<String, ProviderEntry> {
    let mut found = BTreeMap::new();

    for (name, kind, cmd) in [
        ("claude", ProviderKind::Claude, "claude"),
        ("codex", ProviderKind::Codex, "codex"),
        ("agy", ProviderKind::Agy, "agy"),
        ("gemini", ProviderKind::Gemini, "gemini"),
    ] {
        if resolve_executable(cmd).is_some() {
            found.insert(
                name.to_string(),
                ProviderEntry {
                    kind,
                    auth_route: AuthRoute::Subscription,
                    billing_mode: BillingMode::IncludedOnly,
                    overage_policy: OveragePolicy::ForbidOverage,
                    command: cmd.to_string(),
                    base_url: String::new(),
                    api_key_env: String::new(),
                    model: String::new(),
                    effort: String::new(),
                    scopes: vec![WorkerScope::ReadOnly, WorkerScope::WorktreeWrite],
                    quota_remaining: "unknown".to_string(),
                    enabled: true,
                    extra_args: Vec::new(),
                    allow_repo_selection: None,
                },
            );
        }
    }

    if probe_local {
        for (name, url) in [
            ("omlx", "http://127.0.0.1:8000/v1"),
            ("ollama", "http://127.0.0.1:11434/v1"),
            ("lmstudio", "http://127.0.0.1:1234/v1"),
        ] {
            if let Some(first_model) = local_http::probe_local_openai_endpoint(url) {
                found.insert(
                    name.to_string(),
                    ProviderEntry {
                        kind: ProviderKind::OpenaiCompatible,
                        auth_route: AuthRoute::Local,
                        billing_mode: BillingMode::IncludedOnly,
                        overage_policy: OveragePolicy::ForbidOverage,
                        command: String::new(),
                        base_url: url.to_string(),
                        api_key_env: String::new(),
                        model: first_model,
                        effort: String::new(),
                        scopes: vec![WorkerScope::ReadOnly, WorkerScope::WorktreeWrite],
                        quota_remaining: "local".to_string(),
                        enabled: true,
                        extra_args: Vec::new(),
                        allow_repo_selection: None,
                    },
                );
            }
        }
    }

    found
}

/// Detect providers and merge any missing entries into `~/.config/bellhop-ai/config.toml`.
pub fn setup_global_config(
    config_path: Option<&Path>,
    probe_local: bool,
    dry_run: bool,
) -> Result<(PathBuf, GlobalConfig, Vec<String>)> {
    let (path, loaded) = GlobalConfig::load_or_default(config_path)?;
    let mut cfg = loaded.config;
    let detected = detect_installed_providers(probe_local);
    let detected_names: Vec<String> = detected.keys().cloned().collect();

    for (name, entry) in detected {
        cfg.providers.entry(name).or_insert(entry);
    }
    cfg.populate_default_roles();

    if !dry_run {
        cfg.save(Some(&path))?;
    }
    Ok((path, cfg, detected_names))
}
