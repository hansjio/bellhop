//! Repository initialization (`bellhop-ai init`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{
    ProjectConfig, RepoInstructions, discover_repo_instructions, infer_test_command,
};
use crate::git::GitRunner;
use crate::{BellhopError, Result};

/// Summary returned by [`init_repo`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InitReport {
    pub repo_root: PathBuf,
    pub config_path: PathBuf,
    pub created: bool,
    pub kept_existing: bool,
    pub is_git_repo: bool,
    pub inferred_test_command: String,
    pub bellhop_dir_ignored: bool,
    pub instructions: RepoInstructions,
}

/// Initialize minimal `<repo>/.bellhop.toml` (`schema_version = 1`) without overwriting
/// existing config unless `force` is true, while respecting existing `AGENTS.md`/`SKILL.md`.
pub fn init_repo(
    repo_path: &Path,
    test_command_override: Option<&str>,
    force: bool,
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
    let bellhop_dir_ignored = is_bellhop_dir_ignored(&root);
    let cfg_path = root.join(".bellhop.toml");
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
            instructions,
        });
    }

    let cfg = ProjectConfig {
        test_command: inferred.clone(),
        ..ProjectConfig::default()
    };
    cfg.save_to_repo(&root)?;

    Ok(InitReport {
        repo_root: root,
        config_path: cfg_path,
        created: true,
        kept_existing: false,
        is_git_repo,
        inferred_test_command: inferred,
        bellhop_dir_ignored,
        instructions,
    })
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
}
