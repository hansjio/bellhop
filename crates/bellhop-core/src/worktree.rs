//! Isolated short-path Git worktrees (`<= 240` char guard), common-dir locking,
//! cooldown WIP checkpoints, and atomic CAS `land` with mandatory post-rebase re-verify.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
#[cfg(windows)]
use sha2::{Digest, Sha256};

use crate::config::ProjectConfig;
use crate::git::GitRunner;
use crate::verify::{VerifyOptions, VerifyReport, VerifyStatus, verify_repo};
use crate::{BellhopError, Result};

/// Maximum safe worktree root path length on Windows (`<= 240`).
pub const MAX_WORKTREE_PATH_LEN: usize = 240;

/// Metadata stored inside `<worktree>/.bellhop/meta.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeMeta {
    pub task_id: String,
    pub branch: String,
    pub base_sha: String,
    pub target_branch: Option<String>,
    pub worktree_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_family: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contributing_families: Vec<String>,
}

/// Summary returned after creating or opening a worktree.
#[derive(Debug, Clone, Serialize)]
pub struct WorktreeInfo {
    pub task_id: String,
    pub branch: String,
    pub path: PathBuf,
    pub base_sha: String,
    pub head_sha: String,
}

/// Result returned after atomic [`land_worktree`].
#[derive(Debug, Clone, Serialize)]
pub struct LandReport {
    pub task_id: String,
    pub target_branch: String,
    pub old_target_sha: String,
    pub landed_sha: String,
    pub backup_ref: String,
    pub verify_status: VerifyStatus,
    pub worktree_removed: bool,
}

/// Validate and normalize a task identifier (`^[a-z0-9][a-z0-9._-]{0,39}$`, no `..`).
pub fn validate_task_id(task_id: &str) -> Result<String> {
    let trimmed = task_id.trim();
    if trimmed.is_empty() || trimmed.len() > 40 || trimmed.contains("..") {
        return Err(BellhopError::Config(format!(
            "Invalid task_id '{task_id}': use 1-40 alphanumeric, '.', '_', or '-' characters."
        )));
    }
    let mut chars = trimmed.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !first_ok || !rest_ok {
        return Err(BellhopError::Config(format!(
            "Invalid task_id '{task_id}': use 1-40 alphanumeric, '.', '_', or '-' characters."
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Manages isolated Git worktrees for a repository.
#[derive(Debug, Clone)]
pub struct WorktreeManager {
    git: GitRunner,
    branch_prefix: String,
    worktree_base: PathBuf,
}

impl WorktreeManager {
    /// Discover repo from `path` and configure short worktree paths.
    pub fn discover(path: impl AsRef<Path>) -> Result<Self> {
        let git = GitRunner::discover(path)?;
        let cfg = ProjectConfig::load_from_repo(git.repo_root())?.config;
        let worktree_base = resolve_worktree_base(git.repo_root(), &cfg)?;
        Ok(Self {
            git,
            branch_prefix: cfg.branch_prefix,
            worktree_base,
        })
    }

    /// Canonical repository root.
    pub fn repo_root(&self) -> &Path {
        self.git.repo_root()
    }

    /// Compute the branch name for `task_id`.
    pub fn branch_name(&self, task_id: &str) -> Result<String> {
        let slug = validate_task_id(task_id)?;
        Ok(format!("{}{slug}", self.branch_prefix))
    }

    /// Compute and validate (`<= 240` chars) the worktree directory for `task_id`.
    pub fn worktree_path(&self, task_id: &str) -> Result<PathBuf> {
        let slug = validate_task_id(task_id)?;
        let p = self.worktree_base.join(&slug);
        let len = p.to_string_lossy().len();
        if len > MAX_WORKTREE_PATH_LEN {
            return Err(BellhopError::Config(format!(
                "Worktree path exceeds {MAX_WORKTREE_PATH_LEN}-char Windows guard ({len} chars): '{}'",
                p.display()
            )));
        }
        Ok(p)
    }

    /// Create (or reuse) an isolated task worktree and branch under common-dir file lock.
    pub fn create(&self, task_id: &str, base_ref: Option<&str>) -> Result<WorktreeInfo> {
        let slug = validate_task_id(task_id)?;
        let branch = self.branch_name(&slug)?;
        let wt_path = self.worktree_path(&slug)?;
        let ref_spec = base_ref.unwrap_or("HEAD");
        let base_sha = self.git.resolve_ref(ref_spec)?;
        let target_branch = self.git.current_branch()?;

        let _lock = self.acquire_common_dir_lock()?;

        if wt_path.is_dir() {
            let wt_git = GitRunner::new(&wt_path)?;
            let head_sha = wt_git.head_sha()?;
            let saved_base = read_meta(&wt_path)
                .map(|m| m.base_sha)
                .unwrap_or(base_sha);
            return Ok(WorktreeInfo {
                task_id: slug,
                branch,
                path: dunce::canonicalize(&wt_path)?,
                base_sha: saved_base,
                head_sha,
            });
        }

        if let Some(parent) = wt_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let wt_str = wt_path.to_string_lossy().into_owned();
        let branch_exists = self
            .git
            .run_raw(&["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")])?
            .status_code
            == 0;

        let resolved_base = if branch_exists {
            self.git.run_checked(&["worktree", "add", &wt_str, &branch])?;
            self.git
                .run_checked(&["merge-base", ref_spec, &branch])?
                .trim()
                .to_string()
        } else {
            self.git
                .run_checked(&["worktree", "add", "-b", &branch, &wt_str, &base_sha])?;
            base_sha
        };

        let canonical_wt = dunce::canonicalize(&wt_path)?;
        let wt_git = GitRunner::new(&canonical_wt)?;
        let head_sha = wt_git.head_sha()?;

        let bh_dir = canonical_wt.join(".bellhop");
        std::fs::create_dir_all(&bh_dir)?;
        let meta = WorktreeMeta {
            task_id: slug.clone(),
            branch: branch.clone(),
            base_sha: resolved_base.clone(),
            target_branch,
            worktree_path: canonical_wt.clone(),
            last_provider: None,
            last_model: None,
            author_family: None,
            contributing_families: Vec::new(),
        };
        std::fs::write(
            bh_dir.join("meta.json"),
            serde_json::to_string_pretty(&meta).unwrap(),
        )?;

        Ok(WorktreeInfo {
            task_id: slug,
            branch,
            path: canonical_wt,
            base_sha: resolved_base,
            head_sha,
        })
    }

    /// Remove a task worktree (and optionally delete its branch) under common-dir lock.
    pub fn remove(&self, task_id: &str, force: bool, delete_branch: bool) -> Result<()> {
        let slug = validate_task_id(task_id)?;
        let branch = self.branch_name(&slug)?;
        let wt_path = self.worktree_path(&slug)?;

        let _lock = self.acquire_common_dir_lock()?;
        if wt_path.exists() {
            let wt_str = wt_path.to_string_lossy().into_owned();
            let mut args = vec!["worktree", "remove"];
            if force {
                args.push("--force");
            }
            args.push(&wt_str);
            let out = self.git.run_raw(&args)?;
            if out.status_code != 0 {
                if !force {
                    return Err(BellhopError::Git(format!(
                        "Failed to remove worktree '{}': {}",
                        wt_path.display(),
                        out.stderr.trim()
                    )));
                }
                std::fs::remove_dir_all(&wt_path)?;
                let _ = self.git.run_raw(&["worktree", "prune"]);
            }
        } else {
            let _ = self.git.run_raw(&["worktree", "prune"]);
        }

        if delete_branch {
            let exists = self
                .git
                .run_raw(&["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")])?
                .status_code
                == 0;
            if exists {
                let flag = if force { "-D" } else { "-d" };
                let del_out = self.git.run_raw(&["branch", flag, &branch])?;
                if del_out.status_code != 0 {
                    let err_msg = del_out.stderr.trim();
                    if !force {
                        return Err(BellhopError::Git(format!(
                            "Worktree removed, but branch '{branch}' is unmerged and was kept ({err_msg}). Re-run with `--force --delete-branch` (or `git branch -D {branch}`) to force-delete it."
                        )));
                    }
                    return Err(BellhopError::Git(format!(
                        "Failed to delete branch '{branch}': {err_msg}"
                    )));
                }
            }
        }
        Ok(())
    }

    /// List active Git worktree paths and branches (`git worktree list --porcelain -z`).
    pub fn list(&self) -> Result<Vec<(String, String)>> {
        let out = self.git.run_checked(&["worktree", "list", "--porcelain", "-z"])?;
        let mut items = Vec::new();
        let mut wt = String::new();
        let mut br = String::new();
        for tok in out.split('\0') {
            if tok.is_empty() {
                if !wt.is_empty() {
                    items.push((std::mem::take(&mut wt), std::mem::take(&mut br)));
                }
                continue;
            }
            if let Some(p) = tok.strip_prefix("worktree ") {
                wt = p.replace('\\', "/");
            } else if let Some(b) = tok.strip_prefix("branch ") {
                br = b.strip_prefix("refs/heads/").unwrap_or(b).to_string();
            }
        }
        if !wt.is_empty() {
            items.push((wt, br));
        }
        Ok(items)
    }

    /// Stage non-secret uncommitted worktree edits and create a cooldown WIP commit.
    pub fn commit_wip(&self, task_id: &str, reason: &str) -> Result<Option<String>> {
        let wt_path = self.worktree_path(task_id)?;
        let wt_git = GitRunner::new(&wt_path)?;

        // Unstage any already-staged secret or excluded paths so `git commit` never
        // leaks secrets staged by a worker before `commit_wip` runs.
        // Use `-z` NUL-delimited output so quoted non-ASCII/special paths cannot bypass filtering.
        let cached = wt_git.run_checked(&["diff", "--cached", "--name-only", "-z"])?;
        for path in cached.split('\0').filter(|l| !l.is_empty()) {
            if is_wip_excluded_path(path) {
                wt_git.run_checked(&["reset", "HEAD", "--", path])?;
            }
        }

        let unstaged = wt_git.run_checked(&["diff", "--name-only", "-z"])?;
        let untracked =
            wt_git.run_checked(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        let mut stageable = Vec::new();
        for path in unstaged
            .split('\0')
            .chain(untracked.split('\0'))
            .filter(|l| !l.is_empty())
        {
            if !is_wip_excluded_path(path) && !stageable.iter().any(|s| s == path) {
                stageable.push(path.to_string());
            }
        }
        if !stageable.is_empty() {
            let mut add_args = vec!["add", "-A", "--"];
            let refs: Vec<&str> = stageable.iter().map(String::as_str).collect();
            add_args.extend(refs);
            wt_git.run_checked(&add_args)?;
        }

        let staged_after = wt_git.run_checked(&["diff", "--cached", "--name-only", "-z"])?;
        if staged_after.split('\0').all(|l| l.is_empty()) {
            return Ok(None);
        }

        let msg = format!("wip(bellhop): {} ({})", validate_task_id(task_id)?, reason.trim());
        let null_hooks = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let hooks_cfg = format!("core.hooksPath={null_hooks}");
        wt_git.run_checked(&["-c", &hooks_cfg, "commit", "--no-verify", "-m", &msg])?;
        Ok(Some(wt_git.head_sha()?))
    }

    /// Atomically land a task worktree onto `target_branch`:
    /// backup ref -> rebase -> mandatory `verify_repo` -> 3-arg `git update-ref` CAS -> cleanup.
    pub fn land(
        &self,
        task_id: &str,
        target_branch_override: Option<&str>,
        delete_branch: bool,
        verify_opts: &VerifyOptions,
    ) -> Result<(LandReport, VerifyReport)> {
        let slug = validate_task_id(task_id)?;
        let wt_path = self.worktree_path(&slug)?;
        if !wt_path.is_dir() {
            return Err(BellhopError::Git(format!(
                "Worktree for task '{slug}' does not exist at '{}'.",
                wt_path.display()
            )));
        }

        let target_branch = match target_branch_override {
            Some(b) if !b.trim().is_empty() => b.trim().to_string(),
            _ => read_meta(&wt_path)
                .and_then(|m| m.target_branch)
                .or_else(|| self.git.current_branch().ok().flatten())
                .ok_or_else(|| {
                    BellhopError::Git("Cannot determine target branch; pass --target <branch>.".into())
                })?,
        };

        // Ensure main repo checkout is clean before landing.
        let main_dirty: Vec<String> = self
            .git
            .status_porcelain_v2_z()?
            .into_iter()
            .map(|e| e.path)
            .filter(|p| !p.starts_with(".bellhop/") && !p.starts_with(".tmp/") && !p.starts_with("target/"))
            .collect();
        if !main_dirty.is_empty() {
            return Err(BellhopError::Git(format!(
                "Main repository has uncommitted changes ({}); commit or stash before landing.",
                main_dirty.join(", ")
            )));
        }

        let _lock = self.acquire_common_dir_lock()?;

        let target_ref = format!("refs/heads/{target_branch}");
        let old_target_sha = self.git.resolve_ref(&target_ref)?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backup_ref = format!("refs/bellhop-backup/{slug}-{ts}");
        self.git
            .run_checked(&["update-ref", &backup_ref, &old_target_sha])?;

        // Rebase task branch inside task worktree onto target_ref.
        let wt_git = GitRunner::new(&wt_path)?;
        let rebase_out = wt_git.run_raw(&["rebase", &target_ref])?;
        if rebase_out.status_code != 0 {
            let _ = wt_git.run_raw(&["rebase", "--abort"]);
            return Err(BellhopError::Git(format!(
                "Rebase onto '{target_branch}' conflicted and was aborted (backup ref: {backup_ref}). {}",
                rebase_out.stderr.trim()
            )));
        }

        // Mandatory post-rebase verification gate!
        let mut post_opts = verify_opts.clone();
        post_opts.base_ref = Some(old_target_sha.clone());
        let verify_report = verify_repo(&wt_path, &post_opts)?;
        if verify_report.status == VerifyStatus::Blocked {
            return Err(BellhopError::Trust(format!(
                "Post-rebase verification BLOCKED landing for '{slug}' ({} Tier-1 block(s)); backup ref: {backup_ref}.",
                verify_report.hard_blocks.len()
            )));
        }

        let landed_sha = wt_git.head_sha()?;

        // Atomic 3-arg compare-and-swap update-ref.
        let cas_msg = format!("bellhop land {slug}");
        self.git.run_checked(&[
            "update-ref",
            "-m",
            &cas_msg,
            &target_ref,
            &landed_sha,
            &old_target_sha,
        ])?;

        // If main repo is currently on target_branch, fast-forward working tree cleanly (or rollback CAS).
        if self.git.current_branch()?.as_deref() == Some(target_branch.as_str()) {
            let reset = self.git.run_raw(&["reset", "--hard", &landed_sha])?;
            if reset.status_code != 0 {
                let _ = self.git.run_raw(&[
                    "update-ref",
                    "-m",
                    "bellhop land rollback",
                    &target_ref,
                    &old_target_sha,
                    &landed_sha,
                ]);
                return Err(BellhopError::Git(format!(
                    "Failed to advance working tree after CAS; rolled back {target_branch} to {old_target_sha}."
                )));
            }
        }

        drop(_lock);
        let remove_res = self.remove(&slug, false, delete_branch);
        let worktree_removed = remove_res.is_ok();

        Ok((
            LandReport {
                task_id: slug,
                target_branch,
                old_target_sha,
                landed_sha,
                backup_ref,
                verify_status: verify_report.status,
                worktree_removed,
            },
            verify_report,
        ))
    }

    fn acquire_common_dir_lock(&self) -> Result<File> {
        let common_raw = self.git.run_checked(&["rev-parse", "--git-common-dir"])?;
        let common_path = PathBuf::from(common_raw.trim());
        let resolved = if common_path.is_absolute() {
            common_path
        } else {
            self.git.repo_root().join(common_path)
        };
        std::fs::create_dir_all(&resolved)?;
        let lock_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(resolved.join("bellhop-worktree.lock"))?;
        lock_file.lock()?;
        Ok(lock_file)
    }
}

fn resolve_worktree_base(repo_root: &Path, cfg: &ProjectConfig) -> Result<PathBuf> {
    if let Some(env_root) = std::env::var_os("BELLHOP_WORKTREE_ROOT")
        && !env_root.is_empty()
    {
        return Ok(PathBuf::from(env_root));
    }

    let configured = cfg.worktree_root.trim();
    if configured != ".bellhop/worktrees" && !configured.is_empty() {
        let p = PathBuf::from(configured);
        return Ok(if p.is_absolute() { p } else { repo_root.join(p) });
    }

    // On Windows, prefer a short `%USERPROFILE%\.bellhop-wt\<repo-hash-8>` root
    // (avoiding `%LOCALAPPDATA%`, which MSIX desktop apps silently virtualize).
    #[cfg(windows)]
    if let Some(user_profile) = std::env::var_os("USERPROFILE")
        && !user_profile.is_empty()
    {
        let mut hasher = Sha256::new();
        hasher.update(repo_root.to_string_lossy().as_bytes());
        let digest = hasher.finalize();
        let short_repo = format!(
            "{:02x}{:02x}{:02x}{:02x}",
            digest[0], digest[1], digest[2], digest[3]
        );
        let candidate = PathBuf::from(user_profile)
            .join(".bellhop-wt")
            .join(short_repo);
        if candidate.to_string_lossy().len() < repo_root.join(".bellhop/worktrees").to_string_lossy().len() {
            return Ok(candidate);
        }
    }

    Ok(repo_root.join(".bellhop").join("worktrees"))
}

fn is_wip_excluded_path(p: &str) -> bool {
    let lower = p.replace('\\', "/").to_ascii_lowercase();
    lower.starts_with(".bellhop/")
        || lower.starts_with(".tmp/")
        || lower.ends_with(".env")
        || lower.contains("/.env")
        || lower.starts_with(".env/")
        || crate::hooks::policy::is_secret_path(p)
}

/// Read `<worktree>/.bellhop/meta.json` if present and valid.
pub fn read_worktree_meta(wt_path: &Path) -> Option<WorktreeMeta> {
    let text = std::fs::read_to_string(wt_path.join(".bellhop").join("meta.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Record the last delegating provider, model, and canonical `author_family` in
/// `<worktree>/.bellhop/meta.json` (no-op if `meta.json` does not exist).
pub fn record_worktree_author(
    wt_path: &Path,
    provider: &str,
    model: &str,
    author_family: &str,
) -> Result<()> {
    let meta_path = wt_path.join(".bellhop").join("meta.json");
    let Some(mut meta) = read_worktree_meta(wt_path) else {
        return Ok(());
    };
    meta.last_provider = (!provider.trim().is_empty()).then(|| provider.trim().to_string());
    meta.last_model = (!model.trim().is_empty()).then(|| model.trim().to_string());
    let trimmed_family = author_family.trim();
    meta.author_family = (!trimmed_family.is_empty()).then(|| trimmed_family.to_string());
    if !trimmed_family.is_empty()
        && !meta
            .contributing_families
            .iter()
            .any(|f| f == trimmed_family)
    {
        meta.contributing_families.push(trimmed_family.to_string());
    }
    std::fs::write(&meta_path, serde_json::to_string_pretty(&meta).unwrap())?;
    Ok(())
}

fn read_meta(wt_path: &Path) -> Option<WorktreeMeta> {
    read_worktree_meta(wt_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trust::ApprovalStore;
    use tempfile::TempDir;

    fn setup_repo() -> (TempDir, TempDir, GitRunner) {
        let dir = TempDir::new().unwrap();
        let wt_root = TempDir::new().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let git_init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(git_init.status.success());

        let git = GitRunner::new(&root).unwrap();
        git.run_checked(&["config", "user.name", "Bellhop WT Test"]).unwrap();
        git.run_checked(&["config", "user.email", "bellhop-wt-test.invalid"])
            .unwrap();
        std::fs::write(root.join("lib.txt"), "v1\n").unwrap();
        std::fs::write(
            root.join(".bellhop.toml"),
            "schema_version = 1\ntest_command = \"git --version\"\n",
        )
        .unwrap();
        std::fs::write(root.join(".gitignore"), ".bellhop/\n").unwrap();
        git.run_checked(&["add", "."]).unwrap();
        git.run_checked(&["commit", "-m", "initial"]).unwrap();
        (dir, wt_root, git)
    }

    #[test]
    fn validates_task_id_and_worktree_lifecycle_and_atomic_land() {
        assert!(validate_task_id("../evil").is_err());
        assert!(validate_task_id("Task_01").is_ok());

        let (dir, wt_root, git) = setup_repo();
        let approvals_dir = TempDir::new().unwrap();
        let approvals = approvals_dir.path().join("approvals.toml");

        let mgr = WorktreeManager {
            git: git.clone(),
            branch_prefix: "bellhop/".into(),
            worktree_base: wt_root.path().to_path_buf(),
        };

        let info = mgr.create("T01", None).unwrap();
        assert!(info.path.is_dir());
        assert_eq!(info.branch, "bellhop/t01");
        assert!(mgr.list().unwrap().len() >= 2);

        // Approve `git --version` for the worktree path (and repo root).
        let store = ApprovalStore::at_path(&approvals);
        store.approve(&info.path, "git --version").unwrap();
        store.approve(dir.path(), "git --version").unwrap();

        // Commit a valid change in the worktree and advance main cleanly to test rebase + CAS land.
        std::fs::write(info.path.join("feature.txt"), "hello\n").unwrap();
        let wt_git = GitRunner::new(&info.path).unwrap();
        wt_git.run_checked(&["add", "feature.txt"]).unwrap();
        wt_git.run_checked(&["commit", "-m", "add feature"]).unwrap();

        std::fs::write(dir.path().join("other.txt"), "main moved\n").unwrap();
        git.run_checked(&["add", "other.txt"]).unwrap();
        git.run_checked(&["commit", "-m", "advance main"]).unwrap();

        let opts = VerifyOptions {
            approvals_path: Some(approvals),
            ..VerifyOptions::default()
        };
        let (landed, vrep) = mgr.land("T01", Some("main"), true, &opts).unwrap();
        assert_eq!(vrep.status, VerifyStatus::Passed);
        assert_eq!(landed.target_branch, "main");
        assert!(landed.worktree_removed);
        assert!(dir.path().join("feature.txt").is_file());
        assert!(dir.path().join("other.txt").is_file());
    }

    #[test]
    fn remove_unmerged_branch_suggests_force_and_force_deletes() {
        let (_dir, wt_root, git) = setup_repo();
        let mgr = WorktreeManager {
            git: git.clone(),
            branch_prefix: "bellhop/".into(),
            worktree_base: wt_root.path().to_path_buf(),
        };

        let info = mgr.create("T02", None).unwrap();
        std::fs::write(info.path.join("unmerged.txt"), "draft\n").unwrap();
        let wt_git = GitRunner::new(&info.path).unwrap();
        wt_git.run_checked(&["add", "unmerged.txt"]).unwrap();
        wt_git.run_checked(&["commit", "-m", "unmerged draft"]).unwrap();

        let err = mgr.remove("T02", false, true).unwrap_err().to_string();
        assert!(err.contains("--force --delete-branch"), "got: {err}");

        mgr.remove("T02", true, true).unwrap();
        let exists = git
            .run_raw(&["show-ref", "--verify", "--quiet", "refs/heads/bellhop/t02"])
            .unwrap()
            .status_code
            == 0;
        assert!(!exists);
    }

    #[test]
    fn meta_author_roundtrip_legacy_compat_and_commit_wip_skips_secrets() {
        let (_dir, wt_root, git) = setup_repo();
        let mgr = WorktreeManager {
            git,
            branch_prefix: "bellhop/".into(),
            worktree_base: wt_root.path().to_path_buf(),
        };

        let info = mgr.create("T03", None).unwrap();

        // 1. Legacy meta.json without author fields deserializes cleanly.
        let legacy_json = serde_json::json!({
            "task_id": "t03",
            "branch": "bellhop/t03",
            "base_sha": info.base_sha,
            "target_branch": "main",
            "worktree_path": info.path,
        });
        std::fs::write(
            info.path.join(".bellhop").join("meta.json"),
            serde_json::to_string_pretty(&legacy_json).unwrap(),
        )
        .unwrap();
        let loaded = read_worktree_meta(&info.path).unwrap();
        assert_eq!(loaded.author_family, None);

        // 2. record_worktree_author + read_worktree_meta round-trip & contributing_families.
        record_worktree_author(&info.path, "codex", "gpt-6-astra", "openai").unwrap();
        record_worktree_author(&info.path, "agy", "gemini-4-hydrogen", "google").unwrap();
        let updated = read_worktree_meta(&info.path).unwrap();
        assert_eq!(updated.last_provider.as_deref(), Some("agy"));
        assert_eq!(updated.last_model.as_deref(), Some("gemini-4-hydrogen"));
        assert_eq!(updated.author_family.as_deref(), Some("google"));
        assert_eq!(
            updated.contributing_families,
            vec!["openai".to_string(), "google".to_string()]
        );

        // 3. commit_wip commits normal edits while skipping .env.local, prod.env, .env/token.txt,
        //    and even unstages a pre-staged .env.local from the index.
        std::fs::write(info.path.join("work.txt"), "checkpoint me\n").unwrap();
        std::fs::write(info.path.join(".env.local"), "SECRET=123\n").unwrap();
        std::fs::write(info.path.join("prod.env"), "SECRET=456\n").unwrap();
        std::fs::create_dir_all(info.path.join(".env")).unwrap();
        std::fs::write(info.path.join(".env").join("token.txt"), "TOKEN=789\n").unwrap();

        let wt_git = GitRunner::new(&info.path).unwrap();
        wt_git.run_checked(&["add", "-f", ".env.local"]).unwrap();

        let sha = mgr.commit_wip("T03", "delegate codex checkpoint").unwrap();
        assert!(sha.is_some());

        let committed_files = wt_git.run_checked(&["show", "--name-only", "--format="]).unwrap();
        assert!(committed_files.contains("work.txt"));
        assert!(!committed_files.contains(".env.local"));
        assert!(!committed_files.contains("prod.env"));
        assert!(!committed_files.contains(".env/token.txt"));

        // 4. Staged deletions (git rm) checkpoint cleanly without pathspec errors,
        //    even when a failing pre-commit hook exists in .git/hooks/.
        let hooks_dir = _dir.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::write(hooks_dir.join("pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();
        wt_git.run_checked(&["rm", "lib.txt"]).unwrap();
        let del_sha = mgr.commit_wip("T03", "staged deletion checkpoint").unwrap();
        assert!(del_sha.is_some());
    }
}
