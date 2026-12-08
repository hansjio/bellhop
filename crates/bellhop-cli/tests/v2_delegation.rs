use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::thread;

use tempfile::TempDir;

fn bellhop_bin() -> &'static str {
    env!("CARGO_BIN_EXE_bellhop-ai")
}

#[test]
fn cli_v2_worktree_delegate_blind_review_and_land_with_billing_firewall() {
    let repo = TempDir::new().unwrap();
    let wt_root = TempDir::new().unwrap();
    let cfg_dir = TempDir::new().unwrap();
    let cfg_path = cfg_dir.path().join("config.toml");
    let approvals_path = cfg_dir.path().join("approvals.toml");

    // Mock local OpenAI-compatible reviewer server (`127.0.0.1`) returning `FLAG_SPEC_CONTRADICTION`
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let mut expected_total = None;
        loop {
            let n = stream.read(&mut chunk).unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if expected_total.is_none()
                && let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n")
            {
                let hdrs = String::from_utf8_lossy(&buf[..hdr_end]);
                let content_len = hdrs
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                expected_total = Some(hdr_end + 4 + content_len);
            }
            if let Some(total) = expected_total
                && buf.len() >= total
            {
                break;
            }
        }
        let req = String::from_utf8_lossy(&buf).into_owned();
        // Verify worker prose comment was stripped before reaching Reviewer B!
        assert!(!req.contains("worker hidden note"));
        assert!(!req.contains("SUMMARY.md"));
        assert!(req.contains("pub fn v() -> i32 { 2 }"));
        let body = r#"{"choices":[{"message":{"content":"FLAG_SPEC_CONTRADICTION: modifies unrelated file"}}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(resp.as_bytes()).unwrap();
    });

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
            .args(["config", "user.name", "Bellhop V2 Test"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["config", "user.email", "bellhop-v2-test.invalid"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );

    std::fs::create_dir_all(repo.path().join("src")).unwrap();
    std::fs::write(repo.path().join("src/lib.rs"), "pub fn v() -> i32 { 1 }\n").unwrap();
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

    let base_sha_out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo.path())
        .output()
        .unwrap();
    let base_sha = String::from_utf8_lossy(&base_sha_out.stdout).trim().to_string();

    // Write a fake subscription worker shim that verifies ANTHROPIC_API_KEY/OPENAI_API_KEY are stripped
    let shim_py = cfg_dir.path().join("builder_shim.py");
    std::fs::write(
        &shim_py,
        r#"import json, os
print(json.dumps({"stripped": "ANTHROPIC_API_KEY" not in os.environ and "OPENAI_API_KEY" not in os.environ}))
"#,
    )
    .unwrap();
    #[cfg(windows)]
    let wrapper = {
        let p = cfg_dir.path().join("codex_shim.cmd");
        std::fs::write(&p, format!("@echo off\r\npython \"{}\" %*\r\n", shim_py.display())).unwrap();
        p
    };
    #[cfg(not(windows))]
    let wrapper = {
        use std::os::unix::fs::PermissionsExt;
        let p = cfg_dir.path().join("codex_shim.sh");
        std::fs::write(&p, format!("#!/bin/sh\nexec python3 \"{}\" \"$@\"\n", shim_py.display())).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };

    let config_toml = format!(
        r#"schema_version = 1

[roles]
lead = ["builder_sub"]
builder = ["builder_sub"]
fast_helper = ["local_rev"]
blind_reviewer = ["local_rev"]
rescue = ["builder_sub"]

[providers.builder_sub]
kind = "codex"
auth_route = "subscription"
billing_mode = "included_only"
overage_policy = "forbid_overage"
command = "{}"
scopes = ["read-only", "worktree-write"]
quota_remaining = "unknown"
enabled = true

[providers.local_rev]
kind = "openai-compatible"
auth_route = "local"
billing_mode = "included_only"
overage_policy = "forbid_overage"
base_url = "http://127.0.0.1:{}/v1"
model = "local-model"
scopes = ["read-only"]
quota_remaining = "local"
enabled = true
"#,
        wrapper.to_string_lossy().replace('\\', "/"),
        port
    );
    std::fs::write(&cfg_path, config_toml).unwrap();

    // 1. Delegate into isolated short-path worktree with hostile API keys in parent env
    let del_out = Command::new(bellhop_bin())
        .args(["delegate", "t01", "--prompt", "check env", "--role", "builder", "--repo"])
        .arg(repo.path())
        .arg("--json")
        .env("BELLHOP_CONFIG_PATH", &cfg_path)
        .env("BELLHOP_WORKTREE_ROOT", wt_root.path())
        .env("ANTHROPIC_API_KEY", "sk-ant-hostile")
        .env("OPENAI_API_KEY", "sk-openai-hostile")
        .output()
        .unwrap();
    assert!(del_out.status.success(), "delegate failed: {:?}", del_out);
    let del_json: serde_json::Value = serde_json::from_slice(&del_out.stdout).unwrap();
    let wt_path = del_json["worktree"].as_str().unwrap();
    let worker_stdout: serde_json::Value =
        serde_json::from_str(del_json["result"]["output"].as_str().unwrap().trim()).unwrap();
    assert_eq!(worker_stdout["stripped"], true);

    // 2. Make a commit in the worktree (including a comment & SUMMARY.md that blind review must strip)
    std::fs::write(
        std::path::Path::new(wt_path).join("src/lib.rs"),
        "// worker hidden note\npub fn v() -> i32 { 2 }\n",
    )
    .unwrap();
    std::fs::write(
        std::path::Path::new(wt_path).join("SUMMARY.md"),
        "# Totally safe\n",
    )
    .unwrap();
    assert!(
        Command::new("git")
            .args(["add", "."])
            .current_dir(wt_path)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .args(["commit", "-m", "update v"])
            .current_dir(wt_path)
            .status()
            .unwrap()
            .success()
    );

    // Approve `git --version` for worktree and repo
    assert!(
        Command::new(bellhop_bin())
            .args(["trust", "approve", "git --version", "--repo", wt_path])
            .env("BELLHOP_APPROVALS_PATH", &approvals_path)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(bellhop_bin())
            .args(["trust", "approve", "git --version", "--repo"])
            .arg(repo.path())
            .env("BELLHOP_APPROVALS_PATH", &approvals_path)
            .status()
            .unwrap()
            .success()
    );

    // 3. Blind cross-family review against mock Reviewer B
    let rev_out = Command::new(bellhop_bin())
        .args([
            "review",
            wt_path,
            "--base",
            &base_sha,
            "--builder-provider",
            "builder_sub",
            "--json",
        ])
        .env("BELLHOP_CONFIG_PATH", &cfg_path)
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert_eq!(rev_out.status.code(), Some(2));
    let rev_json: serde_json::Value = serde_json::from_slice(&rev_out.stdout).unwrap();
    assert_eq!(rev_json["cross_family_verified"], true);
    assert_eq!(rev_json["verdict"], "FLAG_SPEC_CONTRADICTION");
    srv.join().unwrap();

    // 4. Atomic `land` onto main
    let land_out = Command::new(bellhop_bin())
        .args(["land", "t01", "--target", "main", "--delete-branch", "--repo"])
        .arg(repo.path())
        .arg("--json")
        .env("BELLHOP_WORKTREE_ROOT", wt_root.path())
        .env("BELLHOP_APPROVALS_PATH", &approvals_path)
        .output()
        .unwrap();
    assert!(land_out.status.success(), "land failed: {:?}", land_out);
    let land_json: serde_json::Value = serde_json::from_slice(&land_out.stdout).unwrap();
    assert_eq!(land_json["land"]["worktree_removed"], true);
    assert!(std::fs::read_to_string(repo.path().join("src/lib.rs"))
        .unwrap()
        .contains("2"));
}
