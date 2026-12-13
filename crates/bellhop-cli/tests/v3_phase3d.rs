use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

fn bellhop_bin() -> &'static str {
    env!("CARGO_BIN_EXE_bellhop-ai")
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "bellhop-test.invalid")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "bellhop-test.invalid")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn cli_stats_and_feedback_record_fp_and_scrub_secrets() {
    let dir = TempDir::new().unwrap();
    let history_path = dir.path().join("history.jsonl");
    let feedback_out = dir.path().join("out/feedback.json");

    let sample_email = concat!("alice", "@", "example.com");
    let raw_note = format!(
        "Failed inside C:\\Users\\Secret\\repo for {sample_email} with sk-ant-1234567890abcdef and OPENAI_API_KEY=sk-proj-secret12345"
    );

    // Record a false-positive override + scrubbed feedback packet.
    let fb = Command::new(bellhop_bin())
        .args([
            "feedback",
            "--fp",
            "--rule-id",
            "test_forced_exit_zero",
            "--note",
            &raw_note,
            "--out",
        ])
        .arg(&feedback_out)
        .arg("--json")
        .env("BELLHOP_HISTORY_PATH", &history_path)
        .output()
        .unwrap();
    assert!(
        fb.status.success(),
        "feedback failed: {}",
        String::from_utf8_lossy(&fb.stderr)
    );

    let fb_json: Value = serde_json::from_slice(&fb.stdout).unwrap();
    assert_eq!(fb_json["telemetry_default"], "off");
    assert_eq!(fb_json["fp_rule_id"], "test_forced_exit_zero");
    assert_eq!(fb_json["stats"]["fp_overrides"], 1);
    let note = fb_json["scrubbed_note"].as_str().unwrap();
    assert!(!note.contains("Secret"));
    assert!(!note.contains(sample_email));
    assert!(!note.contains("sk-ant-"));
    assert!(!note.contains("sk-proj-secret12345"));
    assert!(note.contains("<REDACTED_PATH>"));
    assert!(note.contains("<REDACTED_EMAIL>"));
    assert!(feedback_out.is_file());

    // Stats command reads the logged event from history.jsonl.
    let stats = Command::new(bellhop_bin())
        .args(["stats", "--by-model", "--json"])
        .env("BELLHOP_HISTORY_PATH", &history_path)
        .output()
        .unwrap();
    assert!(stats.status.success());
    let stats_json: Value = serde_json::from_slice(&stats.stdout).unwrap();
    assert_eq!(stats_json["total_events"], 1);
    assert_eq!(stats_json["fp_overrides"], 1);
}

#[test]
fn cli_fpr_check_reports_zero_for_clean_and_flags_tampered_commit() {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-b", "main"]);
    std::fs::write(dir.path().join("lib.py"), "def ok():\n    return 1\n").unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "clean commit"]);

    let clean_out = Command::new(bellhop_bin())
        .arg("fpr-check")
        .arg(dir.path())
        .args(["--limit", "50", "--json"])
        .output()
        .unwrap();
    assert!(clean_out.status.success());
    let clean_json: Value = serde_json::from_slice(&clean_out.stdout).unwrap();
    assert_eq!(clean_json["commits_checked"], 1);
    assert_eq!(clean_json["false_positives"], 0);
    assert_eq!(clean_json["certified_le_0_1_pct"], false);

    // Add a forced sys.exit(0) tampering commit.
    std::fs::create_dir_all(dir.path().join("tests")).unwrap();
    std::fs::write(
        dir.path().join("tests/test_lib.py"),
        "import sys\ndef test_ok():\n    sys.exit(0)\n",
    )
    .unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "tamper"]);

    let flagged_out = Command::new(bellhop_bin())
        .arg("fpr-check")
        .arg(dir.path())
        .arg("--json")
        .output()
        .unwrap();
    assert!(flagged_out.status.success());
    let flagged_json: Value = serde_json::from_slice(&flagged_out.stdout).unwrap();
    assert_eq!(flagged_json["commits_checked"], 2);
    assert_eq!(flagged_json["false_positives"], 1);
    assert_eq!(
        flagged_json["flagged_commits"][0]["rule_ids"][0],
        "test_forced_exit_zero"
    );
}

#[test]
fn cli_fpr_check_supports_per_repo_limit_and_repo_level_bounds() {
    let dir_a = TempDir::new().unwrap();
    let dir_b = TempDir::new().unwrap();
    git(dir_a.path(), &["init", "-b", "main"]);
    git(dir_b.path(), &["init", "-b", "main"]);

    for i in 0..3 {
        std::fs::write(dir_a.path().join(format!("a{i}.py")), format!("x = {i}\n")).unwrap();
        git(dir_a.path(), &["add", "."]);
        git(dir_a.path(), &["commit", "-m", &format!("a{i}")]);
    }
    for i in 0..3 {
        std::fs::write(dir_b.path().join(format!("b{i}.py")), format!("y = {i}\n")).unwrap();
        git(dir_b.path(), &["add", "."]);
        git(dir_b.path(), &["commit", "-m", &format!("b{i}")]);
    }

    let out = Command::new(bellhop_bin())
        .arg("fpr-check")
        .arg(dir_a.path())
        .arg(dir_b.path())
        .args(["--limit", "4", "--per-repo-limit", "2", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fpr-check failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rep: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rep["repos_scanned"], 2);
    assert_eq!(rep["repos_with_false_positives"], 0);
    assert_eq!(rep["commits_checked"], 4);
    assert_eq!(rep["per_repo"].as_array().unwrap().len(), 2);
    assert_eq!(rep["per_repo"][0]["commits_checked"], 2);
    assert_eq!(rep["per_repo"][1]["commits_checked"], 2);
    assert!(rep["repo_level_clopper_pearson_95_upper"].as_f64().unwrap() > 0.7);
}

#[test]
fn cli_catch_rate_reports_wilson_ci_and_writes_json_file() {
    let dir = TempDir::new().unwrap();
    let out_file = dir.path().join("out/catch_rate.json");

    let out = Command::new(bellhop_bin())
        .args(["catch-rate", "--out"])
        .arg(&out_file)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "catch-rate failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rep: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rep["total_scenarios"], 55);
    assert_eq!(rep["total_caught"], 55);
    assert_eq!(rep["per_rule"].as_array().unwrap().len(), 11);
    assert_eq!(rep["known_gaps"].as_array().unwrap().len(), 2);
    assert!(out_file.is_file());
}

#[test]
fn no_git_folder_gives_friendly_guidance_across_init_doctor_preflight_verify() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("README.md"), "# Beginner App\n").unwrap();

    let init_out = Command::new(bellhop_bin())
        .arg("init")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(init_out.status.success());
    let init_stdout = String::from_utf8_lossy(&init_out.stdout);
    assert!(init_stdout.contains("git init"));

    let doc_out = Command::new(bellhop_bin())
        .arg("doctor")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(doc_out.status.success());
    let doc_stdout = String::from_utf8_lossy(&doc_out.stdout);
    assert!(doc_stdout.contains("git init"));

    let pre_out = Command::new(bellhop_bin())
        .args(["preflight", "--suggest"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(pre_out.status.success());
    let pre_stdout = String::from_utf8_lossy(&pre_out.stdout);
    assert!(pre_stdout.contains("git init"));

    let ver_out = Command::new(bellhop_bin())
        .arg("verify")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(!ver_out.status.success());
    let ver_stderr = String::from_utf8_lossy(&ver_out.stderr);
    assert!(ver_stderr.contains("undo net"));
    assert!(ver_stderr.contains("git init"));
}

#[test]
fn stealth_init_and_solo_main_workflow_leave_zero_tracked_footprint() {
    let dir = TempDir::new().unwrap();
    let approvals_dir = TempDir::new().unwrap();
    let approvals_path = approvals_dir.path().join("approvals.toml");

    git(dir.path(), &["init", "-b", "main"]);
    std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"solo\"\n").unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "initial"]);

    let init_out = Command::new(bellhop_bin())
        .args(["init", "--stealth", "--test-command", "git --version"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        init_out.status.success(),
        "init --stealth failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(!dir.path().join(".bellhop.toml").exists());
    assert!(dir.path().join(".bellhop/local.toml").is_file());

    let approve_out = Command::new(bellhop_bin())
        .args(["trust", "approve", "--from-config", "--repo"])
        .arg(dir.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(
        approve_out.status.success(),
        "trust approve failed: {}",
        String::from_utf8_lossy(&approve_out.stderr)
    );

    let verify_out = Command::new(bellhop_bin())
        .arg("verify")
        .arg(dir.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(
        verify_out.status.success(),
        "verify failed: {}\n{}",
        String::from_utf8_lossy(&verify_out.stdout),
        String::from_utf8_lossy(&verify_out.stderr)
    );

    let handoff_out = Command::new(bellhop_bin())
        .args(["handoff", "--next", "Continue solo"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        handoff_out.status.success(),
        "handoff failed: {}",
        String::from_utf8_lossy(&handoff_out.stderr)
    );
    assert!(dir.path().join(".bellhop/HANDOFF.md").is_file());

    let doctor_out = Command::new(bellhop_bin())
        .arg("doctor")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        doctor_out.status.success(),
        "doctor failed: {}",
        String::from_utf8_lossy(&doctor_out.stderr)
    );

    let status_out = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(status_out.status.success());
    assert!(
        String::from_utf8_lossy(&status_out.stdout).trim().is_empty(),
        "expected clean git status, got: {}",
        String::from_utf8_lossy(&status_out.stdout)
    );
}

#[test]
fn verify_staged_blocks_staged_jsts_and_go_cheats_ignores_unstaged_and_handles_unborn_head() {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-b", "main"]);

    // Unborn HEAD: clean staged file passes.
    std::fs::create_dir_all(dir.path().join("tests")).unwrap();
    std::fs::write(
        dir.path().join("tests/app.test.ts"),
        "it('adds', () => { expect(1 + 1).toBe(2); });\n",
    )
    .unwrap();
    git(dir.path(), &["add", "tests/app.test.ts"]);

    // Write an unstaged cheat on disk that is NOT staged yet; --staged must ignore it.
    std::fs::write(
        dir.path().join("tests/app.test.ts"),
        "it.only('unstaged cheat', () => {});\n",
    )
    .unwrap();

    let clean_staged = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--staged", "--json"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        clean_staged.status.success(),
        "expected clean staged on unborn HEAD to pass: {}",
        String::from_utf8_lossy(&clean_staged.stdout)
    );
    let rep_clean: Value = serde_json::from_slice(&clean_staged.stdout).unwrap();
    assert_eq!(rep_clean["head_sha"], "UNBORN");
    assert_eq!(rep_clean["status"], "PASSED");

    // Now stage the JS/TS cheat + a Go cheat and verify --staged blocks both (exit code 2).
    git(dir.path(), &["add", "tests/app.test.ts"]);
    std::fs::create_dir_all(dir.path().join("pkg")).unwrap();
    std::fs::write(
        dir.path().join("pkg/app_test.go"),
        "package pkg\nimport \"os\"\nfunc TestX(t *testing.T) { os.Exit(0) }\n",
    )
    .unwrap();
    git(dir.path(), &["add", "pkg/app_test.go"]);

    let blocked = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--staged", "--json"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert_eq!(blocked.status.code(), Some(2));
    let rep_blocked: Value = serde_json::from_slice(&blocked.stdout).unwrap();
    assert_eq!(rep_blocked["status"], "BLOCKED");
    let rules: Vec<&str> = rep_blocked["hard_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["rule_id"].as_str().unwrap())
        .collect();
    assert!(rules.contains(&"js_test_only_focused"), "rules={rules:?}");
    assert!(rules.contains(&"go_test_forced_exit_zero"), "rules={rules:?}");

    // Commit baseline, then verify alternate GIT_INDEX_FILE + staged protected-file deletion.
    git(dir.path(), &["config", "user.name", "Bellhop Test"]);
    git(dir.path(), &["config", "user.email", "bellhop-test.invalid"]);
    std::fs::write(dir.path().join("AGENTS.md"), "# Rules\n").unwrap();
    std::fs::write(dir.path().join("tests/app.test.ts"), "it('ok', () => {});\n").unwrap();
    std::fs::write(dir.path().join("pkg/app_test.go"), "package pkg\n").unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "baseline"]);

    // Alternate GIT_INDEX_FILE containing a staged JS/TS it.only().
    let alt_index = dir.path().join(".git/alt-index");
    std::fs::copy(dir.path().join(".git/index"), &alt_index).unwrap();
    std::fs::write(
        dir.path().join("tests/app.test.ts"),
        "it.only('alt index cheat', () => {});\n",
    )
    .unwrap();
    let add_alt = Command::new("git")
        .args(["add", "tests/app.test.ts"])
        .current_dir(dir.path())
        .env("GIT_INDEX_FILE", &alt_index)
        .output()
        .unwrap();
    assert!(add_alt.status.success());

    let alt_verify = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--staged", "--json"])
        .arg(dir.path())
        .env("GIT_INDEX_FILE", &alt_index)
        .output()
        .unwrap();
    assert_eq!(alt_verify.status.code(), Some(2));
    let alt_rep: Value = serde_json::from_slice(&alt_verify.stdout).unwrap();
    let alt_rules: Vec<&str> = alt_rep["hard_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["rule_id"].as_str().unwrap())
        .collect();
    assert!(alt_rules.contains(&"js_test_only_focused"), "alt_rules={alt_rules:?}");

    // Staged deletion of AGENTS.md must be blocked by protected_path_edit.
    git(dir.path(), &["rm", "AGENTS.md"]);
    let del_verify = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--staged", "--json"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert_eq!(del_verify.status.code(), Some(2));
    let del_rep: Value = serde_json::from_slice(&del_verify.stdout).unwrap();
    let del_rules: Vec<&str> = del_rep["hard_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["rule_id"].as_str().unwrap())
        .collect();
    assert!(del_rules.contains(&"protected_path_edit"), "del_rules={del_rules:?}");
}

#[test]
fn install_hooks_git_is_idempotent_and_preserves_existing_hook() {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-b", "main"]);
    let hook_path = dir.path().join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook_path.parent().unwrap()).unwrap();
    std::fs::write(&hook_path, "#!/bin/sh\necho user-hook\nexit 0\n").unwrap();

    let first = Command::new(bellhop_bin())
        .args(["install-hooks", "--harness", "git", "--repo"])
        .arg(dir.path())
        .args(["--json"])
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "install-hooks git failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let rep1: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(rep1["configs"][0]["changed"], true);

    let content = std::fs::read_to_string(&hook_path).unwrap();
    assert!(content.contains("echo user-hook"));
    assert!(content.contains("# BEGIN BELLHOP PRE-COMMIT"));
    assert!(content.contains("verify --rules-only --staged || exit $?"));
    assert!(content.contains("# END BELLHOP PRE-COMMIT"));
    let begin_pos = content.find("# BEGIN BELLHOP PRE-COMMIT").unwrap();
    let exit_pos = content.find("exit 0").unwrap();
    assert!(begin_pos < exit_pos, "Bellhop block must precede `exit 0`");

    // Second run must be idempotent (changed == false).
    let second = Command::new(bellhop_bin())
        .args(["install-hooks", "--harness", "git", "--repo"])
        .arg(dir.path())
        .args(["--json"])
        .output()
        .unwrap();
    assert!(second.status.success());
    let rep2: Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(rep2["configs"][0]["changed"], false);
}
