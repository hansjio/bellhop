use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::Value;
use tempfile::TempDir;

fn bellhop_bin() -> &'static str {
    env!("CARGO_BIN_EXE_bellhop-ai")
}

fn init_git_repo() -> TempDir {
    let dir = TempDir::new().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.name", "Bellhop Test"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.email", "bellhop-test.invalid"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(dir.path().join("AGENTS.md"), "# rules\n").unwrap();
    std::fs::write(dir.path().join("src.rs"), "pub fn ok() -> i32 { 1 }\n").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "AGENTS.md", "src.rs"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "initial"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    dir
}

fn run_hook_stdin(args: &[&str], stdin_json: &str) -> std::process::Output {
    let mut child = Command::new(bellhop_bin())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_json.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn cli_hook_blocks_protected_edits_for_claude_codex_and_agy() {
    let repo = init_git_repo();
    let repo_str = repo.path().to_string_lossy().into_owned();
    let payload = r#"{"tool_name":"Edit","tool_input":{"file_path":"AGENTS.md"}}"#;

    let claude = run_hook_stdin(&["hook", "claude", "pre-tool-use", "--repo", &repo_str], payload);
    assert!(claude.status.success());
    let claude_json: Value = serde_json::from_slice(&claude.stdout).unwrap();
    assert_eq!(claude_json["hookSpecificOutput"]["permissionDecision"], "deny");

    let codex = run_hook_stdin(&["hook", "codex", "pre-tool-use", "--repo", &repo_str], payload);
    assert_eq!(codex.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&codex.stderr).contains("AGENTS.md"));

    let agy = run_hook_stdin(&["hook", "agy", "pre-tool-use", "--repo", &repo_str], payload);
    assert!(agy.status.success());
    let agy_json: Value = serde_json::from_slice(&agy.stdout).unwrap();
    assert_eq!(agy_json["decision"], "block");
}

#[test]
fn cli_hook_blocks_case_variant_secrets_secret_reads_and_shell_escapes() {
    let repo = init_git_repo();
    let repo_str = repo.path().to_string_lossy().into_owned();

    for deny_payload in [
        r#"{"tool_name":"Edit","tool_input":{"file_path":".ENV"}}"#,
        r#"{"tool_name":"Read","tool_input":{"file_path":".env"}}"#,
        r#"{"tool_name":"Bash","tool_input":{"command":"cat .env"}}"#,
        r#"{"tool_name":"Bash","tool_input":{"command":"echo X=1 >> .env"}}"#,
        r#"{"tool_name":"Grep","tool_input":{"pattern":"TOKEN","path":".","glob":".env*"}}"#,
        r#"{"tool_name":"Bash","tool_input":{"command":"git show HEAD:.env"}}"#,
    ] {
        let out = run_hook_stdin(&["hook", "claude", "pre-tool-use", "--repo", &repo_str], deny_payload);
        assert!(out.status.success());
        let val: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            val["hookSpecificOutput"]["permissionDecision"], "deny",
            "expected deny for payload {deny_payload}"
        );
    }

    for allow_payload in [
        r#"{"tool_name":"Read","tool_input":{"file_path":".env.example"}}"#,
        r#"{"tool_name":"Read","tool_input":{"file_path":"AGENTS.md"}}"#,
        r#"{"tool_name":"Bash","tool_input":{"command":"cat AGENTS.md"}}"#,
        r#"{"tool_name":"Grep","tool_input":{"pattern":"pub","path":".","glob":"*.rs"}}"#,
        r#"{"tool_name":"Bash","tool_input":{"command":"git show HEAD:.env.example"}}"#,
    ] {
        let out = run_hook_stdin(&["hook", "claude", "pre-tool-use", "--repo", &repo_str], allow_payload);
        assert!(out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stdout).trim().is_empty(),
            "expected allow for payload {allow_payload}"
        );
    }
}

#[test]
fn cli_hook_codex_stop_respects_worker_lock_and_two_block_cap() {
    let repo = init_git_repo();
    let repo_str = repo.path().to_string_lossy().into_owned();
    std::fs::write(repo.path().join("AGENTS.md"), "# tampered\n").unwrap();

    // Active worker.lock causes immediate no-op.
    std::fs::create_dir_all(repo.path().join(".bellhop")).unwrap();
    std::fs::write(repo.path().join(".bellhop/worker.lock"), "{}").unwrap();
    let locked = run_hook_stdin(
        &["hook", "codex", "stop", "--repo", &repo_str],
        r#"{"session_id":"cli-1"}"#,
    );
    assert!(locked.status.success());
    assert!(String::from_utf8_lossy(&locked.stdout).trim().is_empty());
    std::fs::remove_file(repo.path().join(".bellhop/worker.lock")).unwrap();

    // Blocks twice, then allows on 3rd attempt with identical diff.
    for idx in 1..=2 {
        let out = run_hook_stdin(
            &["hook", "codex", "stop", "--repo", &repo_str],
            r#"{"session_id":"cli-1"}"#,
        );
        assert!(out.status.success());
        let val: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(val["decision"], "block");
        assert!(val["reason"].as_str().unwrap().contains(&format!("{idx}/2")));
    }

    let third = run_hook_stdin(
        &["hook", "codex", "stop", "--repo", &repo_str],
        r#"{"session_id":"cli-1"}"#,
    );
    assert!(third.status.success());
    assert!(String::from_utf8_lossy(&third.stdout).trim().is_empty());
}

#[test]
fn cli_install_hooks_project_dry_run_json() {
    let repo = init_git_repo();
    let repo_str = repo.path().to_string_lossy().into_owned();
    let out = Command::new(bellhop_bin())
        .args([
            "install-hooks",
            "--scope",
            "project",
            "--repo",
            &repo_str,
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "install-hooks failed: {:?}", out);
    let val: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["dry_run"], true);
    assert_eq!(val["configs"].as_array().unwrap().len(), 3);
    assert!(!repo.path().join(".claude/settings.local.json").exists());
}
