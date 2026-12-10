//! Per-project managed-copy Loadout Manager (`~/.bellhop/library/{skills,specs,mcps}/`).
//!
//! Packages are SHA-256 verified, Unicode-smuggling scanned, materialized as real managed
//! copies (never Windows symlinks), tracked in `.bellhop/loadout.lock`, and hidden from
//! upstream PRs via `.git/info/exclude` when inside a Git repository.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::git::GitRunner;
use crate::unicode::scan_text;
use crate::{BellhopError, Result};

const LOCK_SCHEMA_VERSION: u32 = 1;
const EXCLUDE_MARKER: &str = "# bellhop-managed-loadout";

/// Package category managed in `~/.bellhop/library/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoadoutKind {
    Skills,
    Specs,
    Mcps,
}

impl LoadoutKind {
    pub fn as_dir_name(self) -> &'static str {
        match self {
            Self::Skills => "skills",
            Self::Specs => "specs",
            Self::Mcps => "mcps",
        }
    }

    pub fn target_subdir(self, id: &str) -> String {
        match self {
            Self::Skills => format!(".agents/skills/{id}"),
            Self::Specs => format!(".bellhop/specs/{id}"),
            Self::Mcps => format!(".bellhop/mcps/{id}"),
        }
    }
}

/// Single enabled package record inside `<repo>/.bellhop/loadout.lock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadoutLockEntry {
    pub id: String,
    pub kind: LoadoutKind,
    pub sha256: String,
    pub target_dir: String,
    pub files: Vec<String>,
}

/// Repo-local lockfile tracking managed loadout copies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadoutLock {
    pub schema_version: u32,
    #[serde(default)]
    pub entries: Vec<LoadoutLockEntry>,
}

impl Default for LoadoutLock {
    fn default() -> Self {
        Self {
            schema_version: LOCK_SCHEMA_VERSION,
            entries: Vec::new(),
        }
    }
}

/// Package stored in the central user library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LibraryPackage {
    pub id: String,
    pub kind: LoadoutKind,
    pub sha256: String,
    pub file_count: usize,
    pub total_bytes: usize,
    pub enabled: bool,
}

/// Status of a single enabled loadout entry in a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadoutStatusEntry {
    pub id: String,
    pub kind: LoadoutKind,
    pub locked_sha256: String,
    pub current_sha256: Option<String>,
    pub library_sha256: Option<String>,
    pub drifted: bool,
    pub update_available: bool,
    pub est_tokens: usize,
}

/// Aggregate loadout health, drift, conflict, and token-budget report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadoutStatusReport {
    pub repo_root: PathBuf,
    pub library_root: PathBuf,
    pub entries: Vec<LoadoutStatusEntry>,
    pub total_est_tokens: usize,
    pub conflicts: Vec<String>,
}

/// Resolve `~/.bellhop/library` (or `BELLHOP_LIBRARY_DIR` when overridden).
pub fn default_library_root() -> Result<PathBuf> {
    if let Some(explicit) = std::env::var_os("BELLHOP_LIBRARY_DIR")
        && !explicit.is_empty()
    {
        return Ok(PathBuf::from(explicit));
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            BellhopError::Config("Cannot determine home directory (HOME/USERPROFILE unset)".into())
        })?;
    Ok(PathBuf::from(home).join(".bellhop").join("library"))
}

/// Validate package identifier (`[a-zA-Z0-9_-]{1,64}`).
pub fn validate_package_id(id: &str) -> Result<()> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(BellhopError::Config(format!(
            "Invalid loadout package id '{id}' (use 1-64 ASCII letters, digits, '-' or '_')."
        )));
    }
    Ok(())
}

/// Import a file or directory into `<library_root>/<kind>/<id>/` after Unicode-smuggling scan.
pub fn add_to_library(
    library_root: &Path,
    kind: LoadoutKind,
    id: &str,
    source_path: &Path,
) -> Result<LibraryPackage> {
    validate_package_id(id)?;
    if !source_path.exists() {
        return Err(BellhopError::Config(format!(
            "Loadout source '{}' does not exist.",
            source_path.display()
        )));
    }

    let files = collect_source_files(source_path)?;
    if files.is_empty() {
        return Err(BellhopError::Config(format!(
            "Loadout source '{}' contains no regular files.",
            source_path.display()
        )));
    }
    scan_files_for_hard_unicode(&files)?;

    let (sha256, total_bytes) = hash_collected_files(&files);
    let dest_dir = library_root.join(kind.as_dir_name()).join(id);
    if dest_dir.exists() {
        std::fs::remove_dir_all(&dest_dir)?;
    }
    write_collected_files(&dest_dir, &files)?;

    Ok(LibraryPackage {
        id: id.to_string(),
        kind,
        sha256,
        file_count: files.len(),
        total_bytes,
        enabled: false,
    })
}

/// List all packages in `library_root`, marking which are enabled in `repo_root`.
pub fn list_library(repo_root: Option<&Path>, library_root: &Path) -> Result<Vec<LibraryPackage>> {
    let lock = match repo_root {
        Some(r) => load_lock(r)?,
        None => LoadoutLock::default(),
    };
    let mut packages = Vec::new();
    for kind in [LoadoutKind::Skills, LoadoutKind::Specs, LoadoutKind::Mcps] {
        let kind_dir = library_root.join(kind.as_dir_name());
        let Ok(entries) = std::fs::read_dir(&kind_dir) else {
            continue;
        };
        let mut dirs: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let ft = e.file_type().ok()?;
                if !ft.is_dir() || ft.is_symlink() {
                    return None;
                }
                Some((e.file_name().to_string_lossy().into_owned(), e.path()))
            })
            .collect();
        dirs.sort_by(|a, b| a.0.cmp(&b.0));

        for (id, pkg_dir) in dirs {
            if validate_package_id(&id).is_err() {
                continue;
            }
            let files = collect_source_files(&pkg_dir)?;
            let (sha256, total_bytes) = hash_collected_files(&files);
            let enabled = lock
                .entries
                .iter()
                .any(|e| e.kind == kind && e.id == id);
            packages.push(LibraryPackage {
                id,
                kind,
                sha256,
                file_count: files.len(),
                total_bytes,
                enabled,
            });
        }
    }
    Ok(packages)
}

/// Materialize a managed copy of `<library_root>/<kind>/<id>/` into `repo_root` and update
/// `.bellhop/loadout.lock` + `.git/info/exclude` (when inside a Git repository).
pub fn enable_package(
    repo_root: &Path,
    library_root: &Path,
    kind: LoadoutKind,
    id: &str,
) -> Result<LoadoutLockEntry> {
    validate_package_id(id)?;
    let pkg_dir = library_root.join(kind.as_dir_name()).join(id);
    if !pkg_dir.is_dir() {
        return Err(BellhopError::Config(format!(
            "Package '{id}' ({}) not found in library '{}'.",
            kind.as_dir_name(),
            library_root.display()
        )));
    }

    let files = collect_source_files(&pkg_dir)?;
    if files.is_empty() {
        return Err(BellhopError::Config(format!(
            "Library package '{id}' contains no files."
        )));
    }
    scan_files_for_hard_unicode(&files)?;

    let (sha256, _) = hash_collected_files(&files);
    let target_dir = kind.target_subdir(id);
    let dest_root = repo_root.join(&target_dir);

    let mut lock = load_lock(repo_root)?;
    let already_managed = lock
        .entries
        .iter()
        .any(|e| e.kind == kind && e.id == id);
    if dest_root.exists() && !already_managed {
        return Err(BellhopError::Config(format!(
            "Target directory '{}' already exists and is not managed by Bellhop loadout.",
            target_dir
        )));
    }
    if already_managed
        && dest_root.exists()
        && let Some(prev) = lock.entries.iter().find(|e| e.kind == kind && e.id == id)
    {
        remove_managed_files(&dest_root, &prev.files)?;
    }

    write_collected_files(&dest_root, &files)?;

    let entry = LoadoutLockEntry {
        id: id.to_string(),
        kind,
        sha256,
        target_dir: target_dir.clone(),
        files: files.into_keys().collect(),
    };
    lock.entries.retain(|e| !(e.kind == kind && e.id == id));
    lock.entries.push(entry.clone());
    lock.entries.sort_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    save_lock(repo_root, &lock)?;

    let _ = sync_git_exclude(repo_root, &target_dir, true);
    Ok(entry)
}

/// Remove only Bellhop-managed files for `(kind, id)` from `repo_root` and update `.bellhop/loadout.lock`.
pub fn disable_package(repo_root: &Path, kind: LoadoutKind, id: &str) -> Result<bool> {
    validate_package_id(id)?;
    let mut lock = load_lock(repo_root)?;
    let Some(pos) = lock.entries.iter().position(|e| e.kind == kind && e.id == id) else {
        return Ok(false);
    };
    let entry = lock.entries.remove(pos);
    let dest_root = repo_root.join(&entry.target_dir);
    if dest_root.exists() {
        remove_managed_files(&dest_root, &entry.files)?;
    }
    save_lock(repo_root, &lock)?;
    let _ = sync_git_exclude(repo_root, &entry.target_dir, false);
    Ok(true)
}

/// Inspect enabled loadout packages for drift, library updates, token estimates, and conflicts.
pub fn loadout_status(repo_root: &Path, library_root: &Path) -> Result<LoadoutStatusReport> {
    let lock = load_lock(repo_root)?;
    let mut entries = Vec::new();
    let mut total_est_tokens = 0usize;
    let mut conflicts = Vec::new();
    let mut seen_ids: BTreeMap<String, LoadoutKind> = BTreeMap::new();

    for e in &lock.entries {
        if let Some(prev_kind) = seen_ids.insert(e.id.clone(), e.kind) {
            conflicts.push(format!(
                "Duplicate loadout ID '{}' enabled across {:?} and {:?}.",
                e.id, prev_kind, e.kind
            ));
        }

        let target_path = repo_root.join(&e.target_dir);
        let (current_sha256, bytes) = if target_path.is_dir() {
            let files = collect_source_files(&target_path)?;
            let (sha, b) = hash_collected_files(&files);
            (Some(sha), b)
        } else {
            (None, 0)
        };
        let est_tokens = bytes.div_ceil(4);
        total_est_tokens += est_tokens;

        let lib_path = library_root.join(e.kind.as_dir_name()).join(&e.id);
        let library_sha256 = if lib_path.is_dir() {
            let files = collect_source_files(&lib_path)?;
            Some(hash_collected_files(&files).0)
        } else {
            None
        };

        let drifted = current_sha256.as_deref() != Some(e.sha256.as_str());
        let update_available = library_sha256
            .as_deref()
            .is_some_and(|lib_sha| lib_sha != e.sha256);

        entries.push(LoadoutStatusEntry {
            id: e.id.clone(),
            kind: e.kind,
            locked_sha256: e.sha256.clone(),
            current_sha256,
            library_sha256,
            drifted,
            update_available,
            est_tokens,
        });
    }

    Ok(LoadoutStatusReport {
        repo_root: repo_root.to_path_buf(),
        library_root: library_root.to_path_buf(),
        entries,
        total_est_tokens,
        conflicts,
    })
}

fn collect_source_files(source: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    let meta = std::fs::symlink_metadata(source)?;
    if meta.file_type().is_symlink() {
        return Err(BellhopError::Trust(format!(
            "Symlinked loadout source is forbidden: '{}'.",
            source.display()
        )));
    }
    if meta.is_file() {
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| BellhopError::Config("Source file has no file name.".into()))?;
        out.insert(name, std::fs::read(source)?);
        return Ok(out);
    }
    walk_dir_collect(source, source, &mut out)?;
    Ok(out)
}

fn walk_dir_collect(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            return Err(BellhopError::Trust(format!(
                "Symlink inside loadout package is forbidden: '{}'.",
                entry.path().display()
            )));
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_dir_collect(root, &path, out)?;
        } else if ft.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| BellhopError::Config(format!("Path prefix error: {e}")))?
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, std::fs::read(&path)?);
        }
    }
    Ok(())
}

fn scan_files_for_hard_unicode(files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    for (rel, bytes) in files {
        if let Ok(text) = std::str::from_utf8(bytes) {
            for finding in scan_text(rel, text) {
                if finding.category.is_hard_block() {
                    return Err(BellhopError::Trust(format!(
                        "Loadout package blocked for invisible Unicode smuggling ({} in {}:{}:{}).",
                        finding.codepoint, finding.file, finding.line, finding.column
                    )));
                }
            }
        }
    }
    Ok(())
}

fn hash_collected_files(files: &BTreeMap<String, Vec<u8>>) -> (String, usize) {
    let mut hasher = Sha256::new();
    let mut total_bytes = 0usize;
    for (rel, bytes) in files {
        total_bytes += bytes.len();
        hasher.update(rel.as_bytes());
        hasher.update([0]);
        hasher.update(bytes);
        hasher.update([0]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    (hex, total_bytes)
}

fn write_collected_files(dest_root: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    std::fs::create_dir_all(dest_root)?;
    for (rel, bytes) in files {
        let target = dest_root.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, bytes)?;
    }
    Ok(())
}

fn remove_managed_files(dest_root: &Path, files: &[String]) -> Result<()> {
    for rel in files {
        let target = dest_root.join(rel);
        if target.is_file() {
            std::fs::remove_file(&target)?;
        }
        let mut parent = target.parent();
        while let Some(dir) = parent {
            if dir == dest_root || !dir.starts_with(dest_root) {
                break;
            }
            if std::fs::read_dir(dir).is_ok_and(|mut it| it.next().is_none()) {
                let _ = std::fs::remove_dir(dir);
                parent = dir.parent();
            } else {
                break;
            }
        }
    }
    if dest_root.is_dir()
        && std::fs::read_dir(dest_root).is_ok_and(|mut it| it.next().is_none())
    {
        let _ = std::fs::remove_dir(dest_root);
    }
    Ok(())
}

fn load_lock(repo_root: &Path) -> Result<LoadoutLock> {
    let path = repo_root.join(".bellhop").join("loadout.lock");
    if !path.is_file() {
        return Ok(LoadoutLock::default());
    }
    let text = std::fs::read_to_string(&path)?;
    serde_json::from_str(&text)
        .map_err(|e| BellhopError::Config(format!("Invalid .bellhop/loadout.lock: {e}")))
}

fn save_lock(repo_root: &Path, lock: &LoadoutLock) -> Result<()> {
    let dir = repo_root.join(".bellhop");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("loadout.lock");
    let body = serde_json::to_string_pretty(lock)
        .map_err(|e| BellhopError::Config(format!("Failed to serialize loadout.lock: {e}")))?;
    std::fs::write(path, body)?;
    Ok(())
}

fn sync_git_exclude(repo_root: &Path, target_dir: &str, add: bool) -> Result<()> {
    if !repo_root.join(".git").exists() {
        return Ok(());
    }
    let exclude_path = if let Ok(git) = GitRunner::discover(repo_root)
        && let Ok(rel_or_abs) = git.run_checked(&["rev-parse", "--git-path", "info/exclude"])
    {
        let p = PathBuf::from(rel_or_abs.trim());
        if p.is_absolute() {
            p
        } else {
            git.repo_root().join(p)
        }
    } else {
        repo_root.join(".git").join("info").join("exclude")
    };

    if let Some(parent) = exclude_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let pattern = format!("{}/", target_dir.trim_end_matches('/'));
    let existing = std::fs::read_to_string(&exclude_path).unwrap_or_default();
    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();

    if add {
        if !lines.iter().any(|l| l.trim() == pattern) {
            if !lines.iter().any(|l| l.trim() == EXCLUDE_MARKER) {
                lines.push(EXCLUDE_MARKER.to_string());
            }
            lines.push(pattern);
        }
    } else {
        lines.retain(|l| l.trim() != pattern);
    }

    let mut rendered = lines.join("\n");
    if !rendered.is_empty() {
        rendered.push('\n');
    }
    std::fs::write(exclude_path, rendered)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    #[test]
    fn managed_copy_roundtrip_detects_drift_and_cleans_up_without_or_with_git() {
        let lib = TempDir::new().unwrap();
        let src = TempDir::new().unwrap();
        std::fs::write(src.path().join("SKILL.md"), "# Demo Skill\nKeep diffs small.\n").unwrap();

        let pkg = add_to_library(lib.path(), LoadoutKind::Skills, "demo-skill", src.path()).unwrap();
        assert_eq!(pkg.file_count, 1);

        // Works cleanly in a folder with NO `.git` directory (#22 beginner ergonomics).
        let no_git_repo = TempDir::new().unwrap();
        let entry = enable_package(no_git_repo.path(), lib.path(), LoadoutKind::Skills, "demo-skill").unwrap();
        assert_eq!(entry.target_dir, ".agents/skills/demo-skill");
        assert!(no_git_repo.path().join(".agents/skills/demo-skill/SKILL.md").is_file());

        let status_clean = loadout_status(no_git_repo.path(), lib.path()).unwrap();
        assert_eq!(status_clean.entries.len(), 1);
        assert!(!status_clean.entries[0].drifted);
        assert!(status_clean.total_est_tokens > 0);

        // Mutate the copied file and verify drift detection catches it.
        std::fs::write(
            no_git_repo.path().join(".agents/skills/demo-skill/SKILL.md"),
            "# Modified\n",
        )
        .unwrap();
        let status_drifted = loadout_status(no_git_repo.path(), lib.path()).unwrap();
        assert!(status_drifted.entries[0].drifted);

        assert!(disable_package(no_git_repo.path(), LoadoutKind::Skills, "demo-skill").unwrap());
        assert!(!no_git_repo.path().join(".agents/skills/demo-skill/SKILL.md").exists());

        // With `.git`, enable hides the managed copy in `.git/info/exclude` and disable removes it.
        let git_repo = TempDir::new().unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-b", "main"])
                .current_dir(git_repo.path())
                .status()
                .unwrap()
                .success()
        );
        enable_package(git_repo.path(), lib.path(), LoadoutKind::Skills, "demo-skill").unwrap();
        let exclude = std::fs::read_to_string(git_repo.path().join(".git/info/exclude")).unwrap();
        assert!(exclude.contains(".agents/skills/demo-skill/"));
        disable_package(git_repo.path(), LoadoutKind::Skills, "demo-skill").unwrap();
        let exclude_after = std::fs::read_to_string(git_repo.path().join(".git/info/exclude")).unwrap();
        assert!(!exclude_after.contains(".agents/skills/demo-skill/"));
    }

    #[test]
    fn blocks_unicode_smuggling_in_library_packages() {
        let lib = TempDir::new().unwrap();
        let src = TempDir::new().unwrap();
        std::fs::write(
            src.path().join("SKILL.md"),
            "Safe text\u{202E}evil hidden override",
        )
        .unwrap();

        let err = add_to_library(lib.path(), LoadoutKind::Skills, "bad-skill", src.path()).unwrap_err();
        assert!(err.to_string().contains("Unicode smuggling"), "err={err}");
    }
}
