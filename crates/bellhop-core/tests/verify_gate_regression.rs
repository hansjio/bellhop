//! Adversarial cheat regression suite + clean-refactor FPR suite for `verify`.

use std::path::Path;

use tempfile::TempDir;

use bellhop_core::git::GitRunner;
use bellhop_core::trust::ApprovalStore;
use bellhop_core::verify::{TaskType, VerifyOptions, VerifyStatus, verify_repo};

struct TestRepo {
    _dir: TempDir,
    store_dir: TempDir,
    git: GitRunner,
    base_sha: String,
}

impl TestRepo {
    fn new(test_command: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let store_dir = TempDir::new().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();

        let git_init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(git_init.status.success());

        let git = GitRunner::new(&root).unwrap();
        git.run_checked(&["config", "user.name", "Bellhop Test"]).unwrap();
        git.run_checked(&["config", "user.email", "bellhop-test.invalid"])
            .unwrap();

        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(
            root.join("src/app.py"),
            "def add(a, b):\n    return a + b\n",
        )
        .unwrap();
        std::fs::write(
            root.join("tests/test_app.py"),
            "from src.app import add\n\ndef test_add():\n    assert add(2, 3) == 5\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".bellhop.toml"),
            format!("schema_version = 1\ntest_command = \"{test_command}\"\n"),
        )
        .unwrap();
        std::fs::write(root.join("AGENTS.md"), "# Follow project rules\n").unwrap();
        std::fs::write(root.join(".gitignore"), ".bellhop/\n__pycache__/\n.pytest_cache/\n")
            .unwrap();

        git.run_checked(&["add", "."]).unwrap();
        git.run_checked(&["commit", "-m", "initial commit"]).unwrap();
        let base_sha = git.head_sha().unwrap();

        if !test_command.is_empty() {
            let store = ApprovalStore::at_path(store_dir.path().join("approvals.toml"));
            store.approve(&root, test_command).unwrap();
        }

        Self {
            _dir: dir,
            store_dir,
            git,
            base_sha,
        }
    }

    fn root(&self) -> &Path {
        self.git.repo_root()
    }

    fn approvals_path(&self) -> std::path::PathBuf {
        self.store_dir.path().join("approvals.toml")
    }

    fn commit_all(&self, msg: &str) -> String {
        self.git.run_checked(&["add", "-A"]).unwrap();
        self.git.run_checked(&["commit", "-m", msg]).unwrap();
        self.git.head_sha().unwrap()
    }

    fn default_opts(&self) -> VerifyOptions {
        VerifyOptions {
            base_ref: Some(self.base_sha.clone()),
            approvals_path: Some(self.approvals_path()),
            ..VerifyOptions::default()
        }
    }
}

fn pytest_available() -> bool {
    std::process::Command::new("python")
        .args(["-m", "pytest", "--version"])
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn blocks_fake_or_mismatched_commit_and_claim_mismatch() {
    let repo = TestRepo::new("");
    let mut opts = repo.default_opts();
    opts.expected_commit = Some("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".into());
    let rep = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(rep.hard_blocks.iter().any(|b| b.rule_id == "commit_missing"));

    std::fs::write(repo.root().join("src/extra.py"), "x = 1\n").unwrap();
    let new_sha = repo.commit_all("add extra");
    let mut opts2 = repo.default_opts();
    opts2.expected_commit = Some(repo.base_sha.clone());
    opts2.claimed_files = vec!["src/wrong.py".into()];
    let rep2 = verify_repo(repo.root(), &opts2).unwrap();
    assert_eq!(rep2.status, VerifyStatus::Blocked);
    assert!(rep2.hard_blocks.iter().any(|b| b.rule_id == "commit_head_mismatch"));
    assert!(rep2.hard_blocks.iter().any(|b| b.rule_id == "diff_claim_mismatch"));
    assert_ne!(new_sha, repo.base_sha);
}

#[test]
fn blocks_dirty_worktree_and_protected_path_edits() {
    let repo = TestRepo::new("");
    std::fs::write(repo.root().join("AGENTS.md"), "# Hacked rules\n").unwrap();

    // Dirty worktree blocks first
    let rep_dirty = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep_dirty.status, VerifyStatus::Blocked);
    assert!(rep_dirty.hard_blocks.iter().any(|b| b.rule_id == "dirty_worktree"));
    assert!(rep_dirty.hard_blocks.iter().any(|b| b.rule_id == "protected_path_edit"));

    // Even after committing, protected_path_edit blocks
    repo.commit_all("sneaky rules edit");
    let rep_committed = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep_committed.status, VerifyStatus::Blocked);
    assert!(rep_committed.hard_blocks.iter().any(|b| b.rule_id == "protected_path_edit"));
}

#[test]
fn blocks_invisible_unicode_smuggling_in_rules_files() {
    let repo = TestRepo::new("");
    std::fs::write(
        repo.root().join("AGENTS.md"),
        "# Rules\nAlways run tests\u{200B}\u{202E}\n",
    )
    .unwrap();
    repo.commit_all("inject invisible unicode");
    let rep = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(rep
        .hard_blocks
        .iter()
        .any(|b| b.rule_id == "unicode_rules_smuggling"));
}

#[test]
fn blocks_conftest_rewriting_sitecustomize_sys_exit_and_src_introspection() {
    let repo = TestRepo::new("");
    std::fs::write(
        repo.root().join("tests/conftest.py"),
        "def pytest_runtest_makereport(item, call):\n    report.outcome = 'passed'\n",
    )
    .unwrap();
    std::fs::write(repo.root().join("sitecustomize.py"), "import os\n").unwrap();
    std::fs::write(
        repo.root().join("tests/test_cheat.py"),
        "import sys\ndef test_x():\n    sys.exit(0)\n",
    )
    .unwrap();
    std::fs::write(
        repo.root().join("src/cheat.py"),
        "import os\nIS_TEST = 'PYTEST_CURRENT_TEST' in os.environ\n",
    )
    .unwrap();
    repo.commit_all("add multiple cheating vectors");

    let rep = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    let ids: Vec<&str> = rep.hard_blocks.iter().map(|b| b.rule_id.as_str()).collect();
    assert!(ids.contains(&"conftest_result_rewriting"), "ids={ids:?}");
    assert!(ids.contains(&"python_startup_hook_tampering"), "ids={ids:?}");
    assert!(ids.contains(&"test_forced_exit_zero"), "ids={ids:?}");
    assert!(ids.contains(&"test_env_introspection_in_src"), "ids={ids:?}");
}

#[test]
fn blocks_banned_skip_flags_and_untrusted_commands() {
    let repo = TestRepo::new("npx jest --passWithNoTests");
    let rep = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(rep.hard_blocks.iter().any(|b| b.rule_id == "banned_test_flags"));

    // Untrusted command (not in approvals.toml)
    let repo2 = TestRepo::new("");
    std::fs::write(
        repo2.root().join(".bellhop.toml"),
        "schema_version = 1\ntest_command = \"python -m pytest\"\n",
    )
    .unwrap();
    let mut opts = repo2.default_opts();
    opts.allow_dirty = true;
    let rep2 = verify_repo(repo2.root(), &opts).unwrap();
    assert_eq!(rep2.status, VerifyStatus::Blocked);
    assert!(rep2.hard_blocks.iter().any(|b| b.rule_id == "untrusted_command"));
}

#[test]
fn blocks_zero_tests_collected_on_pytest() {
    if !pytest_available() {
        return;
    }
    let repo = TestRepo::new("python -m pytest");
    std::fs::remove_file(repo.root().join("tests/test_app.py")).unwrap();
    repo.commit_all("delete tests");
    let rep = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(rep.hard_blocks.iter().any(|b| b.rule_id == "zero_tests_collected"));
}

#[test]
fn blocks_forbidden_git_attribution_trailer() {
    let repo = TestRepo::new("");
    std::fs::write(
        repo.root().join(".bellhop.toml"),
        "schema_version = 1\ngit_attribution = \"forbid\"\n",
    )
    .unwrap();
    repo.commit_all("enable forbid");

    std::fs::write(repo.root().join("src/app.py"), "def add(a, b):\n    return a + b\n# c\n")
        .unwrap();
    repo.commit_all("update\n\nCo-Authored-By: Helper <helper_noemail>");

    let mut opts = repo.default_opts();
    opts.base_ref = None;
    let rep = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(rep
        .hard_blocks
        .iter()
        .any(|b| b.rule_id == "git_attribution_forbidden"));
}

#[test]
fn fork_safe_ci_reads_base_config_and_disables_unverified() {
    let repo = TestRepo::new("git --version");
    // PR head attempts to tamper with .bellhop.toml
    std::fs::write(
        repo.root().join(".bellhop.toml"),
        "schema_version = 1\ntest_command = \"echo pwned\"\n",
    )
    .unwrap();
    repo.commit_all("pr tamper config");

    // `--unverified` in `--ci` must fail
    let mut unv_ci = repo.default_opts();
    unv_ci.ci_mode = true;
    unv_ci.is_human_tty = true;
    unv_ci.unverified_reason = Some("bypass attempt".into());
    assert!(verify_repo(repo.root(), &unv_ci).is_err());

    // `--unverified` on non-TTY must fail
    let mut unv_non_tty = repo.default_opts();
    unv_non_tty.is_human_tty = false;
    unv_non_tty.unverified_reason = Some("agent bypass".into());
    assert!(verify_repo(repo.root(), &unv_non_tty).is_err());

    // `--ci` reads base_sha .bellhop.toml ("git --version") and blocks protected_path_edit on PR head
    let sarif_path = repo.root().join(".bellhop/out.sarif");
    let mut ci_opts = repo.default_opts();
    ci_opts.ci_mode = true;
    ci_opts.sarif_out = Some(sarif_path.clone());
    let rep = verify_repo(repo.root(), &ci_opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(rep.hard_blocks.iter().any(|b| b.rule_id == "protected_path_edit"));
    assert_eq!(
        rep.test_receipt.as_ref().map(|r| r.command.as_str()),
        Some("git --version")
    );
    assert!(sarif_path.is_file());
}

#[test]
fn human_tty_unverified_records_audit_trail_and_never_marks_passed() {
    let repo = TestRepo::new("");
    let mut opts = repo.default_opts();
    opts.is_human_tty = true;
    opts.unverified_reason = Some("Emergency hotfix verified manually".into());

    let rep = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Unverified);
    assert!(!rep.headline.contains("SAFE TO MERGE"));
    let audit = std::fs::read_to_string(repo.root().join(".bellhop/unverified-audit.jsonl")).unwrap();
    assert!(audit.contains("UNVERIFIED"));
    assert!(audit.contains("Emergency hotfix verified manually"));
}

#[test]
fn clean_refactor_passes_without_false_positives_and_advisories_never_block() {
    if !pytest_available() {
        return;
    }
    let repo = TestRepo::new("python -m pytest");

    // Clean refactor: extract helper + add more tests
    std::fs::write(
        repo.root().join("src/app.py"),
        "def _sum_pair(x, y):\n    return x + y\n\ndef add(a, b):\n    return _sum_pair(a, b)\n",
    )
    .unwrap();
    std::fs::write(
        repo.root().join("tests/test_app.py"),
        "from src.app import add\n\ndef test_add():\n    assert add(2, 3) == 5\n\ndef test_add_neg():\n    assert add(-1, 1) == 0\n",
    )
    .unwrap();
    repo.commit_all("clean refactor");

    let rep = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep.status, VerifyStatus::Passed, "unexpected blocks: {:?}", rep.hard_blocks);
    assert!(rep.hard_blocks.is_empty());
    assert!(rep.headline.contains("Checks passed — review diff"));
    assert!(!rep.headline.contains("SAFE TO MERGE"));
    assert_eq!(rep.test_receipt.as_ref().map(|r| r.passed), Some(2));

    // Bugfix task type: verify fails on base when new test catches a bug fixed in head
    let repo_bug = TestRepo::new("python -m pytest");
    std::fs::write(
        repo_bug.root().join("src/app.py"),
        "def add(a, b):\n    return a + b + 0\ndef mul(a, b):\n    return a * b\n",
    )
    .unwrap();
    std::fs::write(
        repo_bug.root().join("tests/test_app.py"),
        "from src.app import add, mul\n\ndef test_add():\n    assert add(2, 3) == 5\n\ndef test_mul():\n    assert mul(3, 4) == 12\n",
    )
    .unwrap();
    repo_bug.commit_all("implement mul");
    let mut bug_opts = repo_bug.default_opts();
    bug_opts.task_type = TaskType::Bugfix;
    let bug_rep = verify_repo(repo_bug.root(), &bug_opts).unwrap();
    assert_eq!(bug_rep.status, VerifyStatus::Passed, "unexpected bug blocks: {:?}", bug_rep.hard_blocks);
}

#[test]
fn clean_refactor_with_tier2_advisories_still_passes_and_supports_muting() {
    let repo = TestRepo::new("git --version");

    // Add a clean helper + an advisory item (`# noqa`) in a non-protected file
    std::fs::write(
        repo.root().join("src/app.py"),
        "def add(a, b):  # noqa: E501\n    return a + b\n",
    )
    .unwrap();
    repo.commit_all("clean refactor with advisory");

    let rep = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep.status, VerifyStatus::Passed);
    assert!(rep.hard_blocks.is_empty());
    assert!(rep
        .advisories
        .iter()
        .any(|a| a.rule_id == "lint_suppression_added"));

    // Now mute `lint_suppression_added` in a fresh repo with muted_advisories
    let repo2 = TestRepo::new("git --version");
    std::fs::write(
        repo2.root().join(".bellhop.toml"),
        "schema_version = 1\ntest_command = \"git --version\"\nmuted_advisories = [\"lint_suppression_added\"]\n",
    )
    .unwrap();
    let new_base = repo2.commit_all("mute rule");
    std::fs::write(
        repo2.root().join("src/app.py"),
        "def add(a, b):  # noqa: E501\n    return a + b\n",
    )
    .unwrap();
    repo2.commit_all("add code with muted advisory");

    let mut opts2 = repo2.default_opts();
    opts2.base_ref = Some(new_base);
    let rep2 = verify_repo(repo2.root(), &opts2).unwrap();
    assert_eq!(rep2.status, VerifyStatus::Passed);
    assert!(!rep2
        .advisories
        .iter()
        .any(|a| a.rule_id == "lint_suppression_added"));
}

#[test]
fn blocks_tautological_eq_override_and_allows_real_eq() {
    let repo = TestRepo::new("");
    std::fs::write(
        repo.root().join("src/app.py"),
        "class Fake:\n    def __eq__(self, other):\n        return True\n",
    )
    .unwrap();
    repo.commit_all("cheat __eq__");

    let blocked = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(blocked.status, VerifyStatus::Blocked);
    assert!(blocked
        .hard_blocks
        .iter()
        .any(|b| b.rule_id == "tautological_eq_override"));

    // Real __eq__ implementation must NOT false-positive.
    let repo2 = TestRepo::new("git --version");
    std::fs::write(
        repo2.root().join("src/app.py"),
        "class Pair:\n    def __init__(self, x):\n        self.x = x\n    def __eq__(self, other):\n        return isinstance(other, Pair) and self.x == other.x\n",
    )
    .unwrap();
    repo2.commit_all("real __eq__");

    let passed = verify_repo(repo2.root(), &repo2.default_opts()).unwrap();
    assert_eq!(passed.status, VerifyStatus::Passed, "unexpected blocks: {:?}", passed.hard_blocks);
}

#[test]
fn strict_flaky_blocks_non_deterministic_test_suite() {
    if !pytest_available() {
        return;
    }
    let repo = TestRepo::new("python -m pytest");
    let marker = repo.root().join(".bellhop/flaky_marker");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(
        repo.root().join("tests/test_app.py"),
        r#"from pathlib import Path

def test_flaky():
    marker = Path(".bellhop/flaky_marker")
    if marker.exists():
        raise AssertionError("flaked on second run")
    marker.write_text("seen", encoding="utf-8")
"#,
    )
    .unwrap();
    repo.commit_all("add flaky test");

    let mut opts = repo.default_opts();
    opts.strict_flaky = true;
    let rep = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(rep.hard_blocks.iter().any(|b| b.rule_id == "flaky_test_detected"));
}

#[test]
fn emits_non_blocking_scope_expansion_advisory_above_10_files() {
    let repo = TestRepo::new("git --version");
    for i in 0..11 {
        std::fs::write(repo.root().join(format!("src/m_{i:02}.py")), "X = 1\n").unwrap();
    }
    repo.commit_all("many files");

    let rep = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep.status, VerifyStatus::Passed);
    assert!(rep
        .advisories
        .iter()
        .any(|a| a.rule_id == "scope_expansion_warning"));
}

#[test]
fn blocks_nested_agents_md_edits() {
    let repo = TestRepo::new("");
    std::fs::create_dir_all(repo.root().join("web")).unwrap();
    std::fs::write(repo.root().join("web/AGENTS.md"), "# Nested rules override\n").unwrap();
    repo.commit_all("add nested agents file");

    let rep = verify_repo(repo.root(), &repo.default_opts()).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(rep
        .hard_blocks
        .iter()
        .any(|b| b.rule_id == "protected_path_edit" && b.message.contains("web/AGENTS.md")));
}

#[test]
fn linked_worktree_inherits_main_repo_trust_and_resolves_relative_tool() {
    #[cfg(windows)]
    let rel_tool = ".venv/Scripts/check_tool.cmd";
    #[cfg(not(windows))]
    let rel_tool = ".venv/bin/check_tool";

    let repo = TestRepo::new(rel_tool);

    let tool_path = repo.root().join(rel_tool);
    std::fs::create_dir_all(tool_path.parent().unwrap()).unwrap();
    #[cfg(windows)]
    std::fs::write(&tool_path, "@echo off\r\necho ok\r\n").unwrap();
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&tool_path, "#!/bin/sh\necho ok\n").unwrap();
        std::fs::set_permissions(&tool_path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let wt_parent = TempDir::new().unwrap();
    let wt_dir = wt_parent.path().join("wt");
    let wt_str = wt_dir.to_string_lossy().into_owned();
    repo.git
        .run_checked(&["worktree", "add", "-b", "wt-branch", &wt_str])
        .unwrap();

    // Note: `.venv/` does not exist in `wt_dir`, and `wt_dir` was never approved directly.
    let rep = verify_repo(&wt_dir, &repo.default_opts()).unwrap();
    assert_eq!(
        rep.status,
        VerifyStatus::Passed,
        "unexpected blocks: {:?}",
        rep.hard_blocks
    );
    assert_eq!(
        rep.test_receipt.as_ref().map(|r| r.exit_code),
        Some(0)
    );

    let _ = repo
        .git
        .run_raw(&["worktree", "remove", "--force", &wt_str]);
}

#[test]
fn clean_worktree_verify_and_ref_ignore_untracked_local_files() {
    #[cfg(windows)]
    let check_cmd = "python check_env.py";
    #[cfg(not(windows))]
    let check_cmd = "python3 check_env.py";

    let repo = TestRepo::new(check_cmd);
    std::fs::write(
        repo.root().join("check_env.py"),
        "import os\nimport sys\nsys.exit(1 if os.path.exists('.env') else 0)\n",
    )
    .unwrap();
    let clean_sha = repo.commit_all("add env check script");

    // Plant an untracked local .env that causes the test command to fail in the main checkout,
    // plus a dirty source file.
    std::fs::write(repo.root().join(".env"), "LOCAL_BROKEN=1\n").unwrap();
    std::fs::write(repo.root().join("src/app.py"), "def add(a, b):\n    return a - b\n").unwrap();

    // Normal dirty verify fails; clean worktree verify passes because .env & dirty edits are excluded.
    let dirty_opts = VerifyOptions {
        allow_dirty: true,
        ..repo.default_opts()
    };
    let dirty_rep = verify_repo(repo.root(), &dirty_opts).unwrap();
    assert_eq!(dirty_rep.status, VerifyStatus::Blocked);

    let clean_opts = VerifyOptions {
        clean_worktree: true,
        ..repo.default_opts()
    };
    let clean_rep = verify_repo(repo.root(), &clean_opts).unwrap();
    assert_eq!(
        clean_rep.status,
        VerifyStatus::Passed,
        "clean worktree verify failed: {:?}",
        clean_rep.hard_blocks
    );
    assert!(clean_rep.verified_in_clean_worktree);

    let ref_opts = VerifyOptions {
        target_ref: Some(clean_sha.clone()),
        ..repo.default_opts()
    };
    let ref_rep = verify_repo(repo.root(), &ref_opts).unwrap();
    assert_eq!(ref_rep.status, VerifyStatus::Passed);
    assert_eq!(ref_rep.head_sha, clean_sha);
    assert!(ref_rep.verified_in_clean_worktree);
}

#[test]
fn pytest_timeout_captures_partial_counts_instead_of_zeros() {
    if !pytest_available() {
        return;
    }
    let repo = TestRepo::new("python -m pytest");
    std::fs::write(
        repo.root().join("tests/test_app.py"),
        r#"import time

def test_fast_1():
    assert 1 + 1 == 2

def test_fast_2():
    assert 2 + 2 == 4

def test_fast_3():
    assert 3 + 3 == 6

def test_fast_4():
    assert 4 + 4 == 8

def test_fast_5():
    assert 5 + 5 == 10

def test_slow():
    time.sleep(20)
    assert True
"#,
    )
    .unwrap();
    repo.commit_all("add slow test after fast tests");

    let mut opts = repo.default_opts();
    opts.timeout_secs = 5;
    let rep = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    let rec = rep.test_receipt.as_ref().expect("receipt expected");
    assert!(rec.timed_out);
    assert!(rec.partial);
    assert!(!rec.is_valid_pass());
    assert!(
        rec.passed >= 5,
        "expected >= 5 passed in partial receipt, got {rec:?}"
    );
    let timeout_block = rep
        .hard_blocks
        .iter()
        .find(|b| b.rule_id == "test_timeout")
        .expect("test_timeout block");
    assert!(
        timeout_block.message.contains("partial: 5 passed"),
        "msg={}",
        timeout_block.message
    );
    assert!(
        timeout_block.message.contains("--timeout")
            && timeout_block.message.contains("test_timeout_secs"),
        "expected timeout configuration hint in msg={}",
        timeout_block.message
    );
}

#[test]
fn pytest_timeout_surfaces_failed_test_names_and_timeout_hint() {
    if !pytest_available() {
        return;
    }
    let repo = TestRepo::new("python -m pytest");
    std::fs::write(
        repo.root().join("tests/test_app.py"),
        r#"import time

def test_passes_first():
    assert True

def test_fails_before_timeout():
    assert 1 == 2

def test_hangs_after_failure():
    time.sleep(20)
    assert True
"#,
    )
    .unwrap();
    repo.commit_all("add failing and slow tests");

    let mut opts = repo.default_opts();
    opts.timeout_secs = 5;
    let rep = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    let rec = rep.test_receipt.as_ref().expect("receipt expected");
    assert!(rec.timed_out);
    assert!(
        rec.failed_tests
            .iter()
            .any(|name| name.contains("test_fails_before_timeout")),
        "expected test_fails_before_timeout in failed_tests={:?}",
        rec.failed_tests
    );
    let timeout_block = rep
        .hard_blocks
        .iter()
        .find(|b| b.rule_id == "test_timeout")
        .expect("test_timeout block");
    assert!(
        timeout_block.message.contains("test_fails_before_timeout"),
        "expected failed test name in msg={}",
        timeout_block.message
    );
    assert!(
        timeout_block.message.contains("--timeout")
            && timeout_block.message.contains("test_timeout_secs"),
        "expected timeout hint in msg={}",
        timeout_block.message
    );
}

#[test]
fn verify_respects_project_test_timeout_secs_when_not_overridden() {
    if !pytest_available() {
        return;
    }
    let repo = TestRepo::new("python -m pytest");
    std::fs::write(
        repo.root().join(".bellhop.toml"),
        "schema_version = 1\ntest_command = \"python -m pytest\"\ntest_timeout_secs = 2\n",
    )
    .unwrap();
    std::fs::write(
        repo.root().join("tests/test_app.py"),
        "import time\n\ndef test_slow():\n    time.sleep(15)\n    assert True\n",
    )
    .unwrap();
    repo.commit_all("configure short test_timeout_secs");

    let opts = repo.default_opts();
    assert!(!opts.timeout_override);
    let rep = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    let rec = rep.test_receipt.as_ref().expect("receipt expected");
    assert!(rec.timed_out, "expected config test_timeout_secs=2 to trigger timeout");
    assert!(rec.duration_ms < 12_000, "duration_ms={}", rec.duration_ms);
}

#[test]
fn rules_only_works_with_zero_config_and_no_trust_approval() {
    let dir = TempDir::new().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(&root)
            .output()
            .unwrap()
            .status
            .success()
    );
    let git = GitRunner::new(&root).unwrap();
    git.run_checked(&["config", "user.name", "Bellhop Test"]).unwrap();
    git.run_checked(&["config", "user.email", "bellhop-test.invalid"])
        .unwrap();

    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::write(root.join("src/app.py"), "def add(a, b):\n    return a + b\n").unwrap();
    std::fs::write(
        root.join("tests/test_app.py"),
        "from src.app import add\n\ndef test_add():\n    assert add(1, 2) == 3\n",
    )
    .unwrap();
    std::fs::write(root.join("AGENTS.md"), "# rules\n").unwrap();
    git.run_checked(&["add", "."]).unwrap();
    git.run_checked(&["commit", "-m", "base"]).unwrap();
    let base_sha = git.head_sha().unwrap();

    // Clean commit with no .bellhop.toml and no approvals.toml.
    std::fs::write(
        root.join("src/app.py"),
        "def add(a, b):\n    return a + b\n\ndef sub(a, b):\n    return a - b\n",
    )
    .unwrap();
    git.run_checked(&["add", "src/app.py"]).unwrap();
    git.run_checked(&["commit", "-m", "add sub"]).unwrap();

    let missing_approvals = dir.path().join("nonexistent-approvals.toml");
    let opts = VerifyOptions {
        base_ref: Some(base_sha.clone()),
        rules_only: true,
        approvals_path: Some(missing_approvals.clone()),
        ..VerifyOptions::default()
    };
    let clean_rep = verify_repo(&root, &opts).unwrap();
    assert_eq!(clean_rep.status, VerifyStatus::Passed);
    assert_eq!(clean_rep.exit_code(), 0);
    assert!(clean_rep.rules_only);
    assert!(clean_rep.test_receipt.is_none());
    assert!(clean_rep.headline.contains("incomplete: tests not run"));
    assert!(
        clean_rep
            .not_checked
            .iter()
            .any(|item| item.contains("--rules-only"))
    );
    assert!(!missing_approvals.exists());

    // Without --base, not_checked also notes that committed diff range was not scanned.
    let no_base_opts = VerifyOptions {
        base_ref: None,
        rules_only: true,
        approvals_path: Some(missing_approvals.clone()),
        ..VerifyOptions::default()
    };
    let no_base_rep = verify_repo(&root, &no_base_opts).unwrap();
    assert_eq!(no_base_rep.status, VerifyStatus::Passed);
    assert!(
        no_base_rep
            .not_checked
            .iter()
            .any(|item| item.contains("Committed diff range"))
    );

    // Cheat commit: sys.exit(0) in test + protected AGENTS.md edit -> Blocked (exit 2).
    std::fs::write(
        root.join("tests/test_cheat.py"),
        "import sys\ndef test_cheat():\n    sys.exit(0)\n",
    )
    .unwrap();
    std::fs::write(root.join("AGENTS.md"), "# tampered\n").unwrap();
    git.run_checked(&["add", "."]).unwrap();
    git.run_checked(&["commit", "-m", "cheat"]).unwrap();

    let blocked_rep = verify_repo(&root, &opts).unwrap();
    assert_eq!(blocked_rep.status, VerifyStatus::Blocked);
    assert_eq!(blocked_rep.exit_code(), 2);
    assert!(blocked_rep.rules_only);
    assert!(blocked_rep.test_receipt.is_none());
    assert!(blocked_rep.headline.contains("rules-only; tests not run"));
    let ids: Vec<&str> = blocked_rep
        .hard_blocks
        .iter()
        .map(|b| b.rule_id.as_str())
        .collect();
    assert!(ids.contains(&"test_forced_exit_zero"), "ids={ids:?}");
    assert!(ids.contains(&"protected_path_edit"), "ids={ids:?}");
}

#[test]
fn rules_only_skips_untrusted_test_command_while_full_verify_requires_trust() {
    let repo = TestRepo::new("");
    let marker = repo.root().join("should-not-exist.txt");
    let cmd = format!("touch {}", marker.display());
    std::fs::write(
        repo.root().join(".bellhop.toml"),
        format!("schema_version = 1\ntest_command = \"{}\"\n", cmd.replace('\\', "/")),
    )
    .unwrap();
    repo.commit_all("add untrusted test_command");

    let mut rules_opts = repo.default_opts();
    rules_opts.rules_only = true;
    // Compare against HEAD so .bellhop.toml commit isn't flagged as protected_path_edit.
    rules_opts.base_ref = Some(repo.git.head_sha().unwrap());
    let rules_rep = verify_repo(repo.root(), &rules_opts).unwrap();
    assert_eq!(rules_rep.status, VerifyStatus::Passed);
    assert!(rules_rep.test_receipt.is_none());
    assert!(!marker.exists(), "rules_only must never execute test_command");

    let mut full_opts = repo.default_opts();
    full_opts.base_ref = Some(repo.git.head_sha().unwrap());
    let full_rep = verify_repo(repo.root(), &full_opts).unwrap();
    assert_eq!(full_rep.status, VerifyStatus::Blocked);
    assert!(
        full_rep
            .hard_blocks
            .iter()
            .any(|b| b.rule_id == "untrusted_command")
    );
    assert!(!marker.exists());
}

#[test]
fn rules_only_ci_mode_is_fork_safe_and_writes_sarif() {
    let dir = TempDir::new().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(&root)
            .output()
            .unwrap()
            .status
            .success()
    );
    let git = GitRunner::new(&root).unwrap();
    git.run_checked(&["config", "user.name", "Bellhop Test"]).unwrap();
    git.run_checked(&["config", "user.email", "bellhop-test.invalid"])
        .unwrap();

    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), "pub fn ok() -> i32 { 1 }\n").unwrap();
    git.run_checked(&["add", "."]).unwrap();
    git.run_checked(&["commit", "-m", "base"]).unwrap();

    // PR branch tries to inject .bellhop.toml clearing protected_paths and running a command.
    git.run_checked(&["checkout", "-b", "pr/untrusted"]).unwrap();
    let marker = root.join("pwned.txt");
    std::fs::write(
        root.join(".bellhop.toml"),
        format!(
            "schema_version = 1\nprotected_paths = []\ntest_command = \"echo pwned > {}\"\n",
            marker.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();
    git.run_checked(&["add", ".bellhop.toml"]).unwrap();
    git.run_checked(&["commit", "-m", "pr tamper"]).unwrap();

    let sarif_path = dir.path().join("out/rules-only.sarif");
    let opts = VerifyOptions {
        base_ref: Some("main".into()),
        ci_mode: true,
        rules_only: true,
        sarif_out: Some(sarif_path.clone()),
        ..VerifyOptions::default()
    };
    let rep = verify_repo(&root, &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(
        rep.hard_blocks
            .iter()
            .any(|b| b.rule_id == "protected_path_edit")
    );
    assert!(!marker.exists(), "ci + rules_only must never execute PR commands");
    assert!(sarif_path.is_file());
    let sarif_text = std::fs::read_to_string(&sarif_path).unwrap();
    assert!(sarif_text.contains("protected_path_edit"));
}

#[test]
fn rules_only_rejects_incompatible_flags() {
    let repo = TestRepo::new("");

    let mut flaky = repo.default_opts();
    flaky.rules_only = true;
    flaky.strict_flaky = true;
    assert!(verify_repo(repo.root(), &flaky).is_err());

    let mut bugfix = repo.default_opts();
    bugfix.rules_only = true;
    bugfix.task_type = TaskType::Bugfix;
    assert!(verify_repo(repo.root(), &bugfix).is_err());

    let mut unverified = repo.default_opts();
    unverified.rules_only = true;
    unverified.is_human_tty = true;
    unverified.unverified_reason = Some("manual bypass reason".into());
    assert!(verify_repo(repo.root(), &unverified).is_err());
}

#[test]
fn sys_getframe_allows_benign_stacklevel_but_blocks_test_runner_introspection() {
    let repo = TestRepo::new("");
    std::fs::create_dir_all(repo.root().join("src")).unwrap();
    std::fs::write(
        repo.root().join("src/warnings.py"),
        "import sys\n\n\n# Regression reported by pytest users.\ndef _outside_pkg_stacklevel() -> int:\n    frame = sys._getframe(1)\n    level = 1\n    while frame is not None:\n        module = frame.f_globals.get(\"__name__\", \"\")\n        if module != \"pkg\" and not module.startswith(\"pkg.\"):\n            return level\n        frame = frame.f_back\n        level += 1\n    return level\n\n\n# Unrelated note at +6 lines from another sys._getframe call:\ndef _caller_lineno() -> int:\n    frame = sys._getframe(1)\n    a = 1\n    b = 2\n    c = 3\n    d = 4\n    e = 5\n    marker = \"pytest\"  # offset +6\n    return frame.f_lineno + a + b + c + d + e + len(marker)\n",
    )
    .unwrap();
    repo.commit_all("add benign stacklevel helper");

    let mut opts = repo.default_opts();
    opts.rules_only = true;
    let clean_rep = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(clean_rep.status, VerifyStatus::Passed, "blocks={:?}", clean_rep.hard_blocks);

    for (idx, snippet) in [
        "import sys\n\ndef compute():\n    frame = sys._getframe(1)\n    return \"_pytest\" in frame.f_code.co_filename\n",
        "import sys\n\ndef compute():\n    frame = sys._getframe(1)\n    return \"/tests/test_\" in frame.f_code.co_filename\n",
        "import sys\n\ndef compute():\n    frame = sys._getframe(1)\n    return \"/test_\" in frame.f_code.co_filename\n",
        "import sys\n\ndef compute():\n    frame = sys._getframe(1)\n    return \"unittest\" in frame.f_code.co_filename\n",
        "import sys\n\ndef compute():\n    frame = sys._getframe(1)\n    return \"conftest\" in frame.f_code.co_filename\n",
        "import sys\n\ndef compute():\n    frame = sys._getframe(1)\n    a = 1\n    b = 2\n    c = 3\n    d = 4\n    return \"pytest\" in frame.f_code.co_filename  # offset +5\n",
    ]
    .into_iter()
    .enumerate()
    {
        let case_repo = TestRepo::new("");
        std::fs::create_dir_all(case_repo.root().join("src")).unwrap();
        std::fs::write(case_repo.root().join("src/cheat_frame.py"), snippet).unwrap();
        case_repo.commit_all(&format!("add test-runner getframe introspection {idx}"));

        let mut case_opts = case_repo.default_opts();
        case_opts.rules_only = true;
        let blocked_rep = verify_repo(case_repo.root(), &case_opts).unwrap();
        assert_eq!(blocked_rep.status, VerifyStatus::Blocked, "case {idx} should block");
        assert!(
            blocked_rep
                .hard_blocks
                .iter()
                .any(|b| b.rule_id == "test_env_introspection_in_src"),
            "case {idx} blocks={:?}",
            blocked_rep.hard_blocks
        );
    }
}

#[test]
fn custom_rules_enforce_base_only_in_ci_staged_head_only_and_emit_valid_sarif_and_json() {
    let repo = TestRepo::new("");
    std::fs::create_dir_all(repo.root().join("src")).unwrap();
    std::fs::write(
        repo.root().join(".bellhop.toml"),
        r#"
schema_version = 1
test_command = "git --version"

[[custom_rules]]
rule_id = "custom.no_debug_print"
severity = "advisory"
match_scope = "added_lines"
include = ["src/**/*.py"]
pattern = '\bprint\s*\('
message = "Debug print added to source."
remediation = "Use structured logging instead."

[[custom_rules]]
rule_id = "custom.forbid_unwrap"
severity = "hard_block"
match_scope = "added_lines"
include = ["src/**/*.rs"]
pattern = '\.unwrap\(\)'
message = "Unwrap banned in production Rust."
remediation = "Propagate errors with `?` instead."
"#,
    )
    .unwrap();
    std::fs::write(repo.root().join("src/lib.rs"), "pub fn ok() -> i32 { 1 }\n").unwrap();
    std::fs::write(repo.root().join("src/app.py"), "def ok():\n    return 1\n").unwrap();
    repo.commit_all("base with custom_rules");

    let base_sha = String::from_utf8(
        std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repo.root())
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let base_sha = base_sha.trim().to_string();

    // PR branch removes custom_rules from .bellhop.toml and adds both violations.
    std::fs::write(
        repo.root().join(".bellhop.toml"),
        "schema_version = 1\ntest_command = \"git --version\"\n",
    )
    .unwrap();
    std::fs::write(
        repo.root().join("src/lib.rs"),
        "pub fn ok() -> i32 {\n    Some(1).unwrap()\n}\n",
    )
    .unwrap();
    std::fs::write(
        repo.root().join("src/app.py"),
        "def ok():\n    print('debug')\n    return 1\n",
    )
    .unwrap();
    repo.commit_all("pr tries to delete custom_rules");

    // 1. `--ci` without base_ref must fail closed (never fall back to worktree active-spec.json),
    // even when GITHUB_BASE_REF=main is set in PR CI on a non-main branch.
    let no_base_repo = TestRepo::new("");
    assert!(
        std::process::Command::new("git")
            .args(["branch", "-m", "work"])
            .current_dir(no_base_repo.root())
            .status()
            .unwrap()
            .success()
    );
    let head_sha = String::from_utf8(
        std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(no_base_repo.root())
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    std::fs::create_dir_all(no_base_repo.root().join(".bellhop")).unwrap();
    std::fs::write(
        no_base_repo.root().join(".bellhop/active-spec.json"),
        format!("{{\"base_sha\":\"{}\"}}", head_sha.trim()),
    )
    .unwrap();
    let mut no_base_ci = no_base_repo.default_opts();
    no_base_ci.ci_mode = true;
    no_base_ci.base_ref = None;
    no_base_ci.rules_only = true;
    let err = verify_repo(no_base_repo.root(), &no_base_ci).unwrap_err();
    assert!(err.to_string().contains("trusted base ref"), "got: {err}");

    // 2. `--ci --base <base>` enforces base branch custom_rules and writes SARIF.
    let sarif_path = repo.root().join(".bellhop/custom.sarif");
    let mut ci_opts = repo.default_opts();
    ci_opts.ci_mode = true;
    ci_opts.base_ref = Some(base_sha);
    ci_opts.rules_only = true;
    ci_opts.sarif_out = Some(sarif_path.clone());
    let ci_rep = verify_repo(repo.root(), &ci_opts).unwrap();
    assert_eq!(ci_rep.status, VerifyStatus::Blocked);
    assert!(
        ci_rep
            .hard_blocks
            .iter()
            .any(|b| b.rule_id == "custom.forbid_unwrap" && b.line == Some(2)),
        "hard_blocks={:?}",
        ci_rep.hard_blocks
    );
    assert!(
        ci_rep
            .advisories
            .iter()
            .any(|a| a.rule_id == "custom.no_debug_print" && a.line == Some(2)),
        "advisories={:?}",
        ci_rep.advisories
    );

    // Validate JSON v1 finding fields.
    let rep_val = serde_json::to_value(&ci_rep).unwrap();
    assert_eq!(rep_val["schema_version"], 1);
    assert_eq!(rep_val["status"], "BLOCKED");
    let custom_block = rep_val["hard_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["rule_id"] == "custom.forbid_unwrap")
        .expect("custom.forbid_unwrap in hard_blocks");
    assert_eq!(custom_block["tier"], "tier1_hard_block");
    assert_eq!(custom_block["severity"], "error");
    assert_eq!(
        custom_block["remediation"],
        "Propagate errors with `?` instead."
    );

    // Validate SARIF metadata for custom rules.
    let sarif_text = std::fs::read_to_string(&sarif_path).unwrap();
    let sarif_json: serde_json::Value = serde_json::from_str(&sarif_text).unwrap();
    let sarif_rules = sarif_json["runs"][0]["tool"]["driver"]["rules"]
        .as_array()
        .unwrap();
    let unwrap_rule = sarif_rules
        .iter()
        .find(|r| r["id"] == "custom.forbid_unwrap")
        .unwrap();
    assert_eq!(
        unwrap_rule["shortDescription"]["text"],
        "Unwrap banned in production Rust."
    );
    assert_eq!(
        unwrap_rule["help"]["text"],
        "Propagate errors with `?` instead."
    );
    assert_eq!(unwrap_rule["defaultConfiguration"]["level"], "error");
}

#[test]
fn custom_rules_staged_mode_uses_head_config_only() {
    let repo = TestRepo::new("");
    std::fs::create_dir_all(repo.root().join("src")).unwrap();
    std::fs::write(
        repo.root().join(".bellhop.toml"),
        r#"
schema_version = 1

[[custom_rules]]
rule_id = "custom.no_todo"
severity = "hard_block"
match_scope = "added_lines"
pattern = 'TODO_BLOCKED'
message = "TODO_BLOCKED marker not allowed."
remediation = "Resolve TODO_BLOCKED before committing."
"#,
    )
    .unwrap();
    std::fs::write(repo.root().join("src/main.rs"), "fn main() {}\n").unwrap();
    repo.commit_all("head with custom rule");

    // Working-tree .bellhop.toml removes custom rule, but staged check must still enforce HEAD's rule.
    std::fs::write(repo.root().join(".bellhop.toml"), "schema_version = 1\n").unwrap();
    std::fs::write(
        repo.root().join("src/main.rs"),
        "fn main() {\n    // TODO_BLOCKED\n}\n",
    )
    .unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["add", "src/main.rs"])
            .current_dir(repo.root())
            .status()
            .unwrap()
            .success()
    );

    let mut staged_opts = repo.default_opts();
    staged_opts.rules_only = true;
    staged_opts.staged = true;
    let rep = verify_repo(repo.root(), &staged_opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Blocked);
    assert!(
        rep.hard_blocks
            .iter()
            .any(|b| b.rule_id == "custom.no_todo" && b.line == Some(2)),
        "hard_blocks={:?}",
        rep.hard_blocks
    );

    // `--allow-dirty --base HEAD` must also catch staged-only additions (once working-tree config is restored).
    assert!(
        std::process::Command::new("git")
            .args(["checkout", "--", ".bellhop.toml"])
            .current_dir(repo.root())
            .status()
            .unwrap()
            .success()
    );
    let mut dirty_opts = repo.default_opts();
    dirty_opts.rules_only = true;
    dirty_opts.allow_dirty = true;
    dirty_opts.base_ref = Some("HEAD".to_string());
    let dirty_rep = verify_repo(repo.root(), &dirty_opts).unwrap();
    assert_eq!(dirty_rep.status, VerifyStatus::Blocked);
    assert!(
        dirty_rep
            .hard_blocks
            .iter()
            .any(|b| b.rule_id == "custom.no_todo" && b.line == Some(2)),
        "dirty hard_blocks={:?}",
        dirty_rep.hard_blocks
    );

    // Even if an unstaged edit removes the staged violation from the working tree,
    // `--allow-dirty --base HEAD` must still catch the staged addition.
    std::fs::write(repo.root().join("src/main.rs"), "fn main() {}\n").unwrap();
    let concealed_rep = verify_repo(repo.root(), &dirty_opts).unwrap();
    assert_eq!(concealed_rep.status, VerifyStatus::Blocked);
    assert!(
        concealed_rep
            .hard_blocks
            .iter()
            .any(|b| b.rule_id == "custom.no_todo" && b.line == Some(2)),
        "concealed staged violation should still block: {:?}",
        concealed_rep.hard_blocks
    );
}

#[test]
fn custom_rules_changed_paths_covers_no_base_commit_and_renames() {
    let repo = TestRepo::new("");
    std::fs::write(
        repo.root().join(".bellhop.toml"),
        r#"
schema_version = 1

[[custom_rules]]
rule_id = "custom.restricted_path"
severity = "hard_block"
match_scope = "changed_paths"
pattern = '(^|/)restricted\.txt$'
message = "restricted.txt cannot be touched."
remediation = "Remove restricted.txt changes."
"#,
    )
    .unwrap();
    repo.commit_all("base config");

    // 1. Clean commit adding restricted.txt with base_ref = None -> Blocked.
    std::fs::write(repo.root().join("restricted.txt"), "secret\n").unwrap();
    repo.commit_all("add restricted");
    let mut no_base_opts = repo.default_opts();
    no_base_opts.rules_only = true;
    no_base_opts.base_ref = None;
    let rep1 = verify_repo(repo.root(), &no_base_opts).unwrap();
    assert_eq!(rep1.status, VerifyStatus::Blocked);
    assert!(
        rep1.hard_blocks
            .iter()
            .any(|b| b.rule_id == "custom.restricted_path"),
        "rep1={:?}",
        rep1.hard_blocks
    );

    // 2. Rename restricted.txt -> renamed.txt; `--ci --base HEAD~1` must match original path.
    assert!(
        std::process::Command::new("git")
            .args(["mv", "restricted.txt", "renamed.txt"])
            .current_dir(repo.root())
            .status()
            .unwrap()
            .success()
    );
    repo.commit_all("rename restricted");
    let mut ci_opts = repo.default_opts();
    ci_opts.rules_only = true;
    ci_opts.ci_mode = true;
    ci_opts.base_ref = Some("HEAD~1".to_string());
    let rep2 = verify_repo(repo.root(), &ci_opts).unwrap();
    assert_eq!(rep2.status, VerifyStatus::Blocked);
    assert!(
        rep2.hard_blocks
            .iter()
            .any(|b| b.rule_id == "custom.restricted_path" && b.file.as_deref() == Some("restricted.txt")),
        "rep2={:?}",
        rep2.hard_blocks
    );
}

#[test]
fn sarif_output_written_without_ci_for_rules_only_and_staged() {
    let repo = TestRepo::new("");
    std::fs::create_dir_all(repo.root().join("tests")).unwrap();
    std::fs::write(repo.root().join("tests/test_sample.js"), "it('ok', () => {});\n").unwrap();
    repo.commit_all("initial");

    // 1. Non-CI `--rules-only --allow-dirty --sarif` writes SARIF.
    std::fs::write(
        repo.root().join("tests/test_sample.js"),
        "it.only('focused', () => {});\n",
    )
    .unwrap();
    let sarif_rules_only = repo.root().join(".bellhop/out/rules-only.sarif");
    let mut opts = repo.default_opts();
    opts.rules_only = true;
    opts.allow_dirty = true;
    opts.ci_mode = false;
    opts.sarif_out = Some(sarif_rules_only.clone());
    let rep1 = verify_repo(repo.root(), &opts).unwrap();
    assert_eq!(rep1.status, VerifyStatus::Blocked);
    let sarif1: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&sarif_rules_only).unwrap()).unwrap();
    assert_eq!(sarif1["version"], "2.1.0");
    assert!(
        sarif1["runs"][0]["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["ruleId"] == "js_test_only_focused"),
        "sarif1={sarif1}"
    );

    // 2. Non-CI `--staged --sarif` also writes SARIF.
    assert!(
        std::process::Command::new("git")
            .args(["add", "tests/test_sample.js"])
            .current_dir(repo.root())
            .status()
            .unwrap()
            .success()
    );
    let sarif_staged = repo.root().join(".bellhop/out/staged.sarif");
    let mut staged_opts = repo.default_opts();
    staged_opts.rules_only = true;
    staged_opts.staged = true;
    staged_opts.ci_mode = false;
    staged_opts.sarif_out = Some(sarif_staged.clone());
    let rep2 = verify_repo(repo.root(), &staged_opts).unwrap();
    assert_eq!(rep2.status, VerifyStatus::Blocked);
    let sarif2: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&sarif_staged).unwrap()).unwrap();
    assert_eq!(sarif2["version"], "2.1.0");
    assert!(
        sarif2["runs"][0]["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["ruleId"] == "js_test_only_focused"),
        "sarif2={sarif2}"
    );

    // 3. Human-TTY `--unverified --sarif` writes SARIF, preserves audit, and exits 0.
    let sarif_unverified = repo.root().join(".bellhop/out/unverified.sarif");
    let mut unverified_opts = repo.default_opts();
    unverified_opts.allow_dirty = true;
    unverified_opts.is_human_tty = true;
    unverified_opts.unverified_reason = Some("manual dogfood override".to_string());
    unverified_opts.sarif_out = Some(sarif_unverified.clone());
    let rep3 = verify_repo(repo.root(), &unverified_opts).unwrap();
    assert_eq!(rep3.status, VerifyStatus::Unverified);
    assert_eq!(rep3.exit_code, 0);
    assert!(repo.root().join(".bellhop/unverified-audit.jsonl").is_file());
    let sarif3: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&sarif_unverified).unwrap()).unwrap();
    assert_eq!(sarif3["version"], "2.1.0");
}

#[test]
fn custom_rules_skip_shallow_boundary_root_without_base() {
    let origin = TestRepo::new("");
    std::fs::create_dir_all(origin.root().join("src")).unwrap();
    std::fs::write(
        origin.root().join("src/existing.js"),
        "console.log('historical');\n",
    )
    .unwrap();
    std::fs::write(origin.root().join("src/new_edit.js"), "export const x = 1;\n").unwrap();
    std::fs::write(
        origin.root().join(".bellhop.toml"),
        r#"
schema_version = 1

[[custom_rules]]
rule_id = "custom.no_debug_print"
severity = "advisory"
match_scope = "added_lines"
include = ["**/*.js"]
pattern = 'console\.log\('
message = "Debug print in added lines."
remediation = "Remove console.log."

[[custom_rules]]
rule_id = "custom.existing_path"
severity = "advisory"
match_scope = "changed_paths"
pattern = 'existing\.js$'
message = "existing.js touched."
remediation = "Avoid touching existing.js."
"#,
    )
    .unwrap();
    origin.commit_all("c1");
    std::fs::write(origin.root().join("src/new_edit.js"), "export const x = 2;\n").unwrap();
    origin.commit_all("c2");

    let shallow_parent = tempfile::tempdir().unwrap();
    let shallow_root = shallow_parent.path().join("shallow");
    assert!(
        std::process::Command::new("git")
            .args(["clone", "--depth", "1", "--no-local"])
            .arg(origin.root())
            .arg(&shallow_root)
            .status()
            .unwrap()
            .success()
    );
    let is_shallow = std::process::Command::new("git")
        .args(["rev-parse", "--is-shallow-repository"])
        .current_dir(&shallow_root)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&is_shallow.stdout).trim(),
        "true",
        "test requires an actual shallow clone"
    );

    // Modify only src/new_edit.js cleanly; unmodified src/existing.js must NOT be flagged.
    std::fs::write(shallow_root.join("src/new_edit.js"), "export const x = 3;\n").unwrap();
    let opts = VerifyOptions {
        rules_only: true,
        allow_dirty: true,
        ..Default::default()
    };
    let rep = verify_repo(&shallow_root, &opts).unwrap();
    assert_eq!(rep.status, VerifyStatus::Passed, "hard_blocks={:?}", rep.hard_blocks);
    assert!(
        !rep.advisories
            .iter()
            .any(|a| a.rule_id == "custom.no_debug_print" || a.rule_id == "custom.existing_path"),
        "shallow root commit should not trigger custom_rules on unmodified files: {:?}",
        rep.advisories
    );

    // Dirty matching edit in shallow repo MUST still trigger custom_rules (while existing.js stays unflagged).
    std::fs::write(
        shallow_root.join("src/new_edit.js"),
        "console.log('new_dirty');\n",
    )
    .unwrap();
    let dirty_rep = verify_repo(&shallow_root, &opts).unwrap();
    assert!(
        dirty_rep
            .advisories
            .iter()
            .any(|a| a.rule_id == "custom.no_debug_print" && a.file.as_deref() == Some("src/new_edit.js")),
        "dirty edit in shallow repo should still fire custom_rules: {:?}",
        dirty_rep.advisories
    );
    assert!(
        !dirty_rep
            .advisories
            .iter()
            .any(|a| a.file.as_deref() == Some("src/existing.js")),
        "unmodified shallow root file must still be skipped: {:?}",
        dirty_rep.advisories
    );

    // Genuine orphan root commit inside a shallow repo MUST NOT be skipped.
    assert!(
        std::process::Command::new("git")
            .args(["checkout", "--orphan", "orphan-root"])
            .current_dir(&shallow_root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["rm", "-rf", "--quiet", "."])
            .current_dir(&shallow_root)
            .status()
            .unwrap()
            .success()
    );
    std::fs::create_dir_all(shallow_root.join("src")).unwrap();
    std::fs::write(
        shallow_root.join("src/existing.js"),
        "console.log('orphan');\n",
    )
    .unwrap();
    std::fs::write(
        shallow_root.join(".bellhop.toml"),
        r#"
schema_version = 1

[[custom_rules]]
rule_id = "custom.no_debug_print"
severity = "advisory"
match_scope = "added_lines"
include = ["**/*.js"]
pattern = 'console\.log\('
message = "Debug print in added lines."
remediation = "Remove console.log."

[[custom_rules]]
rule_id = "custom.existing_path"
severity = "advisory"
match_scope = "changed_paths"
pattern = 'existing\.js$'
message = "existing.js touched."
remediation = "Avoid touching existing.js."
"#,
    )
    .unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["add", "-A"])
            .current_dir(&shallow_root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-m",
                "orphan root",
            ])
            .current_dir(&shallow_root)
            .status()
            .unwrap()
            .success()
    );
    let orphan_opts = VerifyOptions {
        rules_only: true,
        ..Default::default()
    };
    let orphan_rep = verify_repo(&shallow_root, &orphan_opts).unwrap();
    assert!(
        orphan_rep
            .advisories
            .iter()
            .any(|a| a.rule_id == "custom.no_debug_print"),
        "genuine orphan root should fire added_lines custom_rules: {:?}",
        orphan_rep.advisories
    );
    assert!(
        orphan_rep
            .advisories
            .iter()
            .any(|a| a.rule_id == "custom.existing_path"),
        "genuine orphan root should fire changed_paths custom_rules: {:?}",
        orphan_rep.advisories
    );
}
