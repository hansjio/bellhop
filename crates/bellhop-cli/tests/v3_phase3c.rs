use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

fn bellhop_bin() -> &'static str {
    env!("CARGO_BIN_EXE_bellhop-ai")
}

#[test]
fn cli_roles_applies_project_and_stealth_local_overrides() {
    let dir = TempDir::new().unwrap();
    let cfg_dir = TempDir::new().unwrap();
    let cfg_path = cfg_dir.path().join("config.toml");
    let repo = dir.path();

    std::fs::write(
        &cfg_path,
        r#"
schema_version = 1

[roles]
lead = ["claude", "codex"]
builder = ["agy"]
blind_reviewer = ["codex"]

[providers.claude]
kind = "claude"
auth_route = "subscription"
billing_mode = "included_only"
command = "claude"

[providers.codex]
kind = "codex"
auth_route = "subscription"
billing_mode = "included_only"
command = "codex"

[providers.agy]
kind = "agy"
auth_route = "subscription"
billing_mode = "included_only"
command = "agy"
"#,
    )
    .unwrap();

    // Stealth `.bellhop/local.toml` works even without `.bellhop.toml` or `.git`.
    std::fs::create_dir_all(repo.join(".bellhop")).unwrap();
    std::fs::write(
        repo.join(".bellhop/local.toml"),
        "schema_version = 1\n[roles]\nlead = [\"codex\", \"claude\"]\n",
    )
    .unwrap();

    let out = Command::new(bellhop_bin())
        .args(["roles", "--repo"])
        .arg(repo)
        .args(["--resolved", "--json"])
        .env("BELLHOP_CONFIG_PATH", &cfg_path)
        .output()
        .unwrap();
    assert!(out.status.success(), "roles failed: {:?}", out);
    let val: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["lead"][0]["provider"], "codex");
    assert_eq!(val["lead"][1]["provider"], "claude");
}

#[test]
fn cli_loadout_add_enable_status_disable_roundtrip() {
    let lib = TempDir::new().unwrap();
    let src = TempDir::new().unwrap();
    let repo = TempDir::new().unwrap();
    std::fs::write(src.path().join("SKILL.md"), "# Focus Skill\nKeep changes minimal.\n").unwrap();

    let add_out = Command::new(bellhop_bin())
        .args(["loadout", "add", "skills", "focus-skill"])
        .arg(src.path())
        .arg("--json")
        .env("BELLHOP_LIBRARY_DIR", lib.path())
        .output()
        .unwrap();
    assert!(add_out.status.success(), "add failed: {:?}", add_out);

    let enable_out = Command::new(bellhop_bin())
        .args(["loadout", "enable", "skills", "focus-skill", "--repo"])
        .arg(repo.path())
        .arg("--json")
        .env("BELLHOP_LIBRARY_DIR", lib.path())
        .output()
        .unwrap();
    assert!(enable_out.status.success(), "enable failed: {:?}", enable_out);
    assert!(repo.path().join(".agents/skills/focus-skill/SKILL.md").is_file());

    let status_out = Command::new(bellhop_bin())
        .args(["loadout", "status", "--repo"])
        .arg(repo.path())
        .arg("--json")
        .env("BELLHOP_LIBRARY_DIR", lib.path())
        .output()
        .unwrap();
    assert!(status_out.status.success(), "status failed: {:?}", status_out);
    let status_json: Value = serde_json::from_slice(&status_out.stdout).unwrap();
    assert_eq!(status_json["entries"].as_array().unwrap().len(), 1);
    assert_eq!(status_json["entries"][0]["drifted"], false);

    let disable_out = Command::new(bellhop_bin())
        .args(["loadout", "disable", "skills", "focus-skill", "--repo"])
        .arg(repo.path())
        .arg("--json")
        .env("BELLHOP_LIBRARY_DIR", lib.path())
        .output()
        .unwrap();
    assert!(disable_out.status.success(), "disable failed: {:?}", disable_out);
    assert!(!repo.path().join(".agents/skills/focus-skill/SKILL.md").exists());
}

#[test]
fn cli_perks_init_and_json_evaluation() {
    let dir = TempDir::new().unwrap();
    let perks_path = dir.path().join("perks.toml");
    let repo = TempDir::new().unwrap();

    let out = Command::new(bellhop_bin())
        .args(["perks", "--init", "--json"])
        .arg(repo.path())
        .env("BELLHOP_PERKS_PATH", &perks_path)
        .output()
        .unwrap();
    assert!(out.status.success(), "perks failed: {:?}", out);
    assert!(perks_path.is_file());

    let val: Value = serde_json::from_slice(&out.stdout).unwrap();
    let perks = val["perks"].as_array().unwrap();
    assert!(perks.iter().any(|p| p["id"] == "codex-cloud" && p["execution_plane"] == "cloud-execution"));
    assert!(perks.iter().any(|p| p["id"] == "claude-code-local" && p["execution_plane"] == "local-execution"));
}
