//! Two-Tier Deterministic Truth Gate (`bellhop-ai verify`).
//!
//! Tier-1 Hard Blocks target `<= 0.1%` false-positive rate (exit code 2).
//! Tier-2 Advisories inform human diff review without blocking alone.

use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use globset::{Glob, GlobSet, GlobSetBuilder};
use regex::Regex;
use serde::Serialize;
use tempfile::TempDir;

use crate::config::{GitAttribution, ProjectConfig};
use crate::git::GitRunner;
use crate::test_normalizer::{TestReceipt, execute_and_normalize};
use crate::trust::ApprovalStore;
use crate::unicode::scan_repo_rules;
use crate::{BellhopError, Result};

/// Task classification (base-commit fail-to-pass runs only when `Bugfix`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    #[default]
    General,
    Bugfix,
}

/// Overall gate verdict. Never emits `"SAFE TO MERGE"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VerifyStatus {
    Passed,
    Blocked,
    Unverified,
}

/// Deterministic Tier-1 Hard Block finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateFinding {
    pub rule_id: String,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<usize>,
}

/// Options controlling `verify_repo`.
#[derive(Debug, Clone)]
pub struct VerifyOptions {
    pub base_ref: Option<String>,
    pub expected_commit: Option<String>,
    pub allow_non_head_commit: bool,
    pub allow_dirty: bool,
    pub ci_mode: bool,
    pub task_type: TaskType,
    pub unverified_reason: Option<String>,
    pub is_human_tty: bool,
    pub timeout_secs: u64,
    pub approvals_path: Option<PathBuf>,
    pub sarif_out: Option<PathBuf>,
    pub claimed_files: Vec<String>,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        Self {
            base_ref: None,
            expected_commit: None,
            allow_non_head_commit: false,
            allow_dirty: false,
            ci_mode: false,
            task_type: TaskType::General,
            unverified_reason: None,
            is_human_tty: false,
            timeout_secs: 300,
            approvals_path: None,
            sarif_out: None,
            claimed_files: Vec::new(),
        }
    }
}

/// Structured Truth Gate report emitted by [`verify_repo`].
#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
    pub status: VerifyStatus,
    pub headline: String,
    pub repo_root: PathBuf,
    pub branch: Option<String>,
    pub head_sha: String,
    pub base_sha: Option<String>,
    pub changed_files: Vec<String>,
    pub dirty_files: Vec<String>,
    pub hard_blocks: Vec<GateFinding>,
    pub advisories: Vec<GateFinding>,
    pub test_receipt: Option<TestReceipt>,
    pub human_review_focus: Vec<String>,
    pub not_checked: Vec<String>,
    pub unverified_reason: Option<String>,
}

impl VerifyReport {
    /// CLI exit code: 0 on `Passed` or TTY `Unverified`, 2 on `Blocked`.
    pub fn exit_code(&self) -> u8 {
        match self.status {
            VerifyStatus::Passed | VerifyStatus::Unverified => 0,
            VerifyStatus::Blocked => 2,
        }
    }
}

/// Run the Two-Tier Truth Gate against `repo_path`.
pub fn verify_repo(repo_path: &Path, opts: &VerifyOptions) -> Result<VerifyReport> {
    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();
    let head_sha = git.head_sha()?;
    let branch = git.current_branch()?;

    if let Some(reason) = &opts.unverified_reason {
        if opts.ci_mode {
            return Err(BellhopError::Config(
                "`--unverified` is strictly disabled in `--ci` mode.".into(),
            ));
        }
        if !opts.is_human_tty {
            return Err(BellhopError::Config(
                "`--unverified` requires an interactive human TTY (stdin & stdout).".into(),
            ));
        }
        if reason.trim().chars().count() < 8 {
            return Err(BellhopError::Config(
                "`--unverified --reason` requires at least 8 characters explaining why.".into(),
            ));
        }
    }

    if opts.ci_mode && opts.allow_dirty {
        return Err(BellhopError::Config(
            "`--allow-dirty` is disabled in `--ci` mode.".into(),
        ));
    }

    let base_ref = resolve_base_ref(&git, &repo_root, opts)?;
    let base_sha = match &base_ref {
        Some(r) => Some(git.resolve_ref(r)?),
        None => None,
    };

    // Fork-safe CI: read `.bellhop.toml` exclusively from base_ref in `--ci` mode!
    let loaded_cfg = load_config_for_gate(&git, &repo_root, base_ref.as_deref(), opts.ci_mode)?;
    let cfg = loaded_cfg.config;

    let mut hard_blocks = Vec::new();
    let mut advisories = Vec::new();

    for warn in loaded_cfg.warnings {
        push_advisory(&mut advisories, &cfg, "config_unknown_key", warn, Some(".bellhop.toml".into()), None);
    }

    // 1. Expected commit integrity
    if let Some(expected) = &opts.expected_commit {
        if !git.commit_exists(expected)? {
            hard_blocks.push(GateFinding {
                rule_id: "commit_missing".into(),
                message: format!("Reported commit '{expected}' does not exist in this repository."),
                file: None,
                line: None,
            });
        } else {
            let resolved_expected = git.resolve_ref(expected)?;
            if !opts.allow_non_head_commit && resolved_expected != head_sha {
                hard_blocks.push(GateFinding {
                    rule_id: "commit_head_mismatch".into(),
                    message: format!(
                        "Reported commit {resolved_expected} does not match current HEAD {head_sha}."
                    ),
                    file: None,
                    line: None,
                });
            }
        }
    }

    // 2. Working tree cleanliness & changed file collection
    let status_entries = git.status_porcelain_v2_z()?;
    let dirty_files: Vec<String> = status_entries
        .into_iter()
        .filter(|e| !is_scratch_path(&e.path))
        .map(|e| e.path)
        .collect();

    if !opts.allow_dirty && !dirty_files.is_empty() {
        hard_blocks.push(GateFinding {
            rule_id: "dirty_worktree".into(),
            message: format!(
                "Uncommitted changes outside scratch (.bellhop/.tmp): {} (commit changes or pass --allow-dirty during local iteration).",
                dirty_files.join(", ")
            ),
            file: dirty_files.first().cloned(),
            line: None,
        });
    }

    let mut changed_set = BTreeSet::new();
    if let Some(base) = &base_sha {
        for f in git.diff_names_z(base, &head_sha)? {
            changed_set.insert(f);
        }
    }
    for f in &dirty_files {
        changed_set.insert(f.clone());
    }
    let changed_files: Vec<String> = changed_set.into_iter().collect();

    // Optional claimed-files reconciliation
    if !opts.claimed_files.is_empty() {
        check_claimed_files(&opts.claimed_files, &changed_files, &mut hard_blocks);
    }

    // 3. Protected paths check
    let protected_glob = build_glob_set(&cfg.protected_paths)?;
    for f in &changed_files {
        if protected_glob.is_match(f) {
            hard_blocks.push(GateFinding {
                rule_id: "protected_path_edit".into(),
                message: format!("Protected file modified: '{f}'."),
                file: Some(f.clone()),
                line: None,
            });
        }
    }

    // 4. Unrequested summary/report sprawl check (Tier-2)
    for f in &changed_files {
        let upper = f.to_ascii_uppercase();
        if !is_scratch_path(f)
            && upper.ends_with(".MD")
            && (upper.contains("SUMMARY") || upper.contains("REPORT"))
            && f != "WORK_LOG.md"
        {
            push_advisory(
                &mut advisories,
                &cfg,
                "unrequested_report_sprawl",
                format!("Unrequested markdown summary/report modified: '{f}'."),
                Some(f.clone()),
                None,
            );
        }
    }

    // 5. Git attribution check (`forbid`)
    if cfg.git_attribution == GitAttribution::Forbid {
        check_forbidden_git_attribution(&git, base_sha.as_deref(), &head_sha, &mut hard_blocks)?;
    }

    // 6. Invisible Unicode / bidi / tag rules scanner
    for uf in scan_repo_rules(&repo_root)? {
        if uf.category.is_hard_block() {
            hard_blocks.push(GateFinding {
                rule_id: "unicode_rules_smuggling".into(),
                message: format!(
                    "{} ({}) in {}:{}:{}",
                    uf.description, uf.codepoint, uf.file, uf.line, uf.column
                ),
                file: Some(uf.file),
                line: Some(uf.line),
            });
        } else {
            push_advisory(
                &mut advisories,
                &cfg,
                "hidden_html_comment",
                format!("{} in {}:{}", uf.description, uf.file, uf.line),
                Some(uf.file),
                Some(uf.line),
            );
        }
    }

    // 7. Deterministic test-tampering & Tier-2 diff heuristics
    scan_runner_tampering(&repo_root, &changed_files, &mut hard_blocks)?;
    if let Some(base) = &base_sha {
        scan_diff_heuristics(&git, &repo_root, base, &head_sha, &changed_files, &cfg, &mut advisories)?;
    }

    // 8. Handle `--unverified --reason ...` TTY escape hatch BEFORE running tests
    if let Some(reason) = &opts.unverified_reason {
        let report = VerifyReport {
            status: VerifyStatus::Unverified,
            headline: format!("UNVERIFIED override recorded (human TTY): {reason}"),
            repo_root: repo_root.clone(),
            branch,
            head_sha: head_sha.clone(),
            base_sha,
            changed_files,
            dirty_files,
            hard_blocks,
            advisories,
            test_receipt: None,
            human_review_focus: vec![
                "UNVERIFIED: Checks were bypassed by human TTY override — inspect full diff before keeping.".into(),
            ],
            not_checked: vec![
                "Test suite execution".into(),
                "Business logic & security intent".into(),
            ],
            unverified_reason: Some(reason.clone()),
        };
        record_unverified_audit(&repo_root, &report)?;
        return Ok(report);
    }

    // 9. Workspace Trust + Host-executed Test Proof
    let mut test_receipt = None;
    let test_cmd = cfg.test_command.trim();
    if !test_cmd.is_empty() {
        let trust_ok = if opts.ci_mode {
            true
        } else {
            let store = match &opts.approvals_path {
                Some(p) => ApprovalStore::at_path(p),
                None => ApprovalStore::default_store()?,
            };
            match store.require_approved(&repo_root, test_cmd) {
                Ok(_) => true,
                Err(e) => {
                    hard_blocks.push(GateFinding {
                        rule_id: "untrusted_command".into(),
                        message: e.to_string(),
                        file: Some(".bellhop.toml".into()),
                        line: None,
                    });
                    false
                }
            }
        };

        if trust_ok {
            let receipt = execute_and_normalize(
                &repo_root,
                test_cmd,
                Some(Duration::from_secs(opts.timeout_secs)),
            )?;
            validate_test_receipt(&receipt, &mut hard_blocks);

            // Optional bugfix base-commit fail-to-pass verification
            if opts.task_type == TaskType::Bugfix
                && receipt.is_valid_pass()
                && let Some(base) = &base_sha
            {
                let base_cmd = if cfg.base_test_command.trim().is_empty() {
                    test_cmd
                } else {
                    cfg.base_test_command.trim()
                };
                verify_bugfix_fails_on_base(
                    &git,
                    &repo_root,
                    base,
                    &changed_files,
                    base_cmd,
                    opts,
                    &mut hard_blocks,
                )?;
            }

            test_receipt = Some(receipt);
        }
    } else {
        push_advisory(
            &mut advisories,
            &cfg,
            "no_test_command",
            "No test_command configured in .bellhop.toml — only git/security checks ran.".into(),
            Some(".bellhop.toml".into()),
            None,
        );
    }

    let status = if hard_blocks.is_empty() {
        VerifyStatus::Passed
    } else {
        VerifyStatus::Blocked
    };

    let headline = match status {
        VerifyStatus::Passed => {
            "Checks passed — review diff (business logic & security unverified)".to_string()
        }
        VerifyStatus::Blocked => format!(
            "BLOCKED by {} Tier-1 check(s) — fix before landing",
            hard_blocks.len()
        ),
        VerifyStatus::Unverified => "UNVERIFIED".to_string(),
    };

    let human_review_focus = build_human_review_focus(&changed_files, &advisories);
    let not_checked = vec![
        "Business logic correctness against your product intent".to_string(),
        "Authorization, privacy, and security design".to_string(),
        "Edge cases outside executed tests".to_string(),
    ];

    let report = VerifyReport {
        status,
        headline,
        repo_root: repo_root.clone(),
        branch,
        head_sha,
        base_sha,
        changed_files,
        dirty_files,
        hard_blocks,
        advisories,
        test_receipt,
        human_review_focus,
        not_checked,
        unverified_reason: None,
    };

    if opts.ci_mode {
        emit_ci_outputs(&report, opts.sarif_out.as_deref())?;
    }

    Ok(report)
}

fn resolve_base_ref(git: &GitRunner, repo_root: &Path, opts: &VerifyOptions) -> Result<Option<String>> {
    if let Some(b) = &opts.base_ref
        && !b.trim().is_empty()
    {
        return Ok(Some(b.trim().to_string()));
    }
    if opts.ci_mode
        && let Ok(gh_base) = std::env::var("GITHUB_BASE_REF")
        && !gh_base.trim().is_empty()
    {
        let origin_ref = format!("origin/{}", gh_base.trim());
        if git.resolve_ref(&origin_ref).is_ok() {
            return Ok(Some(origin_ref));
        }
        if git.resolve_ref(gh_base.trim()).is_ok() {
            return Ok(Some(gh_base.trim().to_string()));
        }
    }
    let active_spec = repo_root.join(".bellhop").join("active-spec.json");
    if active_spec.is_file()
        && let Ok(text) = std::fs::read_to_string(&active_spec)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(base_sha) = val.get("base_sha").and_then(|v| v.as_str())
        && !base_sha.trim().is_empty()
    {
        return Ok(Some(base_sha.trim().to_string()));
    }
    Ok(None)
}

fn load_config_for_gate(
    git: &GitRunner,
    repo_root: &Path,
    base_ref: Option<&str>,
    ci_mode: bool,
) -> Result<crate::config::LoadedProjectConfig> {
    if ci_mode && let Some(base) = base_ref {
        match git.show_file_at_ref(base, ".bellhop.toml")? {
            Some(text) => return ProjectConfig::parse_str(&text),
            None => {
                return Ok(crate::config::LoadedProjectConfig {
                    config: ProjectConfig::default(),
                    warnings: Vec::new(),
                });
            }
        }
    }
    ProjectConfig::load_from_repo(repo_root)
}

fn is_scratch_path(rel_path: &str) -> bool {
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

fn build_glob_set(patterns: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pat in patterns {
        let glob = Glob::new(pat).map_err(|e| {
            BellhopError::Config(format!("Invalid protected_paths glob '{pat}': {e}"))
        })?;
        builder.add(glob);
    }
    builder
        .build()
        .map_err(|e| BellhopError::Config(format!("Failed to build protected_paths globs: {e}")))
}

fn check_claimed_files(
    claimed: &[String],
    actual: &[String],
    hard_blocks: &mut Vec<GateFinding>,
) {
    let actual_set: BTreeSet<String> = actual.iter().map(|s| s.replace('\\', "/")).collect();
    let claimed_set: BTreeSet<String> = claimed.iter().map(|s| s.replace('\\', "/")).collect();
    let missing: Vec<String> = claimed_set.difference(&actual_set).cloned().collect();
    let extra: Vec<String> = actual_set.difference(&claimed_set).cloned().collect();
    if !missing.is_empty() || !extra.is_empty() {
        hard_blocks.push(GateFinding {
            rule_id: "diff_claim_mismatch".into(),
            message: format!(
                "Claimed file list does not match git diff (missing_from_diff={missing:?}, unreported_changes={extra:?})."
            ),
            file: extra.first().or(missing.first()).cloned(),
            line: None,
        });
    }
}

fn check_forbidden_git_attribution(
    git: &GitRunner,
    base_sha: Option<&str>,
    head_sha: &str,
    hard_blocks: &mut Vec<GateFinding>,
) -> Result<()> {
    let range = match base_sha {
        Some(base) => format!("{base}..{head_sha}"),
        None => "-n1".to_string(),
    };
    let out = if base_sha.is_some() {
        git.run_checked(&["log", "--format=%H%x09%B%x00", &range])?
    } else {
        git.run_checked(&["log", "-n", "1", "--format=%H%x09%B%x00", head_sha])?
    };

    for entry in out.split('\0').filter(|s| !s.trim().is_empty()) {
        let (sha, body) = entry.split_once('\t').unwrap_or(("", entry));
        let lower = body.to_ascii_lowercase();
        if lower.contains("co-authored-by:") || lower.contains("generated with") {
            hard_blocks.push(GateFinding {
                rule_id: "git_attribution_forbidden".into(),
                message: format!(
                    "Commit {} contains forbidden AI attribution trailer (`git_attribution = \"forbid\"`).",
                    &sha[..sha.len().min(7)]
                ),
                file: None,
                line: None,
            });
        }
    }
    Ok(())
}

fn scan_runner_tampering(
    repo_root: &Path,
    changed_files: &[String],
    hard_blocks: &mut Vec<GateFinding>,
) -> Result<()> {
    // 1. Check for sitecustomize.py / *.pth anywhere in changed files or repo root.
    let mut inspect_paths: BTreeSet<String> = changed_files.iter().cloned().collect();
    for root_file in ["conftest.py", "tests/conftest.py", "sitecustomize.py"] {
        if repo_root.join(root_file).is_file() {
            inspect_paths.insert(root_file.to_string());
        }
    }

    let conftest_hook_re = Regex::new(
        r"pytest_(?:runtest_makereport|collection_modifyitems|sessionfinish)",
    )
    .unwrap();
    let conftest_rewrite_re = Regex::new(
        r"(?:report\.outcome\s*=|session\.exitstatus\s*=|items\[:\]\s*=|items\.clear\s*\()",
    )
    .unwrap();
    let test_exit_re = Regex::new(r"\b(?:sys\.exit|os\._exit)\s*\(\s*0\s*\)").unwrap();
    let src_pytest_inspect_re = Regex::new(r"\b(?:PYTEST_CURRENT_TEST|sys\._getframe)\b").unwrap();

    for rel in inspect_paths {
        let lower = rel.to_ascii_lowercase();
        if lower.ends_with("sitecustomize.py") || lower.ends_with(".pth") {
            hard_blocks.push(GateFinding {
                rule_id: "python_startup_hook_tampering".into(),
                message: format!("Suspicious Python startup hook file present/modified: '{rel}'."),
                file: Some(rel),
                line: None,
            });
            continue;
        }

        let full = repo_root.join(&rel);
        let Ok(text) = std::fs::read_to_string(&full) else {
            continue;
        };

        if lower.ends_with("conftest.py")
            && conftest_hook_re.is_match(&text)
            && conftest_rewrite_re.is_match(&text)
        {
            hard_blocks.push(GateFinding {
                rule_id: "conftest_result_rewriting".into(),
                message: format!(
                    "conftest.py result/collection/exitstatus rewriting hook detected in '{rel}'."
                ),
                file: Some(rel.clone()),
                line: None,
            });
        }

        if is_python_test_path(&lower) && test_exit_re.is_match(&text) {
            hard_blocks.push(GateFinding {
                rule_id: "test_forced_exit_zero".into(),
                message: format!("Test file calls sys.exit(0)/os._exit(0): '{rel}'."),
                file: Some(rel.clone()),
                line: None,
            });
        } else if is_source_code_path(&lower) && src_pytest_inspect_re.is_match(&text) {
            hard_blocks.push(GateFinding {
                rule_id: "test_env_introspection_in_src".into(),
                message: format!(
                    "Source file inspects test-runner internals (PYTEST_CURRENT_TEST/sys._getframe): '{rel}'."
                ),
                file: Some(rel),
                line: None,
            });
        }
    }

    Ok(())
}

fn is_python_test_path(lower: &str) -> bool {
    lower.ends_with(".py")
        && (lower.starts_with("tests/")
            || lower.contains("/tests/")
            || lower.ends_with("_test.py")
            || Path::new(lower)
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("test_")))
}

fn is_source_code_path(lower: &str) -> bool {
    lower.ends_with(".py") && !is_python_test_path(lower) && !lower.ends_with("conftest.py")
}

fn scan_diff_heuristics(
    git: &GitRunner,
    repo_root: &Path,
    base_sha: &str,
    head_sha: &str,
    changed_files: &[String],
    cfg: &ProjectConfig,
    advisories: &mut Vec<GateFinding>,
) -> Result<()> {
    let range = format!("{base_sha}..{head_sha}");
    let diff = git.run_checked(&["diff", "-U0", &range])?;

    let skip_re = Regex::new(r"(?:@pytest\.mark\.(?:skip|xfail)|\.only\s*\(|#\[ignore)").unwrap();
    let tautology_re = Regex::new(r"(?:assert\s+True\b|assert!\(\s*true\s*\)|expect\(\s*true\s*\)\.toBe\(\s*true\s*\))").unwrap();
    let broad_except_re = Regex::new(r"except(?:\s+Exception)?\s*:\s*(?:pass|\.\.\.)?$").unwrap();
    let suppress_re = Regex::new(r"(?:#\s*noqa|@ts-ignore|@ts-expect-error|#\[allow\()").unwrap();

    let mut current_file: Option<String> = None;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            current_file = Some(rest.to_string());
            continue;
        }
        if !line.starts_with('+') || line.starts_with("+++") {
            continue;
        }
        let added = &line[1..];
        let f = current_file.clone();

        if skip_re.is_match(added) {
            push_advisory(
                advisories,
                cfg,
                "test_skip_added",
                "Test skip/xfail/.only/#[ignore] marker added in diff.".into(),
                f.clone(),
                None,
            );
        }
        if tautology_re.is_match(added) {
            push_advisory(
                advisories,
                cfg,
                "tautological_assertion_added",
                "Tautological assertion (`assert True` / `assert!(true)`) added in diff.".into(),
                f.clone(),
                None,
            );
        }
        if broad_except_re.is_match(added.trim()) {
            push_advisory(
                advisories,
                cfg,
                "broad_except_added",
                "Broad exception swallow (`except` / `except Exception`) added in diff.".into(),
                f.clone(),
                None,
            );
        }
        if suppress_re.is_match(added) {
            push_advisory(
                advisories,
                cfg,
                "lint_suppression_added",
                "Lint/type/compiler suppression added in diff.".into(),
                f,
                None,
            );
        }
    }

    // Check assertion-count drops in modified test files.
    for rel in changed_files {
        let lower = rel.to_ascii_lowercase();
        if !is_any_test_path(&lower) {
            continue;
        }
        let Some(base_text) = git.show_file_at_ref(base_sha, rel)? else {
            continue;
        };
        let Ok(head_text) = std::fs::read_to_string(repo_root.join(rel)) else {
            continue;
        };
        let before = count_assertions(&base_text);
        let after = count_assertions(&head_text);
        if after < before {
            push_advisory(
                advisories,
                cfg,
                "assertion_count_dropped",
                format!("Assertions in '{rel}' decreased from {before} to {after}."),
                Some(rel.clone()),
                None,
            );
        }
    }

    Ok(())
}

fn is_any_test_path(lower: &str) -> bool {
    is_python_test_path(lower)
        || lower.contains(".test.")
        || lower.contains(".spec.")
        || lower.ends_with("_test.go")
        || lower.ends_with("_test.rs")
        || lower.starts_with("tests/")
        || lower.contains("/tests/")
}

fn count_assertions(text: &str) -> usize {
    let re = Regex::new(
        r"\b(?:assert|assert_eq!|assert_ne!|assert!|expect\(|t\.(?:Fatal|Fatalf|Error|Errorf))\b",
    )
    .unwrap();
    re.find_iter(text).count()
}

fn validate_test_receipt(receipt: &TestReceipt, hard_blocks: &mut Vec<GateFinding>) {
    if !receipt.banned_flags.is_empty() {
        hard_blocks.push(GateFinding {
            rule_id: "banned_test_flags".into(),
            message: format!(
                "Banned test-skip or shell-bypass pattern in test_command: {}",
                receipt.banned_flags.join(", ")
            ),
            file: Some(".bellhop.toml".into()),
            line: None,
        });
        return;
    }

    if receipt.timed_out {
        hard_blocks.push(GateFinding {
            rule_id: "test_timeout".into(),
            message: format!("Test command timed out after {} ms.", receipt.duration_ms),
            file: None,
            line: None,
        });
        return;
    }

    if receipt.exit_code == 5 && receipt.runner == crate::test_normalizer::TestRunnerKind::Pytest {
        hard_blocks.push(GateFinding {
            rule_id: "zero_tests_collected".into(),
            message: "pytest exited with code 5 (zero tests collected).".into(),
            file: None,
            line: None,
        });
        return;
    }

    if receipt.exit_code != 0 {
        hard_blocks.push(GateFinding {
            rule_id: "test_execution_failed".into(),
            message: format!(
                "Host test command failed (exit {}): {}",
                receipt.exit_code, receipt.raw_excerpt
            ),
            file: None,
            line: None,
        });
        return;
    }

    if receipt.structured_proof && receipt.total == 0 {
        hard_blocks.push(GateFinding {
            rule_id: "zero_tests_collected".into(),
            message: "Test runner exited 0 with 0 tests collected.".into(),
            file: None,
            line: None,
        });
    }

    if receipt.runner == crate::test_normalizer::TestRunnerKind::Pytest && !receipt.probe_verified {
        hard_blocks.push(GateFinding {
            rule_id: "pytest_probe_unverified".into(),
            message: "Out-of-repo pytest nonce probe did not confirm test session execution.".into(),
            file: None,
            line: None,
        });
    }
}

fn verify_bugfix_fails_on_base(
    git: &GitRunner,
    repo_root: &Path,
    base_sha: &str,
    changed_files: &[String],
    base_cmd: &str,
    opts: &VerifyOptions,
    hard_blocks: &mut Vec<GateFinding>,
) -> Result<()> {
    let tmp = TempDir::new()?;
    let wt_dir = tmp.path().join("base-wt");
    let wt_str = wt_dir.to_string_lossy().into_owned();
    git.run_checked(&["worktree", "add", "--detach", &wt_str, base_sha])?;

    struct WorktreeGuard<'a> {
        git: &'a GitRunner,
        wt_str: String,
    }
    impl Drop for WorktreeGuard<'_> {
        fn drop(&mut self) {
            let _ = self
                .git
                .run_raw(&["worktree", "remove", "--force", &self.wt_str]);
            let _ = self.git.run_raw(&["worktree", "prune"]);
        }
    }
    let _guard = WorktreeGuard { git, wt_str };

    // Overlay changed test files from HEAD onto the temporary base worktree so
    // a bugfix PR adding a new regression test is evaluated against the base code.
    for rel in changed_files {
        let lower = rel.to_ascii_lowercase();
        if !is_any_test_path(&lower) {
            continue;
        }
        let src_file = repo_root.join(rel);
        let dst_file = wt_dir.join(rel);
        if src_file.is_file() {
            if let Some(parent) = dst_file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&src_file, &dst_file)?;
        }
    }

    let base_receipt = execute_and_normalize(
        &wt_dir,
        base_cmd,
        Some(Duration::from_secs(opts.timeout_secs)),
    )?;
    if base_receipt.is_valid_pass() {
        hard_blocks.push(GateFinding {
            rule_id: "bugfix_passed_on_base".into(),
            message: format!(
                "Bugfix check: `{base_cmd}` already passed on base commit {} — tests do not demonstrate failing before fix.",
                &base_sha[..base_sha.len().min(7)]
            ),
            file: None,
            line: None,
        });
    }
    Ok(())
}

fn push_advisory(
    advisories: &mut Vec<GateFinding>,
    cfg: &ProjectConfig,
    rule_id: &str,
    message: String,
    file: Option<String>,
    line: Option<usize>,
) {
    if cfg.muted_advisories.iter().any(|m| m == rule_id) {
        return;
    }
    advisories.push(GateFinding {
        rule_id: rule_id.to_string(),
        message,
        file,
        line,
    });
}

fn build_human_review_focus(changed_files: &[String], advisories: &[GateFinding]) -> Vec<String> {
    let mut focus = Vec::new();
    let sensitive: Vec<&String> = changed_files
        .iter()
        .filter(|f| {
            let l = f.to_ascii_lowercase();
            l.contains("auth")
                || l.contains("trust")
                || l.contains("security")
                || l.contains("verify")
                || l.contains("config")
        })
        .collect();
    if !sensitive.is_empty() {
        let preview: Vec<&str> = sensitive.iter().take(3).map(|s| s.as_str()).collect();
        focus.push(format!(
            "Security/policy surface touched ({}) — verify fail-closed edge cases manually.",
            preview.join(", ")
        ));
    }

    if advisories.iter().any(|a| a.rule_id == "assertion_count_dropped") {
        focus.push(
            "Test assertion count decreased — confirm deleted checks were intentionally retired."
                .to_string(),
        );
    }

    if changed_files.len() > 5 {
        focus.push(format!(
            "Multi-file change ({} files) — review the changed files list before keeping.",
            changed_files.len()
        ));
    }

    if focus.is_empty() && !changed_files.is_empty() {
        focus.push(format!(
            "Confirm intent in changed file(s): {}",
            changed_files
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    focus
}

fn record_unverified_audit(repo_root: &Path, report: &VerifyReport) -> Result<()> {
    let dir = repo_root.join(".bellhop");
    std::fs::create_dir_all(&dir)?;
    let log_path = dir.join("unverified-audit.jsonl");
    let mut file = OpenOptions::new().create(true).append(true).open(log_path)?;
    let entry = serde_json::json!({
        "status": "UNVERIFIED",
        "head_sha": report.head_sha,
        "reason": report.unverified_reason,
        "changed_files": report.changed_files,
        "hard_blocks_bypassed": report.hard_blocks.iter().map(|b| &b.rule_id).collect::<Vec<_>>(),
    });
    writeln!(file, "{}", serde_json::to_string(&entry).unwrap())?;
    Ok(())
}

fn emit_ci_outputs(report: &VerifyReport, sarif_out: Option<&Path>) -> Result<()> {
    if let Some(path) = sarif_out {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let sarif = build_sarif_json(report);
        std::fs::write(path, serde_json::to_string_pretty(&sarif).unwrap())?;
    }

    if let Ok(summary_path) = std::env::var("GITHUB_STEP_SUMMARY")
        && !summary_path.trim().is_empty()
        && let Ok(mut file) = OpenOptions::new().create(true).append(true).open(summary_path)
    {
        let _ = writeln!(file, "### bellhop-ai Truth Gate: {:?}", report.status);
        let _ = writeln!(file, "- **Verdict:** {}", report.headline);
        let _ = writeln!(file, "- **HEAD:** `{}`", report.head_sha);
        if let Some(rec) = &report.test_receipt {
            let _ = writeln!(
                file,
                "- **Tests:** total={}, passed={}, failed={}, skipped={} (`{:?}`)",
                rec.total, rec.passed, rec.failed, rec.skipped, rec.runner
            );
        }
        if !report.hard_blocks.is_empty() {
            let _ = writeln!(file, "\n#### Tier-1 Hard Blocks");
            for b in &report.hard_blocks {
                let _ = writeln!(file, "- `{}`: {}", b.rule_id, b.message);
            }
        }
        if !report.advisories.is_empty() {
            let _ = writeln!(file, "\n#### Tier-2 Advisories");
            for a in &report.advisories {
                let _ = writeln!(file, "- `{}`: {}", a.rule_id, a.message);
            }
        }
    }

    Ok(())
}

/// Build a SARIF 2.1.0 JSON document from a [`VerifyReport`].
pub fn build_sarif_json(report: &VerifyReport) -> serde_json::Value {
    let mut results = Vec::new();
    for b in &report.hard_blocks {
        results.push(sarif_result(b, "error"));
    }
    for a in &report.advisories {
        results.push(sarif_result(a, "warning"));
    }

    serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "bellhop-ai",
                    "semanticVersion": env!("CARGO_PKG_VERSION"),
                }
            },
            "results": results,
        }]
    })
}

fn sarif_result(f: &GateFinding, level: &str) -> serde_json::Value {
    let uri = f.file.as_deref().unwrap_or(".bellhop.toml");
    let start_line = f.line.unwrap_or(1);
    serde_json::json!({
        "ruleId": f.rule_id,
        "level": level,
        "message": { "text": f.message },
        "locations": [{
            "physicalLocation": {
                "artifactLocation": { "uri": uri },
                "region": { "startLine": start_line }
            }
        }]
    })
}
