//! Version-gated native harness hook dispatcher (`claude`, `codex`, `agy`).
//!
//! Eliminates shell-script wrappers by routing harness events directly into one
//! compiled Rust binary with strict recursion protection and bounded `Stop` loops.

pub mod guard;
pub mod install;
pub mod policy;

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{ProjectConfig, StopHookMode};
use crate::git::GitRunner;
use crate::handoff::generate_handoff;
use crate::verify::{VerifyOptions, VerifyStatus, verify_repo};
use crate::{BellhopError, Result};

use guard::{MAX_STOP_BLOCKS, StopGuardState, compute_dirty_diff_hash, is_delegated_worker};

/// Supported AI coding harnesses for native hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HookHarness {
    Claude,
    Codex,
    Agy,
    Git,
}

impl HookHarness {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
            Self::Git => "git",
        }
    }
}

/// Supported harness hook events (never aliased across incompatible harness contracts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HookEvent {
    PreToolUse,
    Stop,
    PreCompact,
    SessionStart,
    PreInvocation,
    PostInvocation,
}

/// Outcome returned by [`dispatch_hook`] for the CLI layer to emit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HookOutcome {
    pub exit_code: u8,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub blocked: bool,
    pub reason: Option<String>,
    pub skipped_reason: Option<String>,
}

impl HookOutcome {
    fn allow_noop(skipped_reason: Option<&str>) -> Self {
        Self {
            exit_code: 0,
            stdout: None,
            stderr: None,
            blocked: false,
            reason: None,
            skipped_reason: skipped_reason.map(str::to_string),
        }
    }
}

const READ_ONLY_TOOL_NAMES: &[&str] = &[
    "read",
    "glob",
    "grep",
    "ls",
    "view",
    "read_file",
    "view_file",
    "list_dir",
    "grep_search",
    "find_by_name",
    "view_file_outline",
    "view_code_item",
];

/// Dispatch a single native hook event for `harness` and `event`.
pub fn dispatch_hook(
    harness: HookHarness,
    event: HookEvent,
    stdin_json: &str,
    repo_override: Option<&Path>,
) -> HookOutcome {
    dispatch_hook_with_mode(harness, event, stdin_json, repo_override, None)
}

/// Dispatch a single native hook event with an optional explicit [`StopHookMode`] override.
pub fn dispatch_hook_with_mode(
    harness: HookHarness,
    event: HookEvent,
    stdin_json: &str,
    repo_override: Option<&Path>,
    stop_mode_override: Option<StopHookMode>,
) -> HookOutcome {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dispatch_inner(harness, event, stdin_json, repo_override, stop_mode_override)
    }));

    match harness {
        HookHarness::Agy => match res {
            Ok(Ok(mut out)) => {
                // Antigravity (`agy`) treats any non-zero exit as fail-closed tool lock.
                out.exit_code = 0;
                out
            }
            Ok(Err(err)) => HookOutcome {
                exit_code: 0,
                stdout: None,
                stderr: Some(format!("bellhop-ai hook agy error (fail-open): {err}")),
                blocked: false,
                reason: None,
                skipped_reason: Some("agy_error_fail_open".to_string()),
            },
            Err(_) => HookOutcome {
                exit_code: 0,
                stdout: None,
                stderr: Some("bellhop-ai hook agy panic recovered (fail-open)".to_string()),
                blocked: false,
                reason: None,
                skipped_reason: Some("agy_panic_fail_open".to_string()),
            },
        },
        HookHarness::Claude => match res {
            Ok(Ok(out)) => out,
            // Claude Code treats unexpected stderr/malformed stdout on fail-open as
            // "hook gave no usable answer"; emit a silent exit-0 allow no-op instead.
            Ok(Err(_)) => HookOutcome::allow_noop(Some("claude_error_fail_open")),
            Err(_) => HookOutcome::allow_noop(Some("claude_panic_fail_open")),
        },
        HookHarness::Codex | HookHarness::Git => match res {
            Ok(Ok(out)) => out,
            Ok(Err(err)) => HookOutcome {
                exit_code: 0,
                stdout: None,
                stderr: Some(format!("bellhop-ai hook error: {err}")),
                blocked: false,
                reason: None,
                skipped_reason: Some("hook_error_fail_open".to_string()),
            },
            Err(_) => HookOutcome {
                exit_code: 0,
                stdout: None,
                stderr: Some("bellhop-ai hook panic recovered (fail-open)".to_string()),
                blocked: false,
                reason: None,
                skipped_reason: Some("hook_panic_fail_open".to_string()),
            },
        },
    }
}

fn dispatch_inner(
    harness: HookHarness,
    event: HookEvent,
    stdin_json: &str,
    repo_override: Option<&Path>,
    stop_mode_override: Option<StopHookMode>,
) -> Result<HookOutcome> {
    let payload: Value = if stdin_json.trim().is_empty() {
        Value::Object(Default::default())
    } else {
        serde_json::from_str(stdin_json).unwrap_or_else(|_| Value::Object(Default::default()))
    };

    let target_paths = extract_target_paths(&payload);
    let Some(git) = discover_repo(repo_override, &payload, &target_paths) else {
        return Ok(HookOutcome::allow_noop(Some("not_a_git_repo")));
    };
    let repo_root = git.repo_root().to_path_buf();

    if is_delegated_worker(&repo_root) {
        return Ok(HookOutcome::allow_noop(Some("delegated_worker")));
    }

    match event {
        HookEvent::PreToolUse | HookEvent::PreInvocation => {
            handle_pre_tool_use(harness, event, &repo_root, &payload, &target_paths)
        }
        HookEvent::PreCompact => {
            let _ = generate_handoff(&repo_root, None, None);
            Ok(HookOutcome::allow_noop(Some("pre_compact_handoff")))
        }
        HookEvent::SessionStart => handle_session_start(harness, &git, &repo_root),
        HookEvent::PostInvocation => handle_post_invocation(&git, &repo_root),
        HookEvent::Stop => handle_stop(&git, &repo_root, &payload, stop_mode_override),
    }
}

fn handle_pre_tool_use(
    harness: HookHarness,
    event: HookEvent,
    repo_root: &Path,
    payload: &Value,
    target_paths: &[String],
) -> Result<HookOutcome> {
    let secret_hits: Vec<String> = target_paths
        .iter()
        .filter(|raw| policy::is_secret_path(raw))
        .cloned()
        .collect();
    if !secret_hits.is_empty() {
        let reason = format!(
            "Bellhop blocked access to secret file(s): {}",
            secret_hits.join(", ")
        );
        return Ok(block_pre_tool_outcome(harness, event, reason));
    }

    let secret_globs: Vec<String> = extract_search_globs(payload)
        .into_iter()
        .filter(|g| policy::is_secret_glob(g))
        .collect();
    if !secret_globs.is_empty() {
        let reason = format!(
            "Bellhop blocked search glob targeting secret file(s): {}",
            secret_globs.join(", ")
        );
        return Ok(block_pre_tool_outcome(harness, event, reason));
    }

    let cfg = ProjectConfig::load_from_repo(repo_root)?.config;
    let globset = policy::build_protected_globset(&cfg.protected_paths)?;

    if let Some(cmd) = policy::extract_shell_command(payload)
        && let Some(reason) = policy::check_shell_command(&cmd, repo_root, &globset)
    {
        return Ok(block_pre_tool_outcome(harness, event, reason));
    }

    if is_read_only_tool(payload) || target_paths.is_empty() {
        return Ok(HookOutcome::allow_noop(None));
    }

    let mut matched = Vec::new();
    for raw in target_paths {
        if let Some(rel) = policy::normalize_repo_relative(repo_root, raw)
            && !globset.matches(&rel).is_empty()
            && !matched.contains(&rel)
        {
            matched.push(rel);
        }
    }

    if matched.is_empty() {
        return Ok(HookOutcome::allow_noop(None));
    }

    let reason = format!(
        "Bellhop blocked edit to protected path(s): {}",
        matched.join(", ")
    );
    Ok(block_pre_tool_outcome(harness, event, reason))
}

fn block_pre_tool_outcome(harness: HookHarness, event: HookEvent, reason: String) -> HookOutcome {
    match harness {
        HookHarness::Claude => {
            let event_name = match event {
                HookEvent::PreInvocation => "PreInvocation",
                _ => "PreToolUse",
            };
            let stdout = serde_json::to_string(&json!({
                "hookSpecificOutput": {
                    "hookEventName": event_name,
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                }
            }))
            .unwrap();
            HookOutcome {
                exit_code: 0,
                stdout: Some(stdout),
                stderr: None,
                blocked: true,
                reason: Some(reason),
                skipped_reason: None,
            }
        }
        HookHarness::Codex | HookHarness::Git => HookOutcome {
            exit_code: 2,
            stdout: None,
            stderr: Some(reason.clone()),
            blocked: true,
            reason: Some(reason),
            skipped_reason: None,
        },
        HookHarness::Agy => {
            let stdout = serde_json::to_string(&json!({
                "decision": "block",
                "reason": reason,
            }))
            .unwrap();
            HookOutcome {
                exit_code: 0,
                stdout: Some(stdout),
                stderr: None,
                blocked: true,
                reason: Some(reason),
                skipped_reason: None,
            }
        }
    }
}

fn handle_session_start(
    harness: HookHarness,
    git: &GitRunner,
    repo_root: &Path,
) -> Result<HookOutcome> {
    let head_sha = git.head_sha()?;
    let Some(saved) = crate::handoff::read_saved_handoff_next(repo_root, &head_sha) else {
        return Ok(HookOutcome::allow_noop(Some("no_explicit_next_step")));
    };
    if saved.is_stale {
        return Ok(HookOutcome::allow_noop(Some("handoff_next_stale")));
    }
    if harness == HookHarness::Claude {
        let short_sha = &saved.written_sha[..saved.written_sha.len().min(7)];
        let context = format!(
            "Bellhop saved next step (at {short_sha}): {}",
            saved.next_step
        );
        let stdout = serde_json::to_string(&json!({
            "hookSpecificOutput": {
                "hookEventName": "SessionStart",
                "additionalContext": context,
            }
        }))
        .unwrap();
        return Ok(HookOutcome {
            exit_code: 0,
            stdout: Some(stdout),
            stderr: None,
            blocked: false,
            reason: None,
            skipped_reason: None,
        });
    }
    Ok(HookOutcome::allow_noop(None))
}

fn handle_post_invocation(git: &GitRunner, repo_root: &Path) -> Result<HookOutcome> {
    if compute_dirty_diff_hash(git)?.is_some() {
        let _ = generate_handoff(repo_root, None, None);
    }
    Ok(HookOutcome::allow_noop(Some("post_invocation_checkpoint")))
}

fn handle_stop(
    git: &GitRunner,
    repo_root: &Path,
    payload: &Value,
    stop_mode_override: Option<StopHookMode>,
) -> Result<HookOutcome> {
    let Some(diff_hash) = compute_dirty_diff_hash(git)? else {
        return Ok(HookOutcome::allow_noop(Some("clean_working_tree")));
    };

    let session_id = extract_session_id(payload);
    let mut guard_state = StopGuardState::load(repo_root)?;
    if guard_state.should_allow_due_to_cap(&session_id, &diff_hash) {
        return Ok(HookOutcome::allow_noop(Some("stop_guard_cap_reached")));
    }

    let mode = match stop_mode_override {
        Some(m) => m,
        None => ProjectConfig::load_from_repo(repo_root)
            .map(|c| c.config.stop_hook_mode)
            .unwrap_or_default(),
    };

    let opts = VerifyOptions {
        allow_dirty: true,
        skip_tests: mode == StopHookMode::Fast,
        is_human_tty: false,
        prompt_trust_if_interactive: false,
        show_progress: false,
        timeout_secs: 60,
        ..VerifyOptions::default()
    };

    match verify_repo(repo_root, &opts) {
        Ok(report) if report.status == VerifyStatus::Blocked => {
            let count = guard_state.record_block(&session_id, &diff_hash);
            let _ = guard_state.save(repo_root);
            let _ = generate_handoff(repo_root, None, Some(&report));

            let summary = report
                .hard_blocks
                .iter()
                .take(3)
                .map(|b| format!("[{}] {}", b.rule_id, b.message))
                .collect::<Vec<_>>()
                .join("; ");
            let reason = format!(
                "Bellhop Truth Gate blocked ({count}/{MAX_STOP_BLOCKS}): {summary}"
            );
            // Strictly top-level {decision, reason} only (Codex Stop enforces deny_unknown_fields).
            let stdout = serde_json::to_string(&json!({
                "decision": "block",
                "reason": reason,
            }))
            .unwrap();
            Ok(HookOutcome {
                exit_code: 0,
                stdout: Some(stdout),
                stderr: None,
                blocked: true,
                reason: Some(reason),
                skipped_reason: None,
            })
        }
        Ok(report) => {
            if guard_state.clear_session(&session_id) {
                let _ = guard_state.save(repo_root);
            }
            let _ = generate_handoff(repo_root, None, Some(&report));
            Ok(HookOutcome::allow_noop(None))
        }
        Err(BellhopError::Trust(msg)) => Ok(HookOutcome {
            exit_code: 0,
            stdout: None,
            stderr: Some(format!("bellhop-ai hook stop skipped (untrusted): {msg}")),
            blocked: false,
            reason: None,
            skipped_reason: Some("untrusted_test_command".to_string()),
        }),
        Err(err) => Err(err),
    }
}

fn discover_repo(
    repo_override: Option<&Path>,
    payload: &Value,
    target_paths: &[String],
) -> Option<GitRunner> {
    if let Some(p) = repo_override
        && let Ok(g) = GitRunner::discover(p)
    {
        return Some(g);
    }
    for key in ["cwd", "workspace_root", "repo_root", "working_directory"] {
        if let Some(dir) = payload.get(key).and_then(Value::as_str)
            && !dir.trim().is_empty()
            && let Ok(g) = GitRunner::discover(dir)
        {
            return Some(g);
        }
    }
    for raw in target_paths {
        let candidate = Path::new(raw);
        let dir = if candidate.is_dir() {
            Some(candidate)
        } else {
            candidate.parent().filter(|p| !p.as_os_str().is_empty())
        };
        if let Some(d) = dir
            && let Ok(g) = GitRunner::discover(d)
        {
            return Some(g);
        }
    }
    std::env::current_dir()
        .ok()
        .and_then(|cwd| GitRunner::discover(cwd).ok())
}

fn is_read_only_tool(payload: &Value) -> bool {
    let Some(name) = payload
        .get("tool_name")
        .or_else(|| payload.get("toolName"))
        .and_then(Value::as_str)
    else {
        return false;
    };
    let lower = name.trim().to_ascii_lowercase();
    READ_ONLY_TOOL_NAMES.contains(&lower.as_str())
}

fn extract_session_id(payload: &Value) -> String {
    for key in ["session_id", "conversation_id", "sessionId", "conversationId"] {
        if let Some(val) = payload.get(key).and_then(Value::as_str) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "default".to_string()
}

fn extract_target_paths(payload: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut collect_from = |obj: &Value| {
        for key in [
            "file_path",
            "path",
            "target_file",
            "TargetFile",
            "notebook_path",
            "destination_path",
            "file",
        ] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                let trimmed = s.trim();
                if !trimmed.is_empty() && !out.contains(&trimmed.to_string()) {
                    out.push(trimmed.to_string());
                }
            }
        }
        for arr_key in ["paths", "target_files", "files"] {
            if let Some(arr) = obj.get(arr_key).and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        let trimmed = s.trim();
                        if !trimmed.is_empty() && !out.contains(&trimmed.to_string()) {
                            out.push(trimmed.to_string());
                        }
                    }
                }
            }
        }
    };

    if let Some(ti) = payload.get("tool_input") {
        collect_from(ti);
    }
    collect_from(payload);
    out
}

fn extract_search_globs(payload: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut collect_from = |obj: &Value| {
        for key in ["glob", "file_pattern", "include", "pattern_glob"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                let trimmed = s.trim();
                if !trimmed.is_empty() && !out.contains(&trimmed.to_string()) {
                    out.push(trimmed.to_string());
                }
            }
        }
    };
    if let Some(ti) = payload.get("tool_input") {
        collect_from(ti);
    }
    collect_from(payload);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    fn init_repo() -> TempDir {
        let dir = TempDir::new().unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-b", "main"])
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success()
        );
        let git = GitRunner::new(dir.path()).unwrap();
        git.run_checked(&["config", "user.name", "Bellhop Test"]).unwrap();
        git.run_checked(&["config", "user.email", "bellhop-test.invalid"])
            .unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "# rules\n").unwrap();
        std::fs::write(dir.path().join("lib.rs"), "pub fn v() -> i32 { 1 }\n").unwrap();
        git.run_checked(&["add", "AGENTS.md", "lib.rs"]).unwrap();
        git.run_checked(&["commit", "-m", "initial"]).unwrap();
        dir
    }

    #[test]
    fn worker_lock_causes_immediate_noop() {
        let repo = init_repo();
        let _lock = guard::WorkerLockGuard::acquire(repo.path(), "claude").unwrap();
        let payload = r#"{"tool_name":"Edit","tool_input":{"file_path":"AGENTS.md"}}"#;
        let out = dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, payload, Some(repo.path()));
        assert_eq!(out.exit_code, 0);
        assert!(!out.blocked);
        assert_eq!(out.skipped_reason.as_deref(), Some("delegated_worker"));
    }

    #[test]
    fn pre_tool_use_blocks_protected_paths_per_harness_contract() {
        let repo = init_repo();
        let payload = r#"{"tool_name":"Edit","tool_input":{"file_path":"AGENTS.md"}}"#;

        let claude = dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, payload, Some(repo.path()));
        assert_eq!(claude.exit_code, 0);
        assert!(claude.blocked);
        let parsed: Value = serde_json::from_str(claude.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(parsed["hookSpecificOutput"]["permissionDecision"], "deny");

        let codex = dispatch_hook(HookHarness::Codex, HookEvent::PreToolUse, payload, Some(repo.path()));
        assert_eq!(codex.exit_code, 2);
        assert!(codex.blocked);
        assert!(codex.stderr.unwrap().contains("AGENTS.md"));

        let agy = dispatch_hook(HookHarness::Agy, HookEvent::PreToolUse, payload, Some(repo.path()));
        assert_eq!(agy.exit_code, 0);
        assert!(agy.blocked);
        let parsed_agy: Value = serde_json::from_str(agy.stdout.as_deref().unwrap()).unwrap();
        assert_eq!(parsed_agy["decision"], "block");

        // Read-only tools must not be blocked on AGENTS.md, but MUST be blocked on secrets.
        let read_payload = r#"{"tool_name":"Read","tool_input":{"file_path":"AGENTS.md"}}"#;
        let allowed = dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, read_payload, Some(repo.path()));
        assert!(!allowed.blocked);

        let read_env = r#"{"tool_name":"Read","tool_input":{"file_path":".env"}}"#;
        assert!(dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, read_env, Some(repo.path())).blocked);

        let read_example = r#"{"tool_name":"Read","tool_input":{"file_path":".env.example"}}"#;
        assert!(!dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, read_example, Some(repo.path())).blocked);

        let upper_env = r#"{"tool_name":"Edit","tool_input":{"file_path":".ENV"}}"#;
        assert!(dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, upper_env, Some(repo.path())).blocked);

        let bash_cat = r#"{"tool_name":"Bash","tool_input":{"command":"cat .env"}}"#;
        assert!(dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, bash_cat, Some(repo.path())).blocked);

        let bash_write = r#"{"tool_name":"Bash","tool_input":{"command":"echo X=1 >> .env"}}"#;
        assert!(dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, bash_write, Some(repo.path())).blocked);

        let grep_glob_env = r#"{"tool_name":"Grep","tool_input":{"pattern":"TOKEN","path":".","glob":".env*"}}"#;
        assert!(dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, grep_glob_env, Some(repo.path())).blocked);

        let grep_glob_rs = r#"{"tool_name":"Grep","tool_input":{"pattern":"fn","path":".","glob":"*.rs"}}"#;
        assert!(!dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, grep_glob_rs, Some(repo.path())).blocked);

        let git_show_env = r#"{"tool_name":"Bash","tool_input":{"command":"git show HEAD:.env"}}"#;
        assert!(dispatch_hook(HookHarness::Claude, HookEvent::PreToolUse, git_show_env, Some(repo.path())).blocked);
    }

    #[test]
    fn pre_compact_preserves_next_and_session_start_surfaces_inline_only_when_fresh() {
        let repo = init_repo();

        // 1. Generic PreCompact without explicit --next -> SessionStart stays quiet.
        let compact =
            dispatch_hook(HookHarness::Claude, HookEvent::PreCompact, "{}", Some(repo.path()));
        assert_eq!(compact.exit_code, 0);
        assert!(repo.path().join(".bellhop/HANDOFF.md").is_file());
        let quiet = dispatch_hook(
            HookHarness::Claude,
            HookEvent::SessionStart,
            "{}",
            Some(repo.path()),
        );
        assert_eq!(quiet.exit_code, 0);
        assert!(quiet.stdout.is_none());
        assert_eq!(quiet.skipped_reason.as_deref(), Some("no_explicit_next_step"));

        // 2. Explicit --next survives PreCompact and surfaces inline on SessionStart.
        generate_handoff(repo.path(), Some("SENTINEL step"), None).unwrap();
        let compact_again =
            dispatch_hook(HookHarness::Claude, HookEvent::PreCompact, "{}", Some(repo.path()));
        assert_eq!(compact_again.exit_code, 0);
        let handoff_text = std::fs::read_to_string(repo.path().join(".bellhop/HANDOFF.md")).unwrap();
        assert!(handoff_text.contains("SENTINEL step"));

        let start = dispatch_hook(
            HookHarness::Claude,
            HookEvent::SessionStart,
            "{}",
            Some(repo.path()),
        );
        assert_eq!(start.exit_code, 0);
        let parsed: Value = serde_json::from_str(start.stdout.as_deref().unwrap()).unwrap();
        let ctx = parsed["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(ctx.contains("SENTINEL step"), "ctx={ctx}");

        // 3. After HEAD moves, PreCompact still preserves SENTINEL with stale note,
        // and SessionStart stays quiet so it doesn't compete with stale advice.
        std::fs::write(repo.path().join("lib.rs"), "pub fn v() -> i32 { 2 }\n").unwrap();
        let git = GitRunner::new(repo.path()).unwrap();
        git.run_checked(&["add", "lib.rs"]).unwrap();
        git.run_checked(&["commit", "-m", "advance head"]).unwrap();

        let compact_moved =
            dispatch_hook(HookHarness::Claude, HookEvent::PreCompact, "{}", Some(repo.path()));
        assert_eq!(compact_moved.exit_code, 0);
        let moved_text = std::fs::read_to_string(repo.path().join(".bellhop/HANDOFF.md")).unwrap();
        assert!(moved_text.contains("SENTINEL step"));
        assert!(moved_text.contains("HEAD moved"));

        let start_stale = dispatch_hook(
            HookHarness::Claude,
            HookEvent::SessionStart,
            "{}",
            Some(repo.path()),
        );
        assert_eq!(start_stale.exit_code, 0);
        assert!(start_stale.stdout.is_none());
        assert_eq!(start_stale.skipped_reason.as_deref(), Some("handoff_next_stale"));
    }

    #[test]
    fn stop_skips_clean_tree_and_caps_blocks_at_two() {
        let repo = init_repo();
        let clean = dispatch_hook(HookHarness::Codex, HookEvent::Stop, r#"{"session_id":"s1"}"#, Some(repo.path()));
        assert_eq!(clean.exit_code, 0);
        assert!(!clean.blocked);
        assert_eq!(clean.skipped_reason.as_deref(), Some("clean_working_tree"));

        // Edit protected AGENTS.md so verify_repo hits Tier-1 Hard Block.
        std::fs::write(repo.path().join("AGENTS.md"), "# tampered\n").unwrap();
        for expected_idx in 1..=2 {
            let res = dispatch_hook(
                HookHarness::Codex,
                HookEvent::Stop,
                r#"{"session_id":"s1"}"#,
                Some(repo.path()),
            );
            assert_eq!(res.exit_code, 0);
            assert!(res.blocked, "block {expected_idx} should block");
            let val: Value = serde_json::from_str(res.stdout.as_deref().unwrap()).unwrap();
            let obj = val.as_object().unwrap();
            assert_eq!(obj.len(), 2, "Codex Stop denies unknown fields");
            assert_eq!(obj["decision"], "block");
            assert!(obj["reason"].as_str().unwrap().contains(&format!("{expected_idx}/2")));
        }

        // 3rd attempt with unchanged diff hash must allow exit via stop_guard cap.
        let third = dispatch_hook(
            HookHarness::Codex,
            HookEvent::Stop,
            r#"{"session_id":"s1"}"#,
            Some(repo.path()),
        );
        assert_eq!(third.exit_code, 0);
        assert!(!third.blocked);
        assert_eq!(third.skipped_reason.as_deref(), Some("stop_guard_cap_reached"));
    }

    #[test]
    fn fast_stop_mode_skips_slow_test_suite_while_still_catching_tampering() {
        let repo = init_repo();
        std::fs::write(
            repo.path().join(".bellhop.toml"),
            "schema_version = 1\ntest_command = \"command_that_must_not_run\"\n",
        )
        .unwrap();
        let git = GitRunner::new(repo.path()).unwrap();
        git.run_checked(&["add", ".bellhop.toml"]).unwrap();
        git.run_checked(&["commit", "-m", "add config"]).unwrap();

        // Ordinary dirty edit: fast Stop mode skips untrusted/slow test_command and allows quickly.
        std::fs::write(repo.path().join("lib.rs"), "pub fn v() -> i32 { 2 }\n").unwrap();
        let ok = dispatch_hook(
            HookHarness::Claude,
            HookEvent::Stop,
            r#"{"session_id":"fast-1"}"#,
            Some(repo.path()),
        );
        assert_eq!(ok.exit_code, 0);
        assert!(!ok.blocked, "fast Stop should skip test_command: {ok:?}");

        // Full Stop mode runs test_command and blocks on untrusted_command.
        let full = dispatch_hook_with_mode(
            HookHarness::Claude,
            HookEvent::Stop,
            r#"{"session_id":"full-1"}"#,
            Some(repo.path()),
            Some(StopHookMode::Full),
        );
        assert!(full.blocked);
        assert!(
            full.reason
                .as_deref()
                .is_some_and(|r| r.contains("untrusted_command")),
            "reason={:?}",
            full.reason
        );

        // Even in fast mode, deterministic tamper checks (protected path) still block!
        std::fs::write(repo.path().join("AGENTS.md"), "# tampered\n").unwrap();
        let tampered = dispatch_hook(
            HookHarness::Claude,
            HookEvent::Stop,
            r#"{"session_id":"fast-2"}"#,
            Some(repo.path()),
        );
        assert!(tampered.blocked);
    }

    #[test]
    fn claude_fail_open_is_silent_allow_on_malformed_input_and_non_git_dir() {
        let non_git = TempDir::new().unwrap();
        let out_non_git = dispatch_hook(
            HookHarness::Claude,
            HookEvent::PreToolUse,
            r#"{"tool_name":"Bash","tool_input":{"command":"echo ok"}}"#,
            Some(non_git.path()),
        );
        assert_eq!(out_non_git.exit_code, 0);
        assert!(!out_non_git.blocked);
        assert!(out_non_git.stdout.is_none());
        assert!(out_non_git.stderr.is_none());

        let repo = init_repo();
        let out_bad_json = dispatch_hook(
            HookHarness::Claude,
            HookEvent::PreToolUse,
            "{not valid json",
            Some(repo.path()),
        );
        assert_eq!(out_bad_json.exit_code, 0);
        assert!(!out_bad_json.blocked);
        assert!(out_bad_json.stdout.is_none());
        assert!(out_bad_json.stderr.is_none());

        // Broken .bellhop.toml triggers Err in dispatch_inner; Claude must fail open silently.
        std::fs::write(repo.path().join(".bellhop.toml"), "not = [valid toml").unwrap();
        let out_err = dispatch_hook(
            HookHarness::Claude,
            HookEvent::PreToolUse,
            r#"{"tool_name":"Edit","tool_input":{"file_path":"src/lib.rs"}}"#,
            Some(repo.path()),
        );
        assert_eq!(out_err.exit_code, 0);
        assert!(!out_err.blocked);
        assert!(out_err.stdout.is_none());
        assert!(out_err.stderr.is_none());
        assert_eq!(
            out_err.skipped_reason.as_deref(),
            Some("claude_error_fail_open")
        );
    }
}
