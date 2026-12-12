//! Repository initialization (`bellhop-ai init`).

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{
    ProjectConfig, RepoInstructions, SCHEMA_VERSION, discover_repo_instructions,
    infer_test_command,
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
    let tracked_test_command = if stealth && test_command_override.is_none() {
        let tracked_path = root.join(".bellhop.toml");
        if tracked_path.is_file() {
            std::fs::read_to_string(&tracked_path)
                .ok()
                .and_then(|raw| toml::from_str::<ProjectConfig>(&raw).ok())
                .map(|cfg| cfg.test_command.trim().to_string())
                .filter(|cmd| !cmd.is_empty())
        } else {
            None
        }
    } else {
        None
    };

    let inferred = match test_command_override {
        Some(cmd) => cmd.trim().to_string(),
        None => tracked_test_command
            .clone()
            .unwrap_or_else(|| infer_test_command(&root)),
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

#[derive(Serialize)]
struct StealthLocalConfig {
    schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    test_command: Option<String>,
}

    if stealth {
        if let Some(parent) = cfg_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let local_test_command = if test_command_override.is_none() && tracked_test_command.is_some()
        {
            None
        } else {
            Some(inferred.clone())
        };
        let local_cfg = StealthLocalConfig {
            schema_version: SCHEMA_VERSION,
            test_command: local_test_command,
        };
        let toml_text = toml::to_string_pretty(&local_cfg).map_err(|e| {
            BellhopError::Config(format!("Failed to serialize .bellhop/local.toml: {e}"))
        })?;
        std::fs::write(&cfg_path, toml_text)?;
    } else {
        let cfg = ProjectConfig {
            test_command: inferred.clone(),
            ..ProjectConfig::default()
        };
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
    if is_bellhop_dir_ignored(root) {
        return Ok(false);
    }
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
    let existing = match std::fs::read(&exclude_path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };

    let mut append_buf = Vec::new();
    if !existing.is_empty() && !existing.ends_with(b"\n") {
        append_buf.push(b'\n');
    }
    append_buf.extend_from_slice(b"# Bellhop stealth local files\n.bellhop/\n");

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&exclude_path)?;
    file.write_all(&append_buf)?;
    Ok(is_bellhop_dir_ignored(root))
}

fn is_bellhop_dir_ignored(root: &Path) -> bool {
    if let Ok(git) = GitRunner::discover(root) {
        let local_ignored = git
            .run_raw(&["check-ignore", "-q", ".bellhop/local.toml"])
            .is_ok_and(|out| out.status_code == 0);
        let handoff_ignored = git
            .run_raw(&["check-ignore", "-q", ".bellhop/HANDOFF.md"])
            .is_ok_and(|out| out.status_code == 0);
        return local_ignored && handoff_ignored;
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

    #[test]
    fn init_stealth_preserves_tracked_stop_hook_mode_and_raw_exclude_bytes() {
        use crate::config::StopHookMode;

        let dir = TempDir::new().unwrap();
        let git_init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(git_init.status.success());

        // Tracked .bellhop.toml with stop_hook_mode = "full"
        std::fs::write(
            dir.path().join(".bellhop.toml"),
            "schema_version = 1\ntest_command = \"cargo test\"\nstop_hook_mode = \"full\"\n",
        )
        .unwrap();

        // Pre-populate .git/info/exclude with non-UTF-8 bytes + an earlier negation
        let exclude_path = dir.path().join(".git").join("info").join("exclude");
        std::fs::create_dir_all(exclude_path.parent().unwrap()).unwrap();
        let mut initial_bytes = vec![b'#', b' ', 0xff, 0xfe, b'\n'];
        initial_bytes.extend_from_slice(b".bellhop/\n!.bellhop/\n");
        std::fs::write(&exclude_path, &initial_bytes).unwrap();

        let rep = init_repo_with_options(dir.path(), Some("cargo test"), false, true).unwrap();
        assert!(rep.created);
        assert!(rep.excluded_via_git_info);
        assert!(rep.bellhop_dir_ignored);

        // Non-UTF-8 prefix bytes must be preserved verbatim.
        let updated_bytes = std::fs::read(&exclude_path).unwrap();
        assert!(updated_bytes.starts_with(&initial_bytes));

        // Tracked stop_hook_mode = "full" must NOT be overwritten by local.toml.
        let loaded = ProjectConfig::load_from_repo(dir.path()).unwrap();
        assert_eq!(loaded.config.stop_hook_mode, StopHookMode::Full);
    }

    #[test]
    fn init_stealth_preserves_tracked_test_command_when_no_override_given() {
        let dir = TempDir::new().unwrap();
        let git_init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(git_init.status.success());

        // Cargo.toml would otherwise infer "cargo test"
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"sample\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join(".bellhop.toml"),
            "schema_version = 1\ntest_command = \"cargo test --workspace --all-features\"\n",
        )
        .unwrap();

        let rep = init_repo_with_options(dir.path(), None, false, true).unwrap();
        assert!(rep.created);
        assert_eq!(
            rep.inferred_test_command,
            "cargo test --workspace --all-features"
        );

        let local_raw =
            std::fs::read_to_string(dir.path().join(".bellhop").join("local.toml")).unwrap();
        assert!(!local_raw.contains("test_command"));

        let loaded = ProjectConfig::load_from_repo(dir.path()).unwrap();
        assert_eq!(
            loaded.config.test_command,
            "cargo test --workspace --all-features"
        );
    }
}
