//! Hardened Git CLI wrapper (`GitRunner`).
//!
//! Uses the installed `git` binary with deterministic environment sanitization,
//! `dunce::canonicalize` (avoiding Windows `\\?\` UNC prefixes), `-z` / `--porcelain=v2`
//! NUL-delimited parsing, and inline `-c` flags to prevent lock/GC interference.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{BellhopError, Result};

/// Hardened inline `-c` flags prepended to every `git` invocation.
const HARDENED_GIT_CONFIG_ARGS: &[&str] = &[
    "-c",
    "core.quotepath=false",
    "-c",
    "core.longpaths=true",
    "-c",
    "gc.auto=0",
    "-c",
    "maintenance.auto=false",
];

/// Raw output from a `git` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOutput {
    pub status_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// Entry parsed from `git status --porcelain=v2 -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusKind {
    Tracked { xy: String },
    Renamed { xy: String, orig_path: String },
    Unmerged { xy: String },
    Untracked,
    Ignored,
}

/// Single working-tree status entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: String,
    pub kind: StatusKind,
}

/// Hardened Git runner bound to a canonical repository root or worktree path.
#[derive(Debug, Clone)]
pub struct GitRunner {
    repo_root: PathBuf,
}

impl GitRunner {
    /// Discover the enclosing Git repository root from `path` and canonicalize it.
    pub fn discover(path: impl AsRef<Path>) -> Result<Self> {
        let start = dunce::canonicalize(path.as_ref()).map_err(|e| {
            BellhopError::Git(format!(
                "Cannot access path '{}': {e}",
                path.as_ref().display()
            ))
        })?;

        let out = run_git_raw(&start, &["rev-parse", "--show-toplevel"])?;
        if out.status_code != 0 {
            let msg = non_empty_err(&out);
            return Err(BellhopError::Git(format!(
                "Not a Git repository ('{}'): {msg}. Git acts as your undo net — run `git init` here to track diffs and enable `bellhop-ai verify`.",
                start.display()
            )));
        }

        let top = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if top.is_empty() {
            return Err(BellhopError::Git(format!(
                "git rev-parse --show-toplevel returned empty output for '{}'",
                start.display()
            )));
        }

        let canonical_root = dunce::canonicalize(PathBuf::from(top)).map_err(|e| {
            BellhopError::Git(format!("Cannot canonicalize repository root: {e}"))
        })?;
        Ok(Self {
            repo_root: canonical_root,
        })
    }

    /// Create a `GitRunner` from an already-known directory inside a Git repo.
    pub fn new(repo_root: impl AsRef<Path>) -> Result<Self> {
        let canonical = dunce::canonicalize(repo_root.as_ref()).map_err(|e| {
            BellhopError::Git(format!(
                "Cannot canonicalize repo path '{}': {e}",
                repo_root.as_ref().display()
            ))
        })?;
        let runner = Self {
            repo_root: canonical,
        };
        let out = runner.run_raw(&["rev-parse", "--is-inside-work-tree"])?;
        if out.status_code != 0 || String::from_utf8_lossy(&out.stdout).trim() != "true" {
            return Err(BellhopError::Git(format!(
                "Not a Git work tree: '{}'",
                runner.repo_root.display()
            )));
        }
        Ok(runner)
    }

    /// Canonical repository root path (free of Windows `\\?\` prefixes).
    pub fn repo_root(&self) -> &Path {
        &self.repo_root
    }

    /// Execute a `git` command in `repo_root` without failing on non-zero exit.
    pub fn run_raw(&self, args: &[&str]) -> Result<GitOutput> {
        run_git_raw_with_index(&self.repo_root, args, None)
    }

    /// Execute a `git` command in `repo_root`, optionally honoring an explicit `GIT_INDEX_FILE`.
    pub fn run_raw_with_index(
        &self,
        args: &[&str],
        index_file: Option<&std::ffi::OsStr>,
    ) -> Result<GitOutput> {
        run_git_raw_with_index(&self.repo_root, args, index_file)
    }

    /// Execute a `git` command in `repo_root`, failing with `BellhopError::Git` on non-zero exit.
    pub fn run_checked(&self, args: &[&str]) -> Result<String> {
        let out = self.run_raw(args)?;
        if out.status_code != 0 {
            return Err(BellhopError::Git(format!(
                "git {} failed (exit {}): {}",
                args.join(" "),
                out.status_code,
                non_empty_err(&out)
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Return the full 40-char commit SHA of `HEAD`.
    pub fn head_sha(&self) -> Result<String> {
        self.resolve_ref("HEAD")
    }

    /// Return the primary repository root when called inside a linked worktree
    /// (resolved via `--git-common-dir`), or `None` on the main checkout.
    pub fn common_repo_root(&self) -> Option<PathBuf> {
        let raw = self.run_checked(&["rev-parse", "--git-common-dir"]).ok()?;
        let common = PathBuf::from(raw.trim());
        let abs = if common.is_absolute() {
            common
        } else {
            self.repo_root.join(common)
        };
        let parent = abs.parent()?;
        let canonical = dunce::canonicalize(parent).ok()?;
        (canonical != self.repo_root).then_some(canonical)
    }

    /// Resolve a Git revision/ref to its full commit/object SHA.
    pub fn resolve_ref(&self, rev: &str) -> Result<String> {
        let out = self.run_checked(&["rev-parse", "--verify", rev])?;
        Ok(out.trim().to_string())
    }

    /// Return the current branch name, or `None` if `HEAD` is detached.
    pub fn current_branch(&self) -> Result<Option<String>> {
        let out = self.run_raw(&["symbolic-ref", "--quiet", "--short", "HEAD"])?;
        if out.status_code != 0 {
            return Ok(None);
        }
        let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if branch.is_empty() {
            Ok(None)
        } else {
            Ok(Some(branch))
        }
    }

    /// Check whether a commit object exists locally.
    pub fn commit_exists(&self, sha: &str) -> Result<bool> {
        let spec = format!("{sha}^{{commit}}");
        let out = self.run_raw(&["cat-file", "-e", &spec])?;
        Ok(out.status_code == 0)
    }

    /// Infer a default base branch ref from `origin/HEAD`, upstream tracking `@{u}`,
    /// or `init.defaultBranch`, returning the first ref that resolves locally.
    pub fn infer_default_base_ref(&self) -> Option<String> {
        let origin_head = self.run_raw(&["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"]);
        if let Ok(out) = origin_head
            && out.status_code == 0
        {
            let full = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let short = full.strip_prefix("refs/remotes/").unwrap_or(&full);
            if !short.is_empty() && self.resolve_ref(short).is_ok() {
                return Some(short.to_string());
            }
        }

        let upstream = self.run_raw(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]);
        if let Ok(out) = upstream
            && out.status_code == 0
        {
            let up = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !up.is_empty() && up != "@{u}" && self.resolve_ref(&up).is_ok() {
                return Some(up);
            }
        }

        let default_branch = self.run_raw(&["config", "--get", "init.defaultBranch"]);
        if let Ok(out) = default_branch
            && out.status_code == 0
        {
            let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !branch.is_empty() {
                let origin_candidate = format!("origin/{branch}");
                if self.resolve_ref(&origin_candidate).is_ok() {
                    return Some(origin_candidate);
                }
                if self.resolve_ref(&branch).is_ok() {
                    return Some(branch);
                }
            }
        }

        None
    }

    /// Parse `git status --porcelain=v2 -z --untracked-files=all`.
    pub fn status_porcelain_v2_z(&self) -> Result<Vec<StatusEntry>> {
        let out = self.run_raw(&["status", "--porcelain=v2", "-z", "--untracked-files=all"])?;
        if out.status_code != 0 {
            return Err(BellhopError::Git(format!(
                "git status failed: {}",
                non_empty_err(&out)
            )));
        }
        parse_porcelain_v2_z(&out.stdout)
    }

    /// Return changed paths between `base` and `head` using `-z` NUL separation.
    pub fn diff_names_z(&self, base: &str, head: &str) -> Result<Vec<String>> {
        let range = format!("{base}..{head}");
        let out = self.run_raw(&["diff", "--name-only", "-z", &range])?;
        if out.status_code != 0 {
            return Err(BellhopError::Git(format!(
                "git diff --name-only failed: {}",
                non_empty_err(&out)
            )));
        }
        Ok(split_nul_paths(&out.stdout))
    }

    /// Return `git diff --stat <base>..<head>`.
    pub fn diff_stat(&self, base: &str, head: &str) -> Result<String> {
        let range = format!("{base}..{head}");
        self.run_checked(&["diff", "--stat", &range])
    }

    /// Read a file at a specific Git revision (returns `Ok(None)` if absent at that revision).
    pub fn show_file_at_ref(&self, rev: &str, rel_path: &str) -> Result<Option<String>> {
        let norm = rel_path.replace('\\', "/");
        let spec = format!("{rev}:{norm}");
        let out = self.run_raw(&["show", &spec])?;
        if out.status_code != 0 {
            return Ok(None);
        }
        Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
    }
}

fn run_git_raw(cwd: &Path, args: &[&str]) -> Result<GitOutput> {
    run_git_raw_with_index(cwd, args, None)
}

fn run_git_raw_with_index(
    cwd: &Path,
    args: &[&str],
    index_file: Option<&std::ffi::OsStr>,
) -> Result<GitOutput> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd);
    cmd.args(HARDENED_GIT_CONFIG_ARGS);
    cmd.args(args);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    // Strip any inherited GIT_* variables that could redirect repo/index/worktree.
    let git_vars: Vec<OsString> = std::env::vars_os()
        .filter_map(|(k, _)| {
            if k.to_string_lossy().starts_with("GIT_") {
                Some(k)
            } else {
                None
            }
        })
        .collect();
    for var in git_vars {
        cmd.env_remove(var);
    }

    if let Some(idx) = index_file {
        cmd.env("GIT_INDEX_FILE", idx);
    }

    cmd.env("LC_ALL", "C");
    cmd.env("LANG", "C");
    cmd.env("GIT_TERMINAL_PROMPT", "0");

    let output = cmd.output().map_err(|e| {
        BellhopError::Git(format!("Failed to execute `git`: {e}"))
    })?;

    Ok(GitOutput {
        status_code: output.status.code().unwrap_or(1),
        stdout: output.stdout,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn non_empty_err(out: &GitOutput) -> String {
    let err = out.stderr.trim();
    if !err.is_empty() {
        return err.to_string();
    }
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !stdout.is_empty() {
        return stdout;
    }
    format!("exit code {}", out.status_code)
}

fn split_nul_paths(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| String::from_utf8_lossy(slice).replace('\\', "/"))
        .collect()
}

/// Parse `git status --porcelain=v2 -z` output.
pub fn parse_porcelain_v2_z(bytes: &[u8]) -> Result<Vec<StatusEntry>> {
    let tokens: Vec<&[u8]> = bytes
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .collect();

    let mut entries = Vec::new();
    let mut idx = 0usize;
    while idx < tokens.len() {
        let token = String::from_utf8_lossy(tokens[idx]);
        if let Some(rest) = token.strip_prefix("1 ") {
            let (xy, path) = parse_header_and_path(rest, 7)?;
            entries.push(StatusEntry {
                path,
                kind: StatusKind::Tracked { xy },
            });
            idx += 1;
        } else if let Some(rest) = token.strip_prefix("2 ") {
            let (xy, path) = parse_header_and_path(rest, 8)?;
            idx += 1;
            if idx >= tokens.len() {
                return Err(BellhopError::Git(
                    "Truncated rename entry in git status --porcelain=v2 -z".into(),
                ));
            }
            let orig_path = String::from_utf8_lossy(tokens[idx]).replace('\\', "/");
            entries.push(StatusEntry {
                path,
                kind: StatusKind::Renamed { xy, orig_path },
            });
            idx += 1;
        } else if let Some(rest) = token.strip_prefix("u ") {
            let (xy, path) = parse_header_and_path(rest, 9)?;
            entries.push(StatusEntry {
                path,
                kind: StatusKind::Unmerged { xy },
            });
            idx += 1;
        } else if let Some(path) = token.strip_prefix("? ") {
            entries.push(StatusEntry {
                path: path.replace('\\', "/"),
                kind: StatusKind::Untracked,
            });
            idx += 1;
        } else if let Some(path) = token.strip_prefix("! ") {
            entries.push(StatusEntry {
                path: path.replace('\\', "/"),
                kind: StatusKind::Ignored,
            });
            idx += 1;
        } else {
            // Skip unknown header lines (e.g. `# branch.*` if `--branch` were ever passed).
            idx += 1;
        }
    }

    Ok(entries)
}

fn parse_header_and_path(rest: &str, fields_before_path: usize) -> Result<(String, String)> {
    let mut parts = rest.splitn(fields_before_path + 1, ' ');
    let xy = parts
        .next()
        .ok_or_else(|| BellhopError::Git(format!("Malformed porcelain v2 line: {rest}")))?
        .to_string();
    for _ in 1..fields_before_path {
        parts
            .next()
            .ok_or_else(|| BellhopError::Git(format!("Malformed porcelain v2 line: {rest}")))?;
    }
    let path = parts
        .next()
        .ok_or_else(|| BellhopError::Git(format!("Missing path in porcelain v2 line: {rest}")))?
        .replace('\\', "/");
    Ok((xy, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn init_repo() -> (TempDir, GitRunner) {
        let dir = TempDir::new().unwrap();
        let runner = GitRunner {
            repo_root: dunce::canonicalize(dir.path()).unwrap(),
        };
        runner.run_checked(&["init", "-b", "main"]).unwrap();
        runner
            .run_checked(&["config", "user.name", "Bellhop Test"])
            .unwrap();
        runner
            .run_checked(&["config", "user.email", "bellhop-test.invalid"])
            .unwrap();
        std::fs::write(dir.path().join("hello.txt"), "hello\n").unwrap();
        runner.run_checked(&["add", "hello.txt"]).unwrap();
        runner.run_checked(&["commit", "-m", "initial"]).unwrap();
        (dir, runner)
    }

    #[test]
    fn discover_returns_canonical_path_without_unc_prefix() {
        let (dir, _runner) = init_repo();
        let sub = dir.path().join("nested").join("dir");
        std::fs::create_dir_all(&sub).unwrap();
        let discovered = GitRunner::discover(&sub).unwrap();
        let display = discovered.repo_root().to_string_lossy();
        assert!(!display.starts_with(r"\\?\"), "UNC prefix leaked: {display}");
        assert_eq!(
            discovered.repo_root(),
            dunce::canonicalize(dir.path()).unwrap()
        );
    }

    #[test]
    fn head_sha_commit_exists_and_show_file_at_ref() {
        let (_dir, runner) = init_repo();
        let sha = runner.head_sha().unwrap();
        assert_eq!(sha.len(), 40);
        assert!(runner.commit_exists(&sha).unwrap());
        assert!(!runner
            .commit_exists("0000000000000000000000000000000000000000")
            .unwrap());
        assert_eq!(runner.current_branch().unwrap().as_deref(), Some("main"));
        assert_eq!(
            runner.show_file_at_ref(&sha, "hello.txt").unwrap().as_deref(),
            Some("hello\n")
        );
        assert_eq!(
            runner.show_file_at_ref(&sha, "missing.txt").unwrap(),
            None
        );
    }

    #[test]
    fn status_porcelain_v2_z_handles_spaces_and_renames() {
        let (dir, runner) = init_repo();
        std::fs::write(dir.path().join("file with spaces.txt"), "hi\n").unwrap();
        runner
            .run_checked(&["mv", "hello.txt", "renamed file.txt"])
            .unwrap();

        let entries = runner.status_porcelain_v2_z().unwrap();
        assert!(entries.iter().any(|e| {
            e.path == "renamed file.txt"
                && matches!(&e.kind, StatusKind::Renamed { orig_path, .. } if orig_path == "hello.txt")
        }));
        assert!(entries
            .iter()
            .any(|e| e.path == "file with spaces.txt" && e.kind == StatusKind::Untracked));
    }

    #[test]
    fn diff_names_z_reports_changed_files() {
        let (dir, runner) = init_repo();
        let base = runner.head_sha().unwrap();
        std::fs::write(dir.path().join("second file.rs"), "fn main() {}\n").unwrap();
        runner.run_checked(&["add", "second file.rs"]).unwrap();
        runner.run_checked(&["commit", "-m", "add second"]).unwrap();
        let head = runner.head_sha().unwrap();

        let changed = runner.diff_names_z(&base, &head).unwrap();
        assert_eq!(changed, vec!["second file.rs"]);
    }

    #[test]
    fn infer_default_base_ref_resolves_origin_head() {
        let (_dir, runner) = init_repo();
        let sha = runner.head_sha().unwrap();
        runner
            .run_checked(&["update-ref", "refs/remotes/origin/master", &sha])
            .unwrap();
        runner
            .run_checked(&[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/master",
            ])
            .unwrap();
        assert_eq!(
            runner.infer_default_base_ref().as_deref(),
            Some("origin/master")
        );
    }
}
