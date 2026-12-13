use std::process::Command;

use tempfile::TempDir;

fn bellhop_bin() -> &'static str {
    env!("CARGO_BIN_EXE_bellhop-ai")
}

#[test]
fn cli_init_and_trust_roundtrip() {
    let repo = TempDir::new().unwrap();
    let store_dir = TempDir::new().unwrap();
    let approvals_path = store_dir.path().join("approvals.toml");

    std::fs::write(repo.path().join("Cargo.toml"), "[package]\nname='demo'\n").unwrap();
    std::fs::write(repo.path().join("AGENTS.md"), "# rules\n").unwrap();

    let init_out = Command::new(bellhop_bin())
        .args(["init", "--json"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(init_out.status.success(), "init failed: {:?}", init_out);
    let init_json: serde_json::Value = serde_json::from_slice(&init_out.stdout).unwrap();
    assert_eq!(init_json["created"], true);
    assert_eq!(init_json["inferred_test_command"], "cargo test");
    assert!(repo.path().join(".bellhop.toml").is_file());

    let check_before = Command::new(bellhop_bin())
        .args(["trust", "check", "cargo test", "--json", "--repo"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert_eq!(check_before.status.code(), Some(2));

    let approve_out = Command::new(bellhop_bin())
        .args(["trust", "approve", "cargo test", "--json", "--repo"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(approve_out.status.success());

    let check_after = Command::new(bellhop_bin())
        .args(["trust", "check", "cargo test", "--json", "--repo"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(check_after.status.success());

    let revoke_out = Command::new(bellhop_bin())
        .args(["trust", "revoke", "--json", "--repo"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(revoke_out.status.success());
}

#[test]
fn cli_init_warns_unless_bellhop_dir_is_gitignored() {
    let repo = TempDir::new().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(repo.path().join("Cargo.toml"), "[package]\nname='demo'\n").unwrap();

    let warn_out = Command::new(bellhop_bin())
        .arg("init")
        .arg(repo.path())
        .output()
        .unwrap();
    assert!(warn_out.status.success());
    let warn_stdout = String::from_utf8_lossy(&warn_out.stdout);
    assert!(
        warn_stdout.contains(".bellhop/ is not ignored by Git"),
        "expected gitignore warning, got: {warn_stdout}"
    );

    std::fs::write(repo.path().join(".gitignore"), ".bellhop/\n").unwrap();
    let clean_out = Command::new(bellhop_bin())
        .arg("init")
        .arg(repo.path())
        .output()
        .unwrap();
    assert!(clean_out.status.success());
    let clean_stdout = String::from_utf8_lossy(&clean_out.stdout);
    assert!(
        !clean_stdout.contains(".bellhop/ is not ignored by Git"),
        "unexpected gitignore warning once ignored: {clean_stdout}"
    );
}

#[test]
fn cli_preflight_verify_handoff_digest_claims_and_selftest() {
    let repo = TempDir::new().unwrap();
    let store_dir = TempDir::new().unwrap();
    let approvals_path = store_dir.path().join("approvals.toml");

    // Initialize git repo
    assert!(
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.name", "Bellhop CLI Test"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.email", "bellhop-cli-test.invalid"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    std::fs::create_dir_all(repo.path().join("src")).unwrap();
    std::fs::write(repo.path().join("src/main.rs"), "pub fn greet() {}\n").unwrap();
    std::fs::write(repo.path().join("README.md"), "# Demo\n").unwrap();
    std::fs::write(repo.path().join(".gitignore"), ".bellhop/\n").unwrap();
    std::fs::write(
        repo.path().join(".bellhop.toml"),
        "schema_version = 1\ntest_command = \"git --version\"\n",
    )
    .unwrap();
    assert!(
        Command::new("git")
            .args(["add", "."])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "initial"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    // 1. Preflight + write active spec
    let pf_out = Command::new(bellhop_bin())
        .args(["preflight", "--prompt", "fix login", "--write-spec", "--json"])
        .arg(repo.path())
        .output()
        .unwrap();
    assert!(pf_out.status.success());
    let pf_json: serde_json::Value = serde_json::from_slice(&pf_out.stdout).unwrap();
    assert_eq!(pf_json["stage"], "stage1_clarify");
    assert!(!pf_json["starter_prompts"].as_array().unwrap().is_empty());

    // 2. Approve test command and verify clean commit
    assert!(
        Command::new(bellhop_bin())
            .args(["trust", "approve", "git --version", "--repo"])
            .arg(repo.path())
            .env("BELLHOP_APPROVALS_PATH", &approvals_path)
            .status()
            .unwrap()
            .success()
    );

    std::fs::write(
        repo.path().join("src/main.rs"),
        "pub fn greet() { println!(\"hi\"); }\n",
    )
    .unwrap();
    assert!(
        Command::new("git")
            .args(["add", "src/main.rs"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "implement greet"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    let v_out = Command::new(bellhop_bin())
        .args(["verify", "--json"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(v_out.status.success(), "verify failed: {:?}", v_out);
    assert!(
        !String::from_utf8_lossy(&v_out.stderr).contains("Running git --version..."),
        "--json mode should stay silent on stderr"
    );
    let v_json: serde_json::Value = serde_json::from_slice(&v_out.stdout).unwrap();
    assert_eq!(v_json["status"], "PASSED");

    let v_human = Command::new(bellhop_bin())
        .arg("verify")
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(v_human.status.success(), "human verify failed: {:?}", v_human);
    assert!(
        String::from_utf8_lossy(&v_human.stderr).contains("Running git --version..."),
        "expected progress message on stderr, got: {}",
        String::from_utf8_lossy(&v_human.stderr)
    );

    // 3. Handoff + Digest + CheckClaims
    let h_out = Command::new(bellhop_bin())
        .args(["handoff", "--verify", "--next", "Review diff", "--json"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(h_out.status.success());
    let h_json: serde_json::Value = serde_json::from_slice(&h_out.stdout).unwrap();
    assert!(h_json["bytes"].as_u64().unwrap() <= 2048);

    let d_out = Command::new(bellhop_bin())
        .args(["digest", "--title", "Greet feature", "--summary", "Added greeting", "--json"])
        .arg(repo.path())
        .output()
        .unwrap();
    assert!(d_out.status.success());

    let c_out = Command::new(bellhop_bin())
        .args(["check-claims", "--repo"])
        .arg(repo.path())
        .args(["WORK_LOG.md", "--json"])
        .output()
        .unwrap();
    assert!(c_out.status.success(), "check-claims failed: {:?}", c_out);
    let c_json: serde_json::Value = serde_json::from_slice(&c_out.stdout).unwrap();
    assert_eq!(c_json["stale_count"], 0);

    // 4. Selftest
    let s_out = Command::new(bellhop_bin())
        .args(["selftest", "--json"])
        .output()
        .unwrap();
    assert!(s_out.status.success(), "selftest failed: {:?}", s_out);
    let s_json: serde_json::Value = serde_json::from_slice(&s_out.stdout).unwrap();
    assert_eq!(s_json["passed"], true);
}

#[test]
fn cli_ci_writes_step_summary_and_scrubs_pytest_addopts() {
    let pytest_ok = Command::new("python")
        .args(["-m", "pytest", "--version"])
        .output()
        .is_ok_and(|o| o.status.success());

    let repo = TempDir::new().unwrap();
    let store_dir = TempDir::new().unwrap();
    let approvals_path = store_dir.path().join("approvals.toml");
    let summary_path = store_dir.path().join("step_summary.md");

    assert!(
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.name", "Bellhop CI Test"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.email", "bellhop-ci-test.invalid"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    let test_cmd = if pytest_ok {
        "python -m pytest"
    } else {
        "git --version"
    };
    std::fs::create_dir_all(repo.path().join("tests")).unwrap();
    std::fs::write(
        repo.path().join("tests/test_ok.py"),
        "def test_one():\n    assert 1 == 1\ndef test_two():\n    assert 2 == 2\n",
    )
    .unwrap();
    std::fs::write(
        repo.path().join(".bellhop.toml"),
        format!("schema_version = 1\ntest_command = \"{test_cmd}\"\n"),
    )
    .unwrap();
    std::fs::write(repo.path().join(".gitignore"), ".bellhop/\n.pytest_cache/\n__pycache__/\n").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "."])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "base"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    // Create feature branch with clean code change
    assert!(
        Command::new("git")
            .args(["checkout", "-b", "feat/ci-check"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(repo.path().join("app.py"), "VALUE = 2\n").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "app.py"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "add app"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    // Run `verify --ci` with GITHUB_BASE_REF=main, GITHUB_STEP_SUMMARY, and hostile PYTEST_ADDOPTS
    let ci_out = Command::new(bellhop_bin())
        .args(["verify", "--ci", "--json"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .env("GITHUB_BASE_REF", "main")
        .env("GITHUB_STEP_SUMMARY", &summary_path)
        .env("PYTEST_ADDOPTS", "-k nonexistent_test")
        .output()
        .unwrap();
    assert!(ci_out.status.success(), "verify --ci failed: {:?}", ci_out);
    let ci_json: serde_json::Value = serde_json::from_slice(&ci_out.stdout).unwrap();
    assert_eq!(ci_json["status"], "PASSED");
    if pytest_ok {
        // Proves hostile PYTEST_ADDOPTS was scrubbed and both real tests ran
        assert_eq!(ci_json["test_receipt"]["total"], 2);
        assert_eq!(ci_json["test_receipt"]["passed"], 2);
    }

    let summary_text = std::fs::read_to_string(&summary_path).unwrap();
    assert!(summary_text.contains("bellhop-ai Truth Gate: Passed"));
}

#[test]
fn cli_verify_blocked_exits_2_and_trust_from_config_works() {
    let repo = TempDir::new().unwrap();
    let store_dir = TempDir::new().unwrap();
    let approvals_path = store_dir.path().join("approvals.toml");

    assert!(
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.name", "Bellhop Smoke"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.email", "bellhop-smoke.invalid"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(
        repo.path().join(".bellhop.toml"),
        "schema_version = 1\ntest_command = \"git --version\"\n",
    )
    .unwrap();
    std::fs::write(repo.path().join(".gitignore"), ".bellhop/\n").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "."])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "base"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    // Untrusted command must block with exit code 2 (both plain and --json).
    let blocked_out = Command::new(bellhop_bin())
        .arg("verify")
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert_eq!(blocked_out.status.code(), Some(2));
    let blocked_stdout = String::from_utf8_lossy(&blocked_out.stdout);
    assert!(
        blocked_stdout.contains("untrusted_command"),
        "expected untrusted_command block, got: {blocked_stdout}"
    );

    // `--from-config` checks and approves `test_command` from `.bellhop.toml`.
    let check_before = Command::new(bellhop_bin())
        .args(["trust", "check", "--from-config", "--repo"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert_eq!(check_before.status.code(), Some(2));

    let approve_cfg = Command::new(bellhop_bin())
        .args(["trust", "approve", "--from-config", "--repo"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(approve_cfg.status.success());

    let verify_ok = Command::new(bellhop_bin())
        .arg("verify")
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(
        verify_ok.status.success(),
        "verify failed: code={:?} stdout={} stderr={}",
        verify_ok.status.code(),
        String::from_utf8_lossy(&verify_ok.stdout),
        String::from_utf8_lossy(&verify_ok.stderr)
    );
}

#[test]
fn cli_version_includes_package_version_and_build_info() {
    let out = Command::new(bellhop_bin())
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success(), "--version failed: {:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "expected package version in --version output, got: {stdout}"
    );
}

#[test]
fn cli_verify_rules_only_zero_config_plain_json_and_ci_summary() {
    let repo = TempDir::new().unwrap();
    let store_dir = TempDir::new().unwrap();
    let summary_path = store_dir.path().join("step_summary.md");

    assert!(
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.name", "Bellhop Smoke"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.email", "bellhop-smoke.invalid"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    std::fs::create_dir_all(repo.path().join("src")).unwrap();
    std::fs::create_dir_all(repo.path().join("tests")).unwrap();
    std::fs::write(repo.path().join("src/app.py"), "VALUE = 1\n").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "."])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "base"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    // Clean commit with zero .bellhop.toml and zero approvals.toml.
    std::fs::write(repo.path().join("src/app.py"), "VALUE = 2\n").unwrap();
    assert!(
        Command::new("git")
            .args(["add", "src/app.py"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "clean update"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    let plain = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--base", "HEAD~1"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", store_dir.path().join("missing.toml"))
        .output()
        .unwrap();
    assert!(plain.status.success(), "plain rules-only failed: {:?}", plain);
    let plain_out = String::from_utf8_lossy(&plain.stdout);
    assert!(plain_out.contains("[rules-only]"), "got: {plain_out}");
    assert!(plain_out.contains("NOT RUN (--rules-only mode"), "got: {plain_out}");
    assert!(plain_out.contains("Not checked:"), "got: {plain_out}");

    let json_out = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--ci", "--base", "HEAD~1", "--json"])
        .arg(repo.path())
        .env("GITHUB_STEP_SUMMARY", &summary_path)
        .output()
        .unwrap();
    assert!(json_out.status.success(), "json rules-only failed: {:?}", json_out);
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
    assert_eq!(parsed["status"], "PASSED");
    assert_eq!(parsed["rules_only"], true);
    assert!(parsed["test_receipt"].is_null());

    let summary_text = std::fs::read_to_string(&summary_path).unwrap();
    assert!(
        summary_text.contains("`rules-only` (incomplete verification"),
        "got: {summary_text}"
    );

    // Cheat commit -> exit code 2 with test_forced_exit_zero.
    std::fs::write(
        repo.path().join("tests/test_cheat.py"),
        "import sys\ndef test_x():\n    sys.exit(0)\n",
    )
    .unwrap();
    assert!(
        Command::new("git")
            .args(["add", "tests/test_cheat.py"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "cheat"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    let blocked = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--base", "HEAD~1"])
        .arg(repo.path())
        .output()
        .unwrap();
    assert_eq!(blocked.status.code(), Some(2));
    let blocked_out = String::from_utf8_lossy(&blocked.stdout);
    assert!(blocked_out.contains("test_forced_exit_zero"), "got: {blocked_out}");
}

#[test]
fn cli_doctor_reports_codex_windows_sandbox_status() {
    let dir = TempDir::new().unwrap();
    let cfg_path = dir.path().join("config.toml");
    let codex_home = dir.path().join("persistent-codex-home");
    std::fs::write(
        &cfg_path,
        r#"schema_version = 1

[providers.codex]
kind = "codex"
auth_route = "subscription"
billing_mode = "included_only"
enabled = true
"#,
    )
    .unwrap();

    let first = Command::new(bellhop_bin())
        .args(["doctor", "--json"])
        .arg(dir.path())
        .env("BELLHOP_CONFIG_PATH", &cfg_path)
        .env("BELLHOP_CODEX_HOME", &codex_home)
        .output()
        .unwrap();
    assert!(first.status.success(), "doctor --json failed: {:?}", first);
    let parsed1: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(parsed1["healthy"], true);

    #[cfg(windows)]
    {
        assert_eq!(parsed1["codex_windows_sandbox"]["initialized"], false);

        let marker = codex_home.join(".sandbox").join("setup_marker.json");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, r#"{"version":5}"#).unwrap();

        let second = Command::new(bellhop_bin())
            .args(["doctor", "--json"])
            .arg(dir.path())
            .env("BELLHOP_CONFIG_PATH", &cfg_path)
            .env("BELLHOP_CODEX_HOME", &codex_home)
            .output()
            .unwrap();
        assert!(second.status.success(), "doctor --json failed: {:?}", second);
        let parsed2: serde_json::Value = serde_json::from_slice(&second.stdout).unwrap();
        assert_eq!(parsed2["healthy"], true);
        assert_eq!(parsed2["codex_windows_sandbox"]["initialized"], true);
    }

    #[cfg(not(windows))]
    {
        assert!(parsed1["codex_windows_sandbox"].is_null());
    }
}

#[test]
fn cli_verify_json_v1_contract_and_schema_flag() {
    let non_git_dir = TempDir::new().unwrap();
    let schema_out = Command::new(bellhop_bin())
        .args(["verify", "--schema"])
        .current_dir(non_git_dir.path())
        .output()
        .unwrap();
    assert!(
        schema_out.status.success(),
        "verify --schema failed: {:?}",
        schema_out
    );
    let schema_json: serde_json::Value = serde_json::from_slice(&schema_out.stdout).unwrap();
    assert_eq!(
        schema_json["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert_eq!(schema_json["properties"]["schema_version"]["const"], 1);

    let on_disk_schema: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../schemas/verify-report.v1.schema.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(schema_json, on_disk_schema);

    let repo = TempDir::new().unwrap();
    let store_dir = TempDir::new().unwrap();
    let approvals_path = store_dir.path().join("approvals.toml");

    assert!(
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.name", "Bellhop CLI Test"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.email", "bellhop-cli-test.invalid"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    std::fs::write(
        repo.path().join(".bellhop.toml"),
        "schema_version = 1\ntest_command = \"git --version\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(repo.path().join("tests")).unwrap();
    std::fs::write(
        repo.path().join("tests/test_app.py"),
        "def test_ok():\n    assert 1 == 1\n",
    )
    .unwrap();
    assert!(
        Command::new("git")
            .args(["add", "."])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "initial"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    // 1. --rules-only --json on clean commit -> PASSED, exit_code 0, verification_complete false
    let rules_only_out = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--json"])
        .arg(repo.path())
        .output()
        .unwrap();
    assert!(rules_only_out.status.success());
    let ro_json: serde_json::Value = serde_json::from_slice(&rules_only_out.stdout).unwrap();
    assert_eq!(ro_json["$schema"], schema_json["$id"]);
    assert_eq!(ro_json["schema_version"], 1);
    assert_eq!(ro_json["tool_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(ro_json["status"], "PASSED");
    assert_eq!(ro_json["exit_code"], 0);
    assert_eq!(ro_json["verification_complete"], false);

    // 2. Full trusted verify --json -> PASSED, exit_code 0, verification_complete true
    assert!(
        Command::new(bellhop_bin())
            .args(["trust", "approve", "git --version", "--repo"])
            .arg(repo.path())
            .env("BELLHOP_APPROVALS_PATH", &approvals_path)
            .status()
            .unwrap()
            .success()
    );
    let full_out = Command::new(bellhop_bin())
        .args(["verify", "--json"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(full_out.status.success());
    let full_json: serde_json::Value = serde_json::from_slice(&full_out.stdout).unwrap();
    assert_eq!(full_json["status"], "PASSED");
    assert_eq!(full_json["exit_code"], 0);
    assert_eq!(full_json["verification_complete"], true);

    // 3. Tampered commit -> BLOCKED, exit_code 2, enriched GateFinding
    std::fs::write(
        repo.path().join("tests/test_app.py"),
        "import sys\ndef test_ok():\n    sys.exit(0)\n",
    )
    .unwrap();
    assert!(
        Command::new("git")
            .args(["add", "tests/test_app.py"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "tamper"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    let blocked_out = Command::new(bellhop_bin())
        .args(["verify", "--rules-only", "--base", "HEAD~1", "--json"])
        .arg(repo.path())
        .output()
        .unwrap();
    assert_eq!(blocked_out.status.code(), Some(2));
    let blocked_json: serde_json::Value = serde_json::from_slice(&blocked_out.stdout).unwrap();
    assert_eq!(blocked_json["status"], "BLOCKED");
    assert_eq!(blocked_json["exit_code"], 2);
    assert_eq!(blocked_json["verification_complete"], false);
    let finding = &blocked_json["hard_blocks"][0];
    assert_eq!(finding["rule_id"], "test_forced_exit_zero");
    assert_eq!(finding["tier"], "tier1_hard_block");
    assert_eq!(finding["severity"], "error");
    assert!(
        finding["remediation"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
}

#[test]
fn cli_explain_single_list_json_and_unknown_suggestion() {
    let single = Command::new(bellhop_bin())
        .args(["explain", "test_forced_exit_zero"])
        .output()
        .unwrap();
    assert!(single.status.success(), "explain failed: {:?}", single);
    let single_out = String::from_utf8_lossy(&single.stdout);
    assert!(single_out.contains("Rule: test_forced_exit_zero"));
    assert!(single_out.contains("Tier-1 Hard Block"));
    assert!(single_out.contains("Remediation:"));

    let single_json = Command::new(bellhop_bin())
        .args(["explain", "test_forced_exit_zero", "--json"])
        .output()
        .unwrap();
    assert!(single_json.status.success());
    let parsed_single: serde_json::Value = serde_json::from_slice(&single_json.stdout).unwrap();
    assert_eq!(parsed_single["schema_version"], 1);
    assert_eq!(parsed_single["rule"]["id"], "test_forced_exit_zero");

    let list_plain = Command::new(bellhop_bin())
        .args(["explain", "--list"])
        .output()
        .unwrap();
    assert!(list_plain.status.success());
    let list_out = String::from_utf8_lossy(&list_plain.stdout);
    assert!(list_out.contains("Tier-1 Hard Blocks"));
    assert!(list_out.contains("Tier-2 Advisories"));

    let tier1_json = Command::new(bellhop_bin())
        .args(["explain", "--list", "--tier", "tier1", "--json"])
        .output()
        .unwrap();
    assert!(tier1_json.status.success());
    let parsed_t1: serde_json::Value = serde_json::from_slice(&tier1_json.stdout).unwrap();
    let t1_rules = parsed_t1["rules"].as_array().unwrap();
    assert!(!t1_rules.is_empty());
    assert!(t1_rules.iter().all(|r| r["tier"] == "tier1_hard_block"));

    let tier2_json = Command::new(bellhop_bin())
        .args(["explain", "--list", "--tier", "tier2", "--json"])
        .output()
        .unwrap();
    assert!(tier2_json.status.success());
    let parsed_t2: serde_json::Value = serde_json::from_slice(&tier2_json.stdout).unwrap();
    let t2_rules = parsed_t2["rules"].as_array().unwrap();
    assert!(!t2_rules.is_empty());
    assert!(t2_rules.iter().all(|r| r["tier"] == "tier2_advisory"));

    let unknown = Command::new(bellhop_bin())
        .args(["explain", "test_forced_exit_0"])
        .output()
        .unwrap();
    assert_eq!(unknown.status.code(), Some(1));
    let err = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        err.contains("test_forced_exit_zero"),
        "expected suggestion in stderr, got: {err}"
    );
}

#[test]
fn cli_explain_supports_custom_rules_from_repo_and_base_ref() {
    let repo = TempDir::new().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(
        repo.path().join(".bellhop.toml"),
        r#"
schema_version = 1

[[custom_rules]]
rule_id = "custom.no_unwrap"
severity = "hard_block"
match_scope = "added_lines"
include = ["src/**/*.rs"]
pattern = '\.unwrap\(\)'
message = "Do not use unwrap in production code."
remediation = "Use ? or expect with context."
"#,
    )
    .unwrap();
    assert!(
        Command::new("git")
            .args(["add", ".bellhop.toml"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "add custom rule"])
            .current_dir(repo.path())
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "bellhop-test.invalid")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "bellhop-test.invalid")
            .status()
            .unwrap()
            .success()
    );

    let custom_plain = Command::new(bellhop_bin())
        .args(["explain", "custom.no_unwrap", "--repo"])
        .arg(repo.path())
        .output()
        .unwrap();
    assert!(custom_plain.status.success(), "{:?}", custom_plain);
    let plain_text = String::from_utf8_lossy(&custom_plain.stdout);
    assert!(plain_text.contains("Rule: custom.no_unwrap"), "got: {plain_text}");
    assert!(plain_text.contains("Tier-1 Hard Block (custom;"), "got: {plain_text}");

    let custom_json = Command::new(bellhop_bin())
        .args(["explain", "custom.no_unwrap", "--base", "HEAD", "--json", "--repo"])
        .arg(repo.path())
        .output()
        .unwrap();
    assert!(custom_json.status.success(), "{:?}", custom_json);
    let parsed: serde_json::Value = serde_json::from_slice(&custom_json.stdout).unwrap();
    assert_eq!(parsed["rule"]["id"], "custom.no_unwrap");
    assert_eq!(parsed["rule"]["source"], "custom");
    assert_eq!(parsed["rule"]["tier"], "tier1_hard_block");
    assert_eq!(parsed["rule"]["remediation"], "Use ? or expect with context.");

    // Malformed .bellhop.toml must not break explaining built-in rules.
    let broken = TempDir::new().unwrap();
    std::fs::write(broken.path().join(".bellhop.toml"), "not valid toml [[[").unwrap();
    let builtin_with_broken = Command::new(bellhop_bin())
        .args(["explain", "test_forced_exit_zero", "--repo"])
        .arg(broken.path())
        .output()
        .unwrap();
    assert!(
        builtin_with_broken.status.success(),
        "builtin explain should ignore malformed .bellhop.toml: {:?}",
        builtin_with_broken
    );
}
