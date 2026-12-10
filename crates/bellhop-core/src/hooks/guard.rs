//! Recursion locks, dirty-diff hashing, and bounded `Stop` loop guards for native hooks.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::git::{GitRunner, StatusKind};
use crate::Result;

/// Marker file created inside delegated worker worktrees to block recursive hook firing.
pub const WORKER_LOCK_REL: &str = ".bellhop/worker.lock";

/// Disk-backed `Stop` loop guard state relative to repository root.
pub const STOP_GUARD_REL: &str = ".bellhop/stop_guard.json";

/// Maximum consecutive `Stop` blocks permitted per `(session_id, diff_hash)`.
pub const MAX_STOP_BLOCKS: u32 = 2;

#[derive(Debug, Serialize, Deserialize)]
struct WorkerLockPayload {
    pid: u32,
    provider: String,
    depth: u32,
}

/// RAII guard that creates `<workdir>/.bellhop/worker.lock` for the duration of a worker run.
#[derive(Debug)]
pub struct WorkerLockGuard {
    path: PathBuf,
}

impl WorkerLockGuard {
    /// Acquire `.bellhop/worker.lock` inside `workdir`.
    pub fn acquire(workdir: &Path, provider: &str) -> Result<Self> {
        let lock_path = workdir.join(WORKER_LOCK_REL);
        if let Some(parent) = lock_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let payload = WorkerLockPayload {
            pid: std::process::id(),
            provider: provider.to_string(),
            depth: 1,
        };
        let json = serde_json::to_string_pretty(&payload)
            .unwrap_or_else(|_| format!("{{\"pid\":{},\"depth\":1}}", std::process::id()));
        std::fs::write(&lock_path, json)?;
        Ok(Self { path: lock_path })
    }

    /// Path to the lock file on disk.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkerLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Return `true` when executing inside a delegated Bellhop worker worktree or nested depth.
pub fn is_delegated_worker(repo_root: &Path) -> bool {
    if repo_root.join(WORKER_LOCK_REL).is_file() {
        return true;
    }
    std::env::var("BELLHOP_DEPTH")
        .ok()
        .is_some_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

/// Per-session consecutive `Stop` block counter keyed by dirty-diff hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopSessionEntry {
    pub diff_hash: String,
    pub consecutive_blocks: u32,
}

/// Disk-backed `Stop` loop guard persisted at `.bellhop/stop_guard.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopGuardState {
    #[serde(default)]
    pub sessions: BTreeMap<String, StopSessionEntry>,
}

impl StopGuardState {
    /// Load `.bellhop/stop_guard.json`, falling back to empty state if missing or malformed.
    pub fn load(repo_root: &Path) -> Result<Self> {
        let path = repo_root.join(STOP_GUARD_REL);
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(&path)?;
        Ok(serde_json::from_str(&raw).unwrap_or_default())
    }

    /// Persist `.bellhop/stop_guard.json`.
    pub fn save(&self, repo_root: &Path) -> Result<()> {
        let path = repo_root.join(STOP_GUARD_REL);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string());
        std::fs::write(&path, json)?;
        Ok(())
    }

    /// Return `true` when `session_id` has already been blocked `>= MAX_STOP_BLOCKS` times
    /// for the exact same `diff_hash`.
    pub fn should_allow_due_to_cap(&self, session_id: &str, diff_hash: &str) -> bool {
        self.sessions
            .get(session_id)
            .is_some_and(|entry| entry.diff_hash == diff_hash && entry.consecutive_blocks >= MAX_STOP_BLOCKS)
    }

    /// Record a `Stop` block for `(session_id, diff_hash)` and return the new block count.
    pub fn record_block(&mut self, session_id: &str, diff_hash: &str) -> u32 {
        match self.sessions.get_mut(session_id) {
            Some(entry) if entry.diff_hash == diff_hash => {
                entry.consecutive_blocks = entry.consecutive_blocks.saturating_add(1);
                entry.consecutive_blocks
            }
            _ => {
                self.sessions.insert(
                    session_id.to_string(),
                    StopSessionEntry {
                        diff_hash: diff_hash.to_string(),
                        consecutive_blocks: 1,
                    },
                );
                1
            }
        }
    }

    /// Clear any recorded block counter for `session_id`.
    pub fn clear_session(&mut self, session_id: &str) -> bool {
        self.sessions.remove(session_id).is_some()
    }
}

/// Return `true` for ephemeral Bellhop/build/cache paths ignored by dirty-diff checks.
pub fn is_scratch_rel_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    let trimmed = norm.trim_matches('/');
    trimmed == ".bellhop"
        || trimmed.starts_with(".bellhop/")
        || trimmed == ".tmp"
        || trimmed.starts_with(".tmp/")
        || trimmed == ".pytest_cache"
        || trimmed.starts_with(".pytest_cache/")
        || trimmed == "__pycache__"
        || trimmed.starts_with("__pycache__/")
        || trimmed.contains("/__pycache__/")
        || trimmed == "target"
        || trimmed.starts_with("target/")
}

/// Compute a deterministic SHA-256 hash of non-scratch dirty changes, or `None` if clean.
pub fn compute_dirty_diff_hash(git: &GitRunner) -> Result<Option<String>> {
    let mut entries: Vec<_> = git
        .status_porcelain_v2_z()?
        .into_iter()
        .filter(|e| !is_scratch_rel_path(&e.path))
        .collect();

    if entries.is_empty() {
        return Ok(None);
    }

    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hasher = Sha256::new();
    for entry in &entries {
        hasher.update(entry.path.as_bytes());
        hasher.update(b"\0");
        let tag = match &entry.kind {
            StatusKind::Tracked { xy } => format!("T:{xy}"),
            StatusKind::Renamed { xy, orig_path } => format!("R:{xy}:{orig_path}"),
            StatusKind::Unmerged { xy } => format!("U:{xy}"),
            StatusKind::Untracked => "?".to_string(),
            StatusKind::Ignored => "!".to_string(),
        };
        hasher.update(tag.as_bytes());
        hasher.update(b"\n");
    }

    let diff_out = match git.run_raw(&["diff", "HEAD"]) {
        Ok(out) if out.status_code == 0 => out.stdout,
        _ => git.run_raw(&["diff"]).map(|o| o.stdout).unwrap_or_default(),
    };
    hasher.update(b"---DIFF---\n");
    hasher.update(&diff_out);

    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    Ok(Some(hex))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn init_repo() -> (TempDir, GitRunner) {
        let dir = TempDir::new().unwrap();
        let runner = GitRunner::discover(dir.path()).ok();
        assert!(runner.is_none());
        let g = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(g.success());
        let runner = GitRunner::new(dir.path()).unwrap();
        runner.run_checked(&["config", "user.name", "Bellhop Test"]).unwrap();
        runner
            .run_checked(&["config", "user.email", "bellhop-test.invalid"])
            .unwrap();
        std::fs::write(dir.path().join("lib.rs"), "pub fn ok() -> i32 { 1 }\n").unwrap();
        runner.run_checked(&["add", "lib.rs"]).unwrap();
        runner.run_checked(&["commit", "-m", "init"]).unwrap();
        (dir, runner)
    }

    #[test]
    fn worker_lock_guard_creates_and_removes_marker() {
        let dir = TempDir::new().unwrap();
        assert!(!is_delegated_worker(dir.path()));
        {
            let guard = WorkerLockGuard::acquire(dir.path(), "codex").unwrap();
            assert!(guard.path().is_file());
            assert!(is_delegated_worker(dir.path()));
        }
        assert!(!dir.path().join(WORKER_LOCK_REL).exists());
    }

    #[test]
    fn stop_guard_caps_consecutive_blocks_per_diff_hash_and_resets_on_change() {
        let dir = TempDir::new().unwrap();
        let mut state = StopGuardState::load(dir.path()).unwrap();
        assert!(!state.should_allow_due_to_cap("s1", "hash_a"));

        assert_eq!(state.record_block("s1", "hash_a"), 1);
        assert!(!state.should_allow_due_to_cap("s1", "hash_a"));

        assert_eq!(state.record_block("s1", "hash_a"), 2);
        assert!(state.should_allow_due_to_cap("s1", "hash_a"));

        // New diff hash resets the counter back to 1.
        assert_eq!(state.record_block("s1", "hash_b"), 1);
        assert!(!state.should_allow_due_to_cap("s1", "hash_b"));

        state.save(dir.path()).unwrap();
        let reloaded = StopGuardState::load(dir.path()).unwrap();
        assert_eq!(reloaded, state);

        assert!(state.clear_session("s1"));
        assert!(!state.should_allow_due_to_cap("s1", "hash_b"));
    }

    #[test]
    fn dirty_diff_hash_ignores_scratch_and_tracks_real_edits() {
        let (dir, git) = init_repo();
        assert_eq!(compute_dirty_diff_hash(&git).unwrap(), None);

        std::fs::create_dir_all(dir.path().join(".bellhop")).unwrap();
        std::fs::write(dir.path().join(".bellhop/HANDOFF.md"), "scratch").unwrap();
        assert_eq!(compute_dirty_diff_hash(&git).unwrap(), None);

        std::fs::write(dir.path().join("lib.rs"), "pub fn ok() -> i32 { 2 }\n").unwrap();
        let h1 = compute_dirty_diff_hash(&git).unwrap().unwrap();
        std::fs::write(dir.path().join("lib.rs"), "pub fn ok() -> i32 { 3 }\n").unwrap();
        let h2 = compute_dirty_diff_hash(&git).unwrap().unwrap();
        assert_ne!(h1, h2);
    }
}
