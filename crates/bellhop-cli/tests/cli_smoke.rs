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

    // 1. `bellhop-ai init --json`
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

    // 2. `bellhop-ai trust check` before approval exits 2
    let check_before = Command::new(bellhop_bin())
        .args(["trust", "check", "cargo test", "--json", "--repo"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert_eq!(check_before.status.code(), Some(2));
    let before_json: serde_json::Value = serde_json::from_slice(&check_before.stdout).unwrap();
    assert_eq!(before_json["approved"], false);

    // 3. `bellhop-ai trust approve` succeeds and subsequent `check` returns 0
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
    let after_json: serde_json::Value = serde_json::from_slice(&check_after.stdout).unwrap();
    assert_eq!(after_json["approved"], true);

    // 4. `bellhop-ai trust revoke` removes approval
    let revoke_out = Command::new(bellhop_bin())
        .args(["trust", "revoke", "--json", "--repo"])
        .arg(repo.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(revoke_out.status.success());
    let revoke_json: serde_json::Value = serde_json::from_slice(&revoke_out.stdout).unwrap();
    assert_eq!(revoke_json["removed"], 1);
}
