//! Repository initialization (`bellhop-ai init`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{
    ProjectConfig, RepoInstructions, discover_repo_instructions, infer_test_command,
};
use crate::git::GitRunner;
use crate::{BellhopError, Result};

/// Summary returned by [`init_repo`] / [`init_repo_with_options`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InitReport {
    pub repo_root: PathBuf,
    pub config_path: PathBuf,
    pub created: bool,
    pub kept_existing: bool,
    pub is_git_repo: bool,
    pub inferred_test_command: String,
    pub bellhop_dir_ignored: bool,
    pub stealth: bool,
    pub excluded_via_git_info: bool,
    pub instructions: RepoInstructions,
}

/// Initialize minimal `<repo>/.bellhop.toml` (`schema_version = 1`) without overwriting
/// existing config unless `force` is true, while respecting existing `AGENTS.md`/`SKILL.md`.
pub fn init_repo(
    repo_path: &Path,
    test_command_override: Option<&str>,
    force: bool,
) -> Result<InitReport> {
    init_repo_with_options(repo_path, test_command_override, force, false)
}

/// Initialize Bellhop in `<repo>/.bellhop.toml` or, when `stealth` is true, in
/// `<repo>/.bellhop/local.toml` with `.bellhop/` hidden via `.git/info/exclude`.
pub fn init_repo_with_options(
    repo_path: &Path,
    test_command_override: Option<&str>,
    force: bool,
    stealth: bool,
) -> Result<InitReport> {
    if !repo_path.is_dir() {
        return Err(BellhopError::Config(format!(
            "Repository directory does not exist: '{}'",
            repo_path.display()
        )));
    }
    let root = dunce::canonicalize(repo_path)?;
    let is_git_repo = GitRunner::discover(&root).is_ok();
    let instructions = discover_repo_instructions(&root);
    let mut excluded_via_git_info = false;
    if stealth && is_git_repo && !is_bellhop_dir_ignored(&root) {
        excluded_via_git_info = ensure_bellhop_git_exclude(&root)?;
    }
    let bellhop_dir_ignored = is_bellhop_dir_ignored(&root);
    let cfg_path = if stealth {
        root.join(".bellhop").join("local.toml")
    } else {
        root.join(".bellhop.toml")
    };
    let inferred = match test_command_override {
        Some(cmd) => cmd.trim().to_string(),
        None => infer_test_command(&root),
    };

    if cfg_path.is_file() && !force {
        return Ok(InitReport {
            repo_root: root,
            config_path: cfg_path,
            created: false,
            kept_existing: true,
            is_git_repo,
            inferred_test_command: inferred,
            bellhop_dir_ignored,
            stealth,
            excluded_via_git_info,
            instructions,
        });
    }

    let cfg = ProjectConfig {
        test_command: inferred.clone(),
        ..ProjectConfig::default()
    };
    if stealth {
        if let Some(parent) = cfg_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&cfg_path, cfg.to_toml_string()?)?;
    } else {
        cfg.save_to_repo(&root)?;
    }

    Ok(InitReport {
        repo_root: root,
        config_path: cfg_path,
        created: true,
        kept_existing: false,
        is_git_repo,
        inferred_test_command: inferred,
        bellhop_dir_ignored,
        stealth,
        excluded_via_git_info,
        instructions,
    })
}

fn ensure_bellhop_git_exclude(root: &Path) -> Result<bool> {
    let Ok(git) = GitRunner::discover(root) else {
        return Ok(false);
    };
    let rel_or_abs = git.run_checked(&["rev-parse", "--git-path", "info/exclude"])?;
    let raw = PathBuf::from(rel_or_abs.trim());
    let exclude_path = if raw.is_absolute() {
        raw
    } else {
        git.repo_root().join(raw)
    };
    if let Some(parent) = exclude_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let existing = std::fs::read_to_string(&exclude_path).unwrap_or_default();
    if existing.lines().any(|line| {
        matches!(
            line.trim(),
            ".bellhop" | ".bellhop/" | "/.bellhop" | "/.bellhop/" | ".bellhop/*" | ".bellhop/**"
        )
    }) {
        return Ok(false);
    }

    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();
    if !lines.iter().any(|l| l.trim() == "# Bellhop stealth local files") {
        lines.push("# Bellhop stealth local files".to_string());
    }
    lines.push(".bellhop/".to_string());
    let mut rendered = lines.join("\n");
    rendered.push('\n');
    std::fs::write(&exclude_path, rendered)?;
    Ok(true)
}

fn is_bellhop_dir_ignored(root: &Path) -> bool {
    if let Ok(git) = GitRunner::discover(root) {
        return git
            .run_raw(&["check-ignore", "-q", ".bellhop/HANDOFF.md"])
            .is_ok_and(|out| out.status_code == 0);
    }

    let Ok(gitignore) = std::fs::read_to_string(root.join(".gitignore")) else {
        return false;
    };
    gitignore.lines().any(|line| {
        let trimmed = line.trim();
        matches!(
            trimmed,
            ".bellhop" | ".bellhop/" | "/.bellhop" | "/.bellhop/" | ".bellhop/*" | ".bellhop/**"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn init_creates_minimal_config_and_preserves_existing() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname='demo'\n").unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "# stay").unwrap();

        let first = init_repo(dir.path(), None, false).unwrap();
        assert!(first.created);
        assert!(!first.kept_existing);
        assert_eq!(first.inferred_test_command, "cargo test");
        assert_eq!(first.instructions.agents_md, vec!["AGENTS.md"]);

        let loaded = ProjectConfig::load_from_repo(dir.path()).unwrap();
        assert_eq!(loaded.config.schema_version, 1);
        assert_eq!(loaded.config.test_command, "cargo test");

        // Second run without --force keeps existing file.
        std::fs::write(
            dir.path().join(".bellhop.toml"),
            "schema_version = 1\ntest_command = \"custom\"\n",
        )
        .unwrap();
        let second = init_repo(dir.path(), None, false).unwrap();
        assert!(!second.created);
        assert!(second.kept_existing);
        assert_eq!(
            ProjectConfig::load_from_repo(dir.path())
                .unwrap()
                .config
                .test_command,
            "custom"
        );
    }

    #[test]
    fn init_detects_whether_bellhop_dir_is_gitignored() {
        let dir = TempDir::new().unwrap();
        let before = init_repo(dir.path(), Some("cargo test"), false).unwrap();
        assert!(!before.bellhop_dir_ignored);

        std::fs::write(dir.path().join(".gitignore"), "target/\n.bellhop/\n").unwrap();
        let after = init_repo(dir.path(), Some("cargo test"), false).unwrap();
        assert!(after.bellhop_dir_ignored);
    }

    #[test]
    fn init_stealth_writes_local_toml_and_updates_git_info_exclude() {
        let dir = TempDir::new().unwrap();
        let git_init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(git_init.status.success());

        let rep = init_repo_with_options(dir.path(), Some("cargo test"), false, true).unwrap();
        assert!(rep.created);
        assert!(rep.stealth);
        assert!(rep.excluded_via_git_info);
        assert!(rep.bellhop_dir_ignored);
        assert!(!dir.path().join(".bellhop.toml").exists());
        assert!(dir.path().join(".bellhop").join("local.toml").is_file());

        let exclude =
            std::fs::read_to_string(dir.path().join(".git").join("info").join("exclude")).unwrap();
        assert!(exclude.contains(".bellhop/"));

        let status = std::process::Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(status.status.success());
        assert!(String::from_utf8_lossy(&status.stdout).trim().is_empty());

        let second = init_repo_with_options(dir.path(), Some("cargo test"), false, true).unwrap();
        assert!(!second.created);
        assert!(second.kept_existing);
    }
}
