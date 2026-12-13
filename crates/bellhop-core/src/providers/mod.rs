//! Tier-1 provider adapters (`claude`, `codex`, `agy`, `gemini`, and local OpenAI-compatible HTTP).

pub mod cli_adapters;
pub mod codex_home;
pub mod local_http;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use tempfile::TempDir;

use crate::firewall::{
    BillingAudit, WorkerSignal, build_allowlist_worker_env, classify_worker_outcome,
    detect_sandbox_block_warnings, validate_billing_policy,
};
use crate::git::GitRunner;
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
    /// Extra directories (e.g. git common-dir, external venv root, `node_modules`)
    /// granted to sandboxed `WorktreeWrite` workers via `--add-dir`.
    pub extra_dirs: Vec<PathBuf>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sandbox_warnings: Vec<String>,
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

    if req.scope == WorkerScope::WorktreeWrite
        && let Some(node_modules) = req
            .extra_dirs
            .iter()
            .find(|p| p.file_name().and_then(|n| n.to_str()) == Some("node_modules"))
    {
        if !allowlist_env.iter().any(|(k, _)| k == "NODE_PATH") {
            allowlist_env.push((
                "NODE_PATH".to_string(),
                node_modules.to_string_lossy().into_owned(),
            ));
        }
        append_node_bin_to_path(&mut allowlist_env, workdir, node_modules);
    }

    let scratch = TempDir::new()?;
    let mut _codex_home_guard = None;
    if entry.kind == ProviderKind::Codex {
        let guard = codex_home::prepare_codex_home(entry, req, scratch.path())?;
        #[cfg(windows)]
        if !codex_home::codex_windows_sandbox_is_initialized(guard.path()) {
            use std::io::Write;
            eprintln!(
                "bellhop-ai: Codex Windows sandbox setup not found in '{}' — administrator approval (UAC) is needed once on this first run.",
                guard.path().display()
            );
            let _ = std::io::stderr().flush();
        }
        allowlist_env.retain(|(k, _)| k != "CODEX_HOME");
        allowlist_env.push((
            "CODEX_HOME".to_string(),
            guard.path().to_string_lossy().into_owned(),
        ));
        _codex_home_guard = Some(guard);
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
    let sandbox_warnings = detect_sandbox_block_warnings(&out.stdout, &out.stderr);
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
        sandbox_warnings,
    })
}

/// Collect external directories needed by a sandboxed `WorktreeWrite` worker:
/// 1. Git common directory (`git rev-parse --git-common-dir`), so `git status`/`commit` work.
/// 2. External Python venv / interpreter directory named in `test_command`.
/// 3. Main-repo `node_modules` directory when Node/npm tooling is present.
///
/// Strictly excludes `workdir` and `repo_root` itself.
pub fn collect_worktree_extra_dirs(
    repo_root: &Path,
    workdir: &Path,
    test_command: &str,
) -> Vec<PathBuf> {
    let canon_repo = dunce::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let canon_work = dunce::canonicalize(workdir).unwrap_or_else(|_| workdir.to_path_buf());
    let mut dirs = Vec::new();
    let mut push_unique = |candidate: PathBuf| {
        let canon = dunce::canonicalize(&candidate).unwrap_or(candidate);
        if !canon.is_dir() || canon.parent().is_none() || canon == canon_work || canon == canon_repo {
            return;
        }
        if !dirs.contains(&canon) {
            dirs.push(canon);
        }
    };

    if let Ok(git) = GitRunner::new(&canon_work)
        && let Ok(common_raw) = git.run_checked(&["rev-parse", "--git-common-dir"])
    {
        let raw = PathBuf::from(common_raw.trim());
        let resolved = if raw.is_absolute() {
            raw
        } else {
            canon_work.join(raw)
        };
        push_unique(resolved);
    }

    if let Some(first_tok) = first_command_token(test_command) {
        let exe_path = PathBuf::from(&first_tok);
        let resolved = if exe_path.is_absolute() {
            exe_path
        } else if first_tok.contains('/') || first_tok.contains('\\') {
            canon_repo.join(exe_path)
        } else {
            PathBuf::new()
        };
        let canon_resolved = dunce::canonicalize(&resolved).unwrap_or(resolved);
        if canon_resolved.exists()
            && !canon_resolved.starts_with(&canon_work)
            && let Some(parent) = canon_resolved.parent()
        {
            let is_bin_dir = parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("Scripts") || n == "bin");
            let grant_dir = if is_bin_dir {
                parent.parent().unwrap_or(parent)
            } else {
                parent
            };
            let canon_grant =
                dunce::canonicalize(grant_dir).unwrap_or_else(|_| grant_dir.to_path_buf());
            if canon_grant.parent().is_some()
                && (canon_grant.starts_with(&canon_repo)
                    || canon_grant.join("pyvenv.cfg").is_file())
            {
                push_unique(canon_grant);
            }
        }
    }

    let lower_cmd = test_command.to_ascii_lowercase();
    let uses_node = canon_repo.join("package.json").is_file()
        || lower_cmd.contains("npm")
        || lower_cmd.contains("npx")
        || lower_cmd.contains("pnpm")
        || lower_cmd.contains("yarn")
        || lower_cmd.contains("node");
    let node_modules = canon_repo.join("node_modules");
    if uses_node && node_modules.is_dir() && !node_modules.starts_with(&canon_work) {
        push_unique(node_modules);
    }

    dirs
}

fn append_node_bin_to_path(
    allowlist_env: &mut Vec<(String, String)>,
    workdir: &Path,
    node_modules: &Path,
) {
    let ext_bin = node_modules.join(".bin");
    if !ext_bin.is_dir() {
        return;
    }
    let local_bin = workdir.join("node_modules").join(".bin");
    let existing_idx = allowlist_env
        .iter()
        .position(|(k, _)| k.eq_ignore_ascii_case("PATH"));
    let mut paths: Vec<PathBuf> = existing_idx
        .map(|idx| std::env::split_paths(&allowlist_env[idx].1).collect())
        .unwrap_or_default();

    if local_bin.is_dir() && !paths.contains(&local_bin) {
        paths.insert(0, local_bin);
    }
    if !paths.contains(&ext_bin) {
        paths.push(ext_bin);
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        let joined_str = joined.to_string_lossy().into_owned();
        if let Some(idx) = existing_idx {
            allowlist_env[idx].1 = joined_str;
        } else {
            allowlist_env.push(("PATH".to_string(), joined_str));
        }
    }
}

fn first_command_token(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(quote) = trimmed.chars().next().filter(|&c| c == '"' || c == '\'') {
        let rest = &trimmed[quote.len_utf8()..];
        let end = rest.find(quote)?;
        return Some(rest[..end].to_string());
    }
    trimmed.split_whitespace().next().map(str::to_string)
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn collect_worktree_extra_dirs_includes_git_common_venv_and_node_modules() {
        let repo_dir = TempDir::new().unwrap();
        let wt_parent = TempDir::new().unwrap();
        let wt_dir = wt_parent.path().join("wt1");

        let init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo_dir.path())
            .output()
            .unwrap();
        assert!(init.status.success());

        let git = GitRunner::new(repo_dir.path()).unwrap();
        git.run_checked(&["config", "user.name", "ExtraDir Test"]).unwrap();
        git.run_checked(&["config", "user.email", "extradev.invalid"]).unwrap();
        std::fs::write(repo_dir.path().join("package.json"), "{}").unwrap();
        std::fs::create_dir_all(repo_dir.path().join("node_modules")).unwrap();
        std::fs::create_dir_all(repo_dir.path().join(".venv/Scripts")).unwrap();
        std::fs::write(repo_dir.path().join(".venv/Scripts/python.exe"), "").unwrap();
        std::fs::write(repo_dir.path().join("README.md"), "hi\n").unwrap();
        git.run_checked(&["add", "README.md", "package.json"]).unwrap();
        git.run_checked(&["commit", "-m", "init"]).unwrap();
        git.run_checked(&[
            "worktree",
            "add",
            "-b",
            "bellhop/t1",
            wt_dir.to_str().unwrap(),
            "HEAD",
        ])
        .unwrap();

        let extra = collect_worktree_extra_dirs(
            repo_dir.path(),
            &wt_dir,
            ".venv/Scripts/python.exe -m pytest",
        );
        let canon_repo = dunce::canonicalize(repo_dir.path()).unwrap();
        let canon_wt = dunce::canonicalize(&wt_dir).unwrap();
        assert!(!extra.contains(&canon_repo));
        assert!(!extra.contains(&canon_wt));
        assert!(extra.contains(&canon_repo.join(".git")));
        assert!(extra.contains(&canon_repo.join(".venv")));
        assert!(extra.contains(&canon_repo.join("node_modules")));

        // External system binary without pyvenv.cfg must never be granted (e.g. /bin/sh -> /)
        let sys_dir = TempDir::new().unwrap();
        let sys_bin = sys_dir.path().join("bin");
        std::fs::create_dir_all(&sys_bin).unwrap();
        let fake_sh = sys_bin.join("sh");
        std::fs::write(&fake_sh, "").unwrap();
        let sys_cmd = format!("\"{}\" -c true", fake_sh.display());
        let sys_extra = collect_worktree_extra_dirs(repo_dir.path(), &wt_dir, &sys_cmd);
        let canon_sys = dunce::canonicalize(sys_dir.path()).unwrap();
        assert!(!sys_extra.contains(&canon_sys));

        // External venv with pyvenv.cfg IS granted
        std::fs::write(sys_dir.path().join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        let venv_extra = collect_worktree_extra_dirs(repo_dir.path(), &wt_dir, &sys_cmd);
        assert!(venv_extra.contains(&canon_sys));
    }

    #[test]
    fn append_node_bin_to_path_prefers_worktree_local_bin_over_external() {
        let wt = TempDir::new().unwrap();
        let repo = TempDir::new().unwrap();
        let local_bin = wt.path().join("node_modules").join(".bin");
        let ext_modules = repo.path().join("node_modules");
        let ext_bin = ext_modules.join(".bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        std::fs::create_dir_all(&ext_bin).unwrap();

        let mut env = vec![("PATH".to_string(), "/usr/bin".to_string())];
        append_node_bin_to_path(&mut env, wt.path(), &ext_modules);

        let path_val = env.iter().find(|(k, _)| k == "PATH").unwrap().1.clone();
        let parts: Vec<PathBuf> = std::env::split_paths(&path_val).collect();
        let local_pos = parts.iter().position(|p| p == &local_bin).unwrap();
        let ext_pos = parts.iter().position(|p| p == &ext_bin).unwrap();
        assert!(local_pos < ext_pos, "local .bin should precede external .bin: {parts:?}");
    }
}
