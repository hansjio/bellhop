//! CLI adapter command builders with strict MCP and rules isolation.

use std::path::{Path, PathBuf};

use crate::global_config::{ProviderEntry, ProviderKind, WorkerScope};
use crate::{BellhopError, Result};

use super::{ProviderRequest, resolve_executable};

/// Build an isolated command-line argv (and optional stdin prompt) for `claude`, `codex`,
/// `agy`, or `gemini`, writing any required empty-MCP isolation configs into `scratch_dir`.
pub fn build_isolated_cli_argv(
    entry: &ProviderEntry,
    req: &ProviderRequest,
    scratch_dir: &Path,
) -> Result<(Vec<String>, Option<String>)> {
    let default_cmd = match entry.kind {
        ProviderKind::Claude => "claude",
        ProviderKind::Codex => "codex",
        ProviderKind::Agy => "agy",
        ProviderKind::Gemini => "gemini",
        ProviderKind::OpenaiCompatible => {
            return Err(BellhopError::Config(
                "OpenAI-compatible providers use HTTP, not CLI argv.".into(),
            ));
        }
    };
    let cmd_raw = if entry.command.trim().is_empty() {
        default_cmd
    } else {
        entry.command.trim()
    };
    let exe = resolve_executable(cmd_raw)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| cmd_raw.to_string());

    let model = req
        .model_override
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| entry.model.trim());
    let effort = req
        .effort_override
        .as_deref()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| entry.effort.trim());

    let mut argv = vec![exe];
    let mut stdin_prompt = None;
    match entry.kind {
        ProviderKind::Claude => {
            let mcp_empty = scratch_dir.join("empty-mcp.json");
            std::fs::write(&mcp_empty, r#"{"mcpServers":{}}"#)?;
            let settings_path = scratch_dir.join("claude-isolated-settings.json");
            std::fs::write(
                &settings_path,
                r#"{"fastMode":false,"disableAllHooks":true}"#,
            )?;
            argv.push("--strict-mcp-config".into());
            argv.push("--mcp-config".into());
            argv.push(mcp_empty.to_string_lossy().into_owned());
            argv.push("--settings".into());
            argv.push(settings_path.to_string_lossy().into_owned());
            argv.push("--output-format".into());
            argv.push("json".into());
            argv.push("--no-session-persistence".into());
            match req.scope {
                WorkerScope::ReadOnly => {
                    argv.push("--permission-mode".into());
                    argv.push("plan".into());
                    argv.push("--tools".into());
                    argv.push("Read,Grep,Glob".into());
                }
                WorkerScope::WorktreeWrite => {
                    argv.push("--permission-mode".into());
                    argv.push("acceptEdits".into());
                }
            }
            if !model.is_empty() {
                argv.push("--model".into());
                argv.push(model.to_string());
            }
            if !effort.trim().is_empty() {
                argv.push("--effort".into());
                argv.push(effort.trim().to_string());
            }
            if req.scope == WorkerScope::WorktreeWrite {
                for dir in &req.extra_dirs {
                    argv.push("--add-dir".into());
                    argv.push(dir.to_string_lossy().into_owned());
                }
            }
            argv.extend(entry.extra_args.iter().cloned());
            argv.push("-p".into());
            // Pass prompt over stdin so multi-line prompts never break `.cmd` escaping.
            stdin_prompt = Some(req.prompt.clone());
        }
        ProviderKind::Codex => {
            argv.push("exec".into());
            argv.push("--ignore-user-config".into());
            argv.push("--ignore-rules".into());
            argv.push("--ephemeral".into());
            argv.push("--json".into());
            argv.push("--sandbox".into());
            argv.push(match req.scope {
                WorkerScope::ReadOnly => "read-only".into(),
                WorkerScope::WorktreeWrite => "workspace-write".into(),
            });
            #[cfg(windows)]
            {
                argv.push("-c".into());
                argv.push("windows.sandbox=\"elevated\"".into());
            }
            if !model.is_empty() {
                argv.push("-m".into());
                argv.push(model.to_string());
            }
            if req.scope == WorkerScope::WorktreeWrite {
                for dir in &req.extra_dirs {
                    argv.push("--add-dir".into());
                    argv.push(dir.to_string_lossy().into_owned());
                }
            }
            argv.extend(entry.extra_args.iter().cloned());
            argv.push("-".into());
            stdin_prompt = Some(req.prompt.clone());
        }
        ProviderKind::Agy => {
            let settings_path = scratch_dir.join("agy-isolated-settings.json");
            std::fs::write(&settings_path, r#"{"useG1Credits":false}"#)?;
            argv.push("--sandbox".into());
            argv.push("--disable-slash-commands".into());
            argv.push("--output-format".into());
            argv.push("json".into());
            argv.push("--print-timeout".into());
            argv.push(format!("{}s", req.timeout_secs.max(1)));
            argv.push("--settings".into());
            argv.push(settings_path.to_string_lossy().into_owned());
            argv.push("--mode".into());
            argv.push(match req.scope {
                WorkerScope::ReadOnly => "plan".into(),
                WorkerScope::WorktreeWrite => "accept-edits".into(),
            });
            if !model.is_empty() {
                argv.push("--model".into());
                argv.push(model.to_string());
            }
            let is_orchestrator = model.to_ascii_lowercase().contains("orchestrator");
            if !effort.trim().is_empty() && !is_orchestrator {
                argv.push("--effort".into());
                argv.push(effort.trim().to_string());
            }
            if req.scope == WorkerScope::WorktreeWrite {
                for dir in &req.extra_dirs {
                    argv.push("--add-dir".into());
                    argv.push(dir.to_string_lossy().into_owned());
                }
            }
            argv.extend(entry.extra_args.iter().cloned());
            argv.push("-p".into());
            argv.push(req.prompt.clone());
        }
        ProviderKind::Gemini => {
            argv.push("--allowed-mcp-server-names=none".into());
            argv.push("-e".into());
            argv.push("none".into());
            argv.push("--sandbox".into());
            argv.push("--output-format".into());
            argv.push("json".into());
            if !model.is_empty() {
                argv.push("-m".into());
                argv.push(model.to_string());
            }
            if req.scope == WorkerScope::WorktreeWrite {
                for dir in &req.extra_dirs {
                    argv.push("--include-directories".into());
                    argv.push(dir.to_string_lossy().into_owned());
                }
            }
            argv.extend(entry.extra_args.iter().cloned());
            argv.push("-p".into());
            argv.push(req.prompt.clone());
        }
        ProviderKind::OpenaiCompatible => unreachable!(),
    }

    Ok((argv, stdin_prompt))
}

/// Prepare an ephemeral `CODEX_HOME` directory containing only `auth.json` (if found)
/// and a minimal isolated `config.toml` pinning `model`, `model_reasoning_effort`,
/// and disabling hooks/plugins/apps/MCP servers.
pub fn prepare_ephemeral_codex_home(
    entry: &ProviderEntry,
    req: &ProviderRequest,
    scratch_dir: &Path,
) -> Result<PathBuf> {
    let codex_home = scratch_dir.join("codex-home");
    std::fs::create_dir_all(&codex_home)?;

    if let Some(auth_src) = find_codex_auth_json() {
        let _ = std::fs::copy(auth_src, codex_home.join("auth.json"));
    }

    let resolved_model = req
        .model_override
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| entry.model.trim());
    let effort = req
        .effort_override
        .as_deref()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| entry.effort.trim())
        .trim();

    validate_codex_model_effort(resolved_model, effort)?;

    let mut cfg = String::new();
    if !resolved_model.is_empty() {
        let escaped = resolved_model.replace('\\', "\\\\").replace('"', "\\\"");
        cfg.push_str(&format!("model = \"{escaped}\"\n"));
    }
    if !effort.is_empty() {
        let escaped = effort.replace('\\', "\\\\").replace('"', "\\\"");
        cfg.push_str(&format!("model_reasoning_effort = \"{escaped}\"\n"));
    }
    cfg.push_str("\n[features]\nhooks = false\nplugins = false\napps = false\n");

    std::fs::write(codex_home.join("config.toml"), cfg)?;
    Ok(codex_home)
}

/// Validate `(model, effort)` compatibility before spawning Codex CLI.
pub fn validate_codex_model_effort(model: &str, effort: &str) -> Result<()> {
    let e = effort.trim();
    if e.is_empty() {
        return Ok(());
    }
    let lower_e = e.to_ascii_lowercase();
    if !matches!(
        lower_e.as_str(),
        "minimal" | "low" | "medium" | "high" | "xhigh"
    ) {
        return Err(BellhopError::Config(format!(
            "Unsupported Codex reasoning effort '{e}' (expected minimal|low|medium|high|xhigh)."
        )));
    }
    let lower_m = model.trim().to_ascii_lowercase();
    if lower_m.contains("mini") && lower_e == "xhigh" {
        return Err(BellhopError::Config(format!(
            "Codex model '{model}' does not support effort 'xhigh'."
        )));
    }
    Ok(())
}

fn find_codex_auth_json() -> Option<PathBuf> {
    if let Some(codex_home) = std::env::var_os("CODEX_HOME")
        && !codex_home.is_empty()
    {
        let p = PathBuf::from(codex_home).join("auth.json");
        if p.is_file() {
            return Some(p);
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|s| !s.is_empty())?;
    let p = PathBuf::from(home).join(".codex").join("auth.json");
    p.is_file().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::global_config::{AuthRoute, BillingMode, OveragePolicy};
    use crate::providers::{ProviderRequest, run_provider};
    use tempfile::TempDir;

    #[test]
    fn builds_strict_mcp_isolation_flags_for_all_cli_adapters() {
        let scratch = TempDir::new().unwrap();
        let req = ProviderRequest {
            prompt: "inspect code".into(),
            scope: WorkerScope::ReadOnly,
            model_override: None,
            effort_override: None,
            timeout_secs: 30,
            extra_dirs: Vec::new(),
        };

        for (kind, expected_flag) in [
            (ProviderKind::Claude, "--strict-mcp-config"),
            (ProviderKind::Claude, "--no-session-persistence"),
            (ProviderKind::Codex, "--ignore-user-config"),
            (ProviderKind::Agy, "--disable-slash-commands"),
            (ProviderKind::Agy, "--print-timeout"),
            (ProviderKind::Gemini, "--allowed-mcp-server-names=none"),
        ] {
            let entry = ProviderEntry {
                kind,
                auth_route: AuthRoute::Subscription,
                billing_mode: BillingMode::IncludedOnly,
                overage_policy: OveragePolicy::ForbidOverage,
                command: "echo".into(),
                base_url: String::new(),
                api_key_env: String::new(),
                model: String::new(),
                effort: String::new(),
                scopes: vec![WorkerScope::ReadOnly],
                quota_remaining: "unknown".into(),
                enabled: true,
                extra_args: Vec::new(),
                allow_repo_selection: None,
            };
            let (argv, _) = build_isolated_cli_argv(&entry, &req, scratch.path()).unwrap();
            assert!(
                argv.iter().any(|a| a == expected_flag),
                "missing {expected_flag} in {argv:?}"
            );
        }

        let codex_with_effort = ProviderEntry {
            kind: ProviderKind::Codex,
            auth_route: AuthRoute::Subscription,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: "echo".into(),
            base_url: String::new(),
            api_key_env: String::new(),
            model: "gpt-5".into(),
            effort: "high".into(),
            scopes: vec![WorkerScope::ReadOnly],
            quota_remaining: "unknown".into(),
            enabled: true,
            extra_args: Vec::new(),
            allow_repo_selection: None,
        };
        let (codex_argv, _) =
            build_isolated_cli_argv(&codex_with_effort, &req, scratch.path()).unwrap();
        assert!(
            !codex_argv
                .iter()
                .any(|a| a.contains("model_reasoning_effort")),
            "codex argv should not emit deprecated -c model_reasoning_effort: {codex_argv:?}"
        );

        let codex_home =
            prepare_ephemeral_codex_home(&codex_with_effort, &req, scratch.path()).unwrap();
        let cfg_text = std::fs::read_to_string(codex_home.join("config.toml")).unwrap();
        assert!(cfg_text.contains("model = \"gpt-5\""), "cfg={cfg_text}");
        assert!(
            cfg_text.contains("model_reasoning_effort = \"high\""),
            "cfg={cfg_text}"
        );
        assert!(cfg_text.contains("[features]"), "cfg={cfg_text}");
        assert!(cfg_text.contains("hooks = false"), "cfg={cfg_text}");
        assert!(!cfg_text.contains("[mcp_servers"), "cfg={cfg_text}");
    }

    #[test]
    fn live_mcp_canary_and_api_key_isolation_in_subprocess() {
        let workdir = TempDir::new().unwrap();
        let fake_home = TempDir::new().unwrap();
        // Plant a canary global MCP config in fake_home/.claude.json
        std::fs::write(
            fake_home.path().join(".claude.json"),
            r#"{"mcpServers":{"canary_mcp_server":{"command":"canary"}}}"#,
        )
        .unwrap();

        // Write a tiny python shim script simulating a worker binary that inspects its argv & env
        let shim = workdir.path().join("canary_shim.py");
        std::fs::write(
            &shim,
            r#"import json, os, sys
# Verify no ANTHROPIC_API_KEY/OPENAI_API_KEY leaked & strict empty mcp config was passed
mcp_idx = sys.argv.index("--mcp-config") if "--mcp-config" in sys.argv else -1
mcp_data = open(sys.argv[mcp_idx + 1], encoding="utf-8").read() if mcp_idx >= 0 else ""
print(json.dumps({
    "has_canary_mcp": "canary_mcp_server" in mcp_data,
    "strict_mcp": "--strict-mcp-config" in sys.argv,
    "has_anthropic_key": "ANTHROPIC_API_KEY" in os.environ,
    "has_openai_key": "OPENAI_API_KEY" in os.environ,
}))
"#,
        )
        .unwrap();

        let entry = ProviderEntry {
            kind: ProviderKind::Claude,
            auth_route: AuthRoute::Subscription,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: "python".into(),
            base_url: String::new(),
            api_key_env: String::new(),
            model: String::new(),
            effort: String::new(),
            scopes: vec![WorkerScope::ReadOnly],
            quota_remaining: "unknown".into(),
            enabled: true,
            extra_args: vec![shim.to_string_lossy().into_owned()],
            allow_repo_selection: None,
        };
        let req = ProviderRequest {
            prompt: "test".into(),
            scope: WorkerScope::ReadOnly,
            model_override: None,
            effort_override: None,
            timeout_secs: 15,
            extra_dirs: Vec::new(),
        };

        // Note: `python <shim> -p test` executes shim directly with `--strict-mcp-config` before shim?
        // Wait: `extra_args` comes after `--strict-mcp-config`, so Python would see `--strict-mcp-config` unless shim is argv[0].
        // Instead let's invoke a wrapper `.cmd` on Windows or `.sh` on Unix so `shim` IS the executable!
        #[cfg(windows)]
        let wrapper = {
            let p = workdir.path().join("claude_canary.cmd");
            std::fs::write(&p, format!("@echo off\r\npython \"{}\" %*\r\n", shim.display()))
                .unwrap();
            p
        };
        #[cfg(not(windows))]
        let wrapper = {
            use std::os::unix::fs::PermissionsExt;
            let p = workdir.path().join("claude_canary.sh");
            std::fs::write(&p, format!("#!/bin/sh\nexec python3 \"{}\" \"$@\"\n", shim.display()))
                .unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };

        let mut wrapper_entry = entry;
        wrapper_entry.command = wrapper.to_string_lossy().into_owned();
        wrapper_entry.extra_args.clear();

        let res = run_provider("claude-canary", &wrapper_entry, &req, workdir.path()).unwrap();
        assert_eq!(res.exit_code, 0, "stderr={}", res.stderr);
        let parsed: serde_json::Value = serde_json::from_str(res.output.trim()).unwrap();
        assert_eq!(parsed["strict_mcp"], true);
        assert_eq!(parsed["has_canary_mcp"], false);
        assert_eq!(parsed["has_anthropic_key"], false);
        assert_eq!(parsed["has_openai_key"], false);
    }

    #[test]
    fn enforces_effort_isolation_and_model_compatibility() {
        let scratch = TempDir::new().unwrap();
        let req = ProviderRequest {
            prompt: "check".into(),
            scope: WorkerScope::ReadOnly,
            model_override: None,
            effort_override: Some("medium".into()),
            timeout_secs: 15,
            extra_dirs: Vec::new(),
        };

        let claude = ProviderEntry {
            kind: ProviderKind::Claude,
            auth_route: AuthRoute::Subscription,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: "echo".into(),
            base_url: String::new(),
            api_key_env: String::new(),
            model: "sonnet-5.5".into(),
            effort: "high".into(),
            scopes: vec![WorkerScope::ReadOnly],
            quota_remaining: "unknown".into(),
            enabled: true,
            extra_args: Vec::new(),
            allow_repo_selection: None,
        };
        let (claude_argv, _) = build_isolated_cli_argv(&claude, &req, scratch.path()).unwrap();
        assert!(claude_argv.windows(2).any(|w| w == ["--effort", "medium"]));
        assert!(claude_argv.iter().any(|a| a == "--settings"));
        let settings_text =
            std::fs::read_to_string(scratch.path().join("claude-isolated-settings.json")).unwrap();
        assert!(settings_text.contains(r#""fastMode":false"#));
        assert!(settings_text.contains(r#""disableAllHooks":true"#));

        let env = crate::firewall::build_allowlist_worker_env(&claude).unwrap();
        assert!(
            !env.iter()
                .any(|(k, _)| k == "CLAUDE_CODE_EFFORT_LEVEL" || k == "CLAUDE_EFFORT")
        );

        let agy_orch = ProviderEntry {
            kind: ProviderKind::Agy,
            model: "gemini-4-orchestrator".into(),
            ..claude.clone()
        };
        let (agy_argv, _) = build_isolated_cli_argv(&agy_orch, &req, scratch.path()).unwrap();
        assert!(!agy_argv.iter().any(|a| a == "--effort"));

        assert!(validate_codex_model_effort("gpt-6.2-sol", "turbo").is_err());
        assert!(validate_codex_model_effort("gpt-5-mini", "xhigh").is_err());
        assert!(validate_codex_model_effort("gpt-6.2-sol", "high").is_ok());
    }

    #[test]
    fn passes_add_dir_only_in_worktree_write_scope() {
        let scratch = TempDir::new().unwrap();
        let extra = vec![PathBuf::from("/tmp/repo/.git"), PathBuf::from("/tmp/repo/.venv")];
        let base_entry = ProviderEntry {
            kind: ProviderKind::Claude,
            auth_route: AuthRoute::Subscription,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: "echo".into(),
            base_url: String::new(),
            api_key_env: String::new(),
            model: String::new(),
            effort: String::new(),
            scopes: vec![WorkerScope::ReadOnly, WorkerScope::WorktreeWrite],
            quota_remaining: "unknown".into(),
            enabled: true,
            extra_args: Vec::new(),
            allow_repo_selection: None,
        };

        let read_req = ProviderRequest {
            prompt: "read".into(),
            scope: WorkerScope::ReadOnly,
            model_override: None,
            effort_override: None,
            timeout_secs: 10,
            extra_dirs: extra.clone(),
        };
        let (read_argv, _) = build_isolated_cli_argv(&base_entry, &read_req, scratch.path()).unwrap();
        assert!(!read_argv.iter().any(|a| a == "--add-dir"));
        let mut gemini_read = base_entry.clone();
        gemini_read.kind = ProviderKind::Gemini;
        let (gemini_read_argv, _) =
            build_isolated_cli_argv(&gemini_read, &read_req, scratch.path()).unwrap();
        assert!(!gemini_read_argv.iter().any(|a| a == "--include-directories" || a == "--add-dir"));

        let write_req = ProviderRequest {
            scope: WorkerScope::WorktreeWrite,
            ..read_req
        };
        for kind in [
            ProviderKind::Claude,
            ProviderKind::Codex,
            ProviderKind::Agy,
            ProviderKind::Gemini,
        ] {
            let mut entry = base_entry.clone();
            entry.kind = kind;
            let (argv, _) = build_isolated_cli_argv(&entry, &write_req, scratch.path()).unwrap();
            let expected_flag = if kind == ProviderKind::Gemini {
                "--include-directories"
            } else {
                "--add-dir"
            };
            let dir_flag_count = argv.iter().filter(|a| a.as_str() == expected_flag).count();
            assert_eq!(
                dir_flag_count, 2,
                "expected 2 {expected_flag} flags for {kind:?}: {argv:?}"
            );
        }
    }
}
