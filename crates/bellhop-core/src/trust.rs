//! Workspace Trust (`~/.config/bellhop-ai/approvals.toml`) with SHA-256 command
//! fingerprinting, file locking, and atomic replacement.
//!
//! Prevents untrusted repo `.bellhop.toml` RCE when switching branches or pulling changes.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::{BellhopError, Result};

/// Current `approvals.toml` schema version.
pub const APPROVALS_SCHEMA_VERSION: u32 = 1;

/// Single approved `(canonical_repo, command)` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub repo: String,
    pub command: String,
    pub sha256: String,
    pub approved_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ApprovalsFile {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    #[serde(default, rename = "approval")]
    approvals: Vec<ApprovalRecord>,
}

fn default_schema_version() -> u32 {
    APPROVALS_SCHEMA_VERSION
}

impl Default for ApprovalsFile {
    fn default() -> Self {
        Self {
            schema_version: APPROVALS_SCHEMA_VERSION,
            approvals: Vec::new(),
        }
    }
}

/// Outcome of a trust check for a `(repo, command)` pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustCheck {
    pub approved: bool,
    pub repo: String,
    pub command: String,
    pub sha256: String,
    pub store_path: PathBuf,
}

/// Manages `~/.config/bellhop-ai/approvals.toml`.
#[derive(Debug, Clone)]
pub struct ApprovalStore {
    path: PathBuf,
}

impl ApprovalStore {
    /// Open or target the default approvals store (`~/.config/bellhop-ai/approvals.toml`),
    /// respecting `BELLHOP_APPROVALS_PATH` and `XDG_CONFIG_HOME` overrides.
    pub fn default_store() -> Result<Self> {
        Ok(Self {
            path: default_approvals_path()?,
        })
    }

    /// Open or target an explicit approvals file path.
    pub fn at_path(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    /// Path to `approvals.toml`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Check whether `(repo_root, command)` has a matching SHA-256 approval.
    pub fn check(&self, repo_root: &Path, command: &str) -> Result<TrustCheck> {
        let (repo, cmd, digest) = fingerprint(repo_root, command)?;
        let data = self.read_locked()?;
        let approved = data.approvals.iter().any(|rec| rec.sha256 == digest);
        Ok(TrustCheck {
            approved,
            repo,
            command: cmd,
            sha256: digest,
            store_path: self.path.clone(),
        })
    }

    /// Ensure `(repo_root, command)` is approved, failing closed if missing.
    pub fn require_approved(&self, repo_root: &Path, command: &str) -> Result<TrustCheck> {
        let status = self.check(repo_root, command)?;
        if !status.approved {
            return Err(BellhopError::Trust(format!(
                "Untrusted command for repo '{}': `{}`. Approve it first with: bellhop-ai trust approve --repo \"{}\" \"{}\"",
                status.repo, status.command, status.repo, status.command
            )));
        }
        Ok(status)
    }

    /// Record approval for `(repo_root, command)` under an exclusive file lock.
    pub fn approve(&self, repo_root: &Path, command: &str) -> Result<ApprovalRecord> {
        let (repo, cmd, digest) = fingerprint(repo_root, command)?;
        let record = ApprovalRecord {
            repo,
            command: cmd,
            sha256: digest.clone(),
            approved_at: utc_timestamp_now(),
        };

        self.with_write_lock(|data| {
            data.approvals.retain(|r| r.sha256 != digest);
            data.approvals.push(record.clone());
            Ok(())
        })?;

        Ok(record)
    }

    /// Revoke approvals for `repo_root` (optionally filtered to a single `command`).
    pub fn revoke(&self, repo_root: &Path, command: Option<&str>) -> Result<usize> {
        let repo_str = canonical_repo_key(repo_root)?;
        let target_digest = match command {
            Some(cmd) => Some(fingerprint(repo_root, cmd)?.2),
            None => None,
        };

        let mut removed = 0usize;
        self.with_write_lock(|data| {
            let before = data.approvals.len();
            data.approvals.retain(|rec| match &target_digest {
                Some(digest) => rec.sha256 != *digest,
                None => rec.repo != repo_str,
            });
            removed = before.saturating_sub(data.approvals.len());
            Ok(())
        })?;

        Ok(removed)
    }

    /// List all stored approval records.
    pub fn list(&self) -> Result<Vec<ApprovalRecord>> {
        Ok(self.read_locked()?.approvals)
    }

    fn read_locked(&self) -> Result<ApprovalsFile> {
        if !self.path.is_file() {
            return Ok(ApprovalsFile::default());
        }
        let lock_file = self.open_lock_file()?;
        lock_file.lock_shared()?;
        let mut file = File::open(&self.path)?;
        let mut buf = String::new();
        file.read_to_string(&mut buf)?;
        parse_approvals_toml(&buf)
    }

    fn with_write_lock<F>(&self, mutate: F) -> Result<()>
    where
        F: FnOnce(&mut ApprovalsFile) -> Result<()>,
    {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut lock_file = self.open_lock_file()?;
        lock_file.lock()?;

        let mut data = if self.path.is_file() {
            let text = std::fs::read_to_string(&self.path)?;
            parse_approvals_toml(&text)?
        } else {
            ApprovalsFile::default()
        };

        mutate(&mut data)?;

        let serialized = toml::to_string_pretty(&data).map_err(|e| {
            BellhopError::Trust(format!("Failed to serialize approvals.toml: {e}"))
        })?;

        let parent = self
            .path
            .parent()
            .ok_or_else(|| BellhopError::Trust("approvals.toml has no parent directory".into()))?;
        let mut tmp = NamedTempFile::new_in(parent)?;
        tmp.write_all(serialized.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path).map_err(|e| {
            BellhopError::Trust(format!(
                "Failed to persist '{}': {}",
                self.path.display(),
                e.error
            ))
        })?;

        lock_file.seek(SeekFrom::Start(0))?;
        let _ = lock_file.set_len(0);
        let _ = writeln!(lock_file, "pid={}", std::process::id());
        Ok(())
    }

    fn open_lock_file(&self) -> Result<File> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let lock_path = self.path.with_extension("toml.lock");
        OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(lock_path)
            .map_err(BellhopError::from)
    }
}

/// Resolve `~/.config/bellhop-ai/approvals.toml`.
pub fn default_approvals_path() -> Result<PathBuf> {
    if let Some(explicit) = std::env::var_os("BELLHOP_APPROVALS_PATH")
        && !explicit.is_empty()
    {
        return Ok(PathBuf::from(explicit));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg).join("bellhop-ai").join("approvals.toml"));
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            BellhopError::Trust("Cannot determine home directory (HOME/USERPROFILE unset)".into())
        })?;
    Ok(PathBuf::from(home)
        .join(".config")
        .join("bellhop-ai")
        .join("approvals.toml"))
}

/// Compute canonical repository key and SHA-256 hex digest of `(canonical_repo, command)`.
pub fn fingerprint(repo_root: &Path, command: &str) -> Result<(String, String, String)> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err(BellhopError::Trust("Cannot trust an empty command.".into()));
    }
    let repo_key = canonical_repo_key(repo_root)?;
    let mut hasher = Sha256::new();
    hasher.update(repo_key.as_bytes());
    hasher.update(b"\0");
    hasher.update(trimmed.as_bytes());
    let digest = encode_hex(&hasher.finalize());
    Ok((repo_key, trimmed.to_string(), digest))
}

fn canonical_repo_key(repo_root: &Path) -> Result<String> {
    let canonical = dunce::canonicalize(repo_root).map_err(|e| {
        BellhopError::Trust(format!(
            "Cannot canonicalize repo path '{}': {e}",
            repo_root.display()
        ))
    })?;
    Ok(canonical.to_string_lossy().replace('\\', "/"))
}

fn parse_approvals_toml(text: &str) -> Result<ApprovalsFile> {
    if text.trim().is_empty() {
        return Ok(ApprovalsFile::default());
    }
    let parsed: ApprovalsFile = toml::from_str(text)
        .map_err(|e| BellhopError::Trust(format!("Invalid approvals.toml: {e}")))?;
    if parsed.schema_version != APPROVALS_SCHEMA_VERSION {
        return Err(BellhopError::Trust(format!(
            "Unsupported approvals.toml schema_version={} (expected {APPROVALS_SCHEMA_VERSION})",
            parsed.schema_version
        )));
    }
    Ok(parsed)
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn utc_timestamp_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Civil date from Unix epoch days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn approve_check_and_mutation_invalidation() {
        let store_dir = TempDir::new().unwrap();
        let repo_dir = TempDir::new().unwrap();
        let store = ApprovalStore::at_path(store_dir.path().join("approvals.toml"));

        let initial = store.check(repo_dir.path(), "cargo test").unwrap();
        assert!(!initial.approved);
        assert!(store
            .require_approved(repo_dir.path(), "cargo test")
            .is_err());

        let rec = store.approve(repo_dir.path(), "cargo test").unwrap();
        assert_eq!(rec.sha256.len(), 64);

        assert!(store.check(repo_dir.path(), "cargo test").unwrap().approved);
        assert!(store
            .require_approved(repo_dir.path(), "cargo test")
            .is_ok());

        // Mutating the command (e.g. after git pull changing .bellhop.toml) invalidates trust.
        assert!(!store
            .check(repo_dir.path(), "cargo test; malicious")
            .unwrap()
            .approved);
    }

    #[test]
    fn revoke_and_list_approvals() {
        let store_dir = TempDir::new().unwrap();
        let repo_a = TempDir::new().unwrap();
        let repo_b = TempDir::new().unwrap();
        let store = ApprovalStore::at_path(store_dir.path().join("approvals.toml"));

        store.approve(repo_a.path(), "cargo test").unwrap();
        store.approve(repo_a.path(), "cargo clippy").unwrap();
        store.approve(repo_b.path(), "pytest").unwrap();
        assert_eq!(store.list().unwrap().len(), 3);

        let removed_one = store.revoke(repo_a.path(), Some("cargo test")).unwrap();
        assert_eq!(removed_one, 1);
        assert!(!store.check(repo_a.path(), "cargo test").unwrap().approved);
        assert!(store.check(repo_a.path(), "cargo clippy").unwrap().approved);

        let removed_repo = store.revoke(repo_a.path(), None).unwrap();
        assert_eq!(removed_repo, 1);
        assert_eq!(store.list().unwrap().len(), 1);
    }
}
