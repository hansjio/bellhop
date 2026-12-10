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
