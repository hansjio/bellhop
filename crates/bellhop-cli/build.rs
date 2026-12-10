use std::path::Path;
use std::process::Command;

fn main() {
    let pkg_ver = env!("CARGO_PKG_VERSION");
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    let git_head = Path::new(&manifest_dir).join("../../.git/HEAD");
    if git_head.exists() {
        println!("cargo:rerun-if-changed={}", git_head.display());
    }

    let version = match git_sha(&manifest_dir) {
        Some((sha, dirty)) => {
            let suffix = if dirty { "-dirty" } else { "" };
            format!("{pkg_ver} (git {sha}{suffix})")
        }
        None => pkg_ver.to_string(),
    };
    println!("cargo:rustc-env=BELLHOP_BUILD_VERSION={version}");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/STACK:8388608");
    }
}

fn git_sha(dir: &str) -> Option<(String, bool)> {
    let sha_out = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .current_dir(dir)
        .output()
        .ok()?;
    if !sha_out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&sha_out.stdout).trim().to_string();
    if sha.is_empty() {
        return None;
    }
    let status_out = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=no"])
        .current_dir(dir)
        .output()
        .ok();
    let dirty = status_out.is_some_and(|o| o.status.success() && !o.stdout.is_empty());
    Some((sha, dirty))
}
