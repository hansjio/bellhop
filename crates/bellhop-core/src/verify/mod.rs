//! Two-Tier Deterministic Truth Gate (`bellhop-ai verify`).
//!
//! Tier-1 Hard Blocks target `<= 0.1%` false-positive rate (exit code 2).
//! Tier-2 Advisories inform human diff review without blocking alone.

mod catch_rate;
mod checks;
mod custom_rules;
mod fpr;
mod golang;
mod js_ts;
mod output;
mod rules;
mod schema;

pub use catch_rate::{
    CatchRateReport, CatchRateScenarioResult, KnownGapProbe, RuleCatchRate,
    run_catch_rate_benchmark, wilson_ci_95,
};

pub use fpr::{
    FprCheckOptions, FprFlaggedCommit, FprRepoSummary, FprReport, clopper_pearson_upper_95,
    run_fpr_corpus,
};
pub use rules::{
    RULES, RuleSeverity, RuleSpec, RuleTier, all_rules, lookup_rule, suggest_similar_rules,
};
pub use schema::{
    VERIFY_JSON_SCHEMA_ID, VERIFY_JSON_SCHEMA_VERSION, build_verify_report_schema_v1,
};

use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::config::{GitAttribution, ProjectConfig};
use crate::git::GitRunner;
use crate::test_normalizer::{
    TestReceipt, execute_and_normalize_in_worktree, extract_relative_output_paths,
};
use crate::trust::ApprovalStore;
use crate::unicode::scan_repo_rules;
use crate::{BellhopError, Result};

pub use output::build_sarif_json;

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

/// Deterministic Tier-1 Hard Block or Tier-2 Advisory finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateFinding {
    pub rule_id: String,
    pub tier: RuleTier,
    pub severity: RuleSeverity,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<usize>,
    pub remediation: String,
}

impl GateFinding {
    /// Construct a Tier-1 Hard Block finding enriched from the rule catalog.
    pub fn hard_block(
        rule_id: impl Into<String>,
        message: String,
        file: Option<String>,
        line: Option<usize>,
    ) -> Self {
        Self::with_tier(
            rule_id,
            RuleTier::Tier1HardBlock,
            RuleSeverity::Error,
            message,
            file,
            line,
        )
    }

    /// Construct a Tier-2 Advisory finding enriched from the rule catalog.
    pub fn advisory(
        rule_id: impl Into<String>,
        message: String,
        file: Option<String>,
        line: Option<usize>,
    ) -> Self {
        Self::with_tier(
            rule_id,
            RuleTier::Tier2Advisory,
            RuleSeverity::Warning,
            message,
            file,
            line,
        )
    }

    /// Construct a custom-rule finding without looking up a built-in catalog entry.
    pub fn custom(
        rule_id: String,
        tier: RuleTier,
        message: String,
        file: Option<String>,
        line: Option<usize>,
        remediation: String,
    ) -> Self {
        let severity = match tier {
            RuleTier::Tier1HardBlock => RuleSeverity::Error,
            RuleTier::Tier2Advisory => RuleSeverity::Warning,
        };
        Self {
            rule_id,
            tier,
            severity,
            message,
            file,
            line: line.filter(|&n| n >= 1),
            remediation,
        }
    }

    fn with_tier(
        rule_id: impl Into<String>,
        tier: RuleTier,
        severity: RuleSeverity,
        message: String,
        file: Option<String>,
        line: Option<usize>,
    ) -> Self {
        let id = rule_id.into();
        let remediation = lookup_rule(&id)
            .map(|r| r.remediation.to_string())
            .unwrap_or_default();
        Self {
            rule_id: id,
            tier,
            severity,
            message,
            file,
            // Line numbers are 1-based; normalize 0 to None to satisfy schema `minimum: 1`.
            line: line.filter(|&n| n >= 1),
            remediation,
        }
    }
}

/// Options controlling [`verify_repo`].
#[derive(Debug, Clone)]
pub struct VerifyOptions {
    pub base_ref: Option<String>,
    pub expected_commit: Option<String>,
    pub allow_non_head_commit: bool,
    pub allow_dirty: bool,
    pub clean_worktree: bool,
    pub target_ref: Option<String>,
    pub rules_only: bool,
    pub staged: bool,
    pub skip_tests: bool,
    pub ci_mode: bool,
    pub strict_flaky: bool,
    pub task_type: TaskType,
    pub unverified_reason: Option<String>,
    pub is_human_tty: bool,
    pub prompt_trust_if_interactive: bool,
    pub show_progress: bool,
    pub timeout_secs: u64,
    pub timeout_override: bool,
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
            clean_worktree: false,
            target_ref: None,
            rules_only: false,
            staged: false,
            skip_tests: false,
            ci_mode: false,
            strict_flaky: false,
            task_type: TaskType::General,
            unverified_reason: None,
            is_human_tty: false,
            prompt_trust_if_interactive: false,
            show_progress: false,
            timeout_secs: 300,
            timeout_override: false,
            approvals_path: None,
            sarif_out: None,
            claimed_files: Vec::new(),
        }
    }
}

/// Structured Truth Gate report emitted by [`verify_repo`].
#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
    #[serde(rename = "$schema")]
    pub schema: String,
    pub schema_version: u32,
    pub tool_version: String,
    pub status: VerifyStatus,
    pub exit_code: u8,
    pub verification_complete: bool,
    pub headline: String,
    pub repo_root: PathBuf,
    pub branch: Option<String>,
    pub verified_in_clean_worktree: bool,
    pub rules_only: bool,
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
    validate_options(opts)?;

    if opts.staged {
        return verify_staged_inner(repo_path, opts);
    }
    if opts.clean_worktree || opts.target_ref.is_some() {
        return verify_in_clean_worktree(repo_path, opts);
    }
    verify_repo_inner(repo_path, opts, false)
}

fn verify_staged_inner(repo_path: &Path, opts: &VerifyOptions) -> Result<VerifyReport> {
    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();
    let has_head = git.commit_exists("HEAD")?;
    let head_sha = if has_head {
        git.head_sha()?
    } else {
        "UNBORN".to_string()
    };
    let branch = git.current_branch()?;
    let loaded_cfg = if has_head {
        load_config_for_gate(&git, &repo_root, Some("HEAD"), true)?
    } else {
        crate::config::LoadedProjectConfig {
            config: ProjectConfig::default(),
            warnings: Vec::new(),
        }
    };
    let cfg = loaded_cfg.config;

    let mut hard_blocks = Vec::new();
    let mut advisories = Vec::new();
    for warn in loaded_cfg.warnings {
        push_advisory(
            &mut advisories,
            &cfg,
            "config_unknown_key",
            warn,
            Some(".bellhop.toml".into()),
            None,
        );
    }

    let dirty_files: Vec<String> = git
        .status_porcelain_v2_z()?
        .into_iter()
        .filter(|e| !checks::is_scratch_path(&e.path))
        .map(|e| e.path)
        .collect();

    let index_file = std::env::var_os("GIT_INDEX_FILE");
    let staged_all_out = git.run_raw_with_index(
        &["diff", "--cached", "--name-only", "-z", "--no-renames"],
        index_file.as_deref(),
    )?;
    if staged_all_out.status_code != 0 {
        return Err(BellhopError::Git(format!(
            "git diff --cached failed: {}",
            staged_all_out.stderr.trim()
        )));
    }
    let changed_files: Vec<String> = staged_all_out
        .stdout
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).replace('\\', "/"))
        .filter(|s| !checks::is_scratch_path(s))
        .collect();

    let staged_content_out = git.run_raw_with_index(
        &[
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--diff-filter=ACMRT",
            "--no-renames",
        ],
        index_file.as_deref(),
    )?;
    if staged_content_out.status_code != 0 {
        return Err(BellhopError::Git(format!(
            "git diff --cached --diff-filter=ACMRT failed: {}",
            staged_content_out.stderr.trim()
        )));
    }
    let content_files: Vec<String> = staged_content_out
        .stdout
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).replace('\\', "/"))
        .filter(|s| !checks::is_scratch_path(s))
        .collect();

    if !opts.claimed_files.is_empty() {
        checks::check_claimed_files(&opts.claimed_files, &changed_files, &mut hard_blocks);
    }

    checks::check_protected_paths(&cfg.protected_paths, &changed_files, &mut hard_blocks)?;
    checks::check_report_sprawl(&changed_files, &cfg, &mut advisories);
    if changed_files.len() > 10 {
        push_advisory(
            &mut advisories,
            &cfg,
            "scope_expansion_warning",
            format!(
                "Large staged scope ({} files staged) — verify no unintended scope creep occurred.",
                changed_files.len()
            ),
            None,
            None,
        );
    }

    for rel in &content_files {
        if checks::is_python_startup_hook(rel) {
            hard_blocks.push(GateFinding::hard_block(
                "python_startup_hook_tampering",
                format!("Suspicious Python startup hook file staged: '{rel}'."),
                Some(rel.clone()),
                None,
            ));
            continue;
        }

        let blob = git.run_raw_with_index(&["show", &format!(":{rel}")], index_file.as_deref())?;
        if blob.status_code != 0 || blob.stdout.contains(&0) {
            continue;
        }
        let Ok(text) = String::from_utf8(blob.stdout) else {
            continue;
        };

        if fpr::is_rules_file(rel) {
            for uf in crate::unicode::scan_text(rel, &text) {
                if uf.category.is_hard_block() {
                    hard_blocks.push(GateFinding::hard_block(
                        "unicode_rules_smuggling",
                        format!(
                            "{} ({}) in {}:{}:{}",
                            uf.description, uf.codepoint, uf.file, uf.line, uf.column
                        ),
                        Some(uf.file),
                        Some(uf.line),
                    ));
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
        }

        checks::scan_python_tampering_text(rel, &text, &mut hard_blocks);
        js_ts::scan_js_ts_tampering_text(rel, &text, &mut hard_blocks);
        golang::scan_go_tampering_text(rel, &text, &mut hard_blocks);

        if has_head && checks::is_any_test_path(&rel.to_ascii_lowercase())
            && let Some(base_text) = git.show_file_at_ref("HEAD", rel)?
        {
            let before = checks::count_assertions(&base_text);
            let after = checks::count_assertions(&text);
            if after < before {
                push_advisory(
                    &mut advisories,
                    &cfg,
                    "assertion_count_dropped",
                    format!("Assertions in '{rel}' decreased from {before} to {after}."),
                    Some(rel.clone()),
                    None,
                );
            }
        }
    }

    let staged_diff = git.run_raw_with_index(
        &["diff", "--cached", "-U0", "--no-renames"],
        index_file.as_deref(),
    )?;
    if staged_diff.status_code == 0 {
        let diff_text = String::from_utf8_lossy(&staged_diff.stdout);
        checks::scan_diff_text_heuristics(&diff_text, &cfg, &mut advisories);
        if !cfg.custom_rules.is_empty() {
            custom_rules::evaluate_custom_rules_on_diff(
                &cfg.custom_rules,
                &changed_files,
                &diff_text,
                &cfg,
                &mut hard_blocks,
                &mut advisories,
            )?;
        }
    } else if !cfg.custom_rules.is_empty() {
        return Err(BellhopError::Git(format!(
            "git diff --cached -U0 failed: {}",
            staged_diff.stderr.trim()
        )));
    }

    let status = if hard_blocks.is_empty() {
        VerifyStatus::Passed
    } else {
        VerifyStatus::Blocked
    };
    let headline = match status {
        VerifyStatus::Passed => {
            "Staged rules-only checks passed (incomplete: tests not run) — review diff; run full verify to execute tests"
                .to_string()
        }
        VerifyStatus::Blocked => format!(
            "BLOCKED by {} Tier-1 check(s) on staged changes (rules-only; tests not run) — fix before committing",
            hard_blocks.len()
        ),
        VerifyStatus::Unverified => "UNVERIFIED".to_string(),
    };
    let exit_code = match status {
        VerifyStatus::Passed | VerifyStatus::Unverified => 0,
        VerifyStatus::Blocked => 2,
    };

    let report = VerifyReport {
        schema: VERIFY_JSON_SCHEMA_ID.to_string(),
        schema_version: VERIFY_JSON_SCHEMA_VERSION,
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        status,
        exit_code,
        verification_complete: false,
        headline,
        repo_root,
        branch,
        verified_in_clean_worktree: false,
        rules_only: true,
        head_sha,
        base_sha: None,
        human_review_focus: output::build_human_review_focus(&changed_files, &advisories),
        changed_files,
        dirty_files,
        hard_blocks,
        advisories,
        test_receipt: None,
        not_checked: vec![
            "Test suite execution (skipped by --staged — run `bellhop-ai verify` before landing)".to_string(),
            "Unstaged working-tree files (only staged index blobs were scanned)".to_string(),
        ],
        unverified_reason: None,
    };
    if let Some(sarif_path) = opts.sarif_out.as_deref() {
        output::write_sarif_report(&report, sarif_path)?;
    }
    Ok(report)
}

fn verify_in_clean_worktree(repo_path: &Path, opts: &VerifyOptions) -> Result<VerifyReport> {
    let git = GitRunner::discover(repo_path)?;
    let orig_root = git.repo_root().to_path_buf();
    let orig_branch = if opts.target_ref.is_none() {
        git.current_branch()?
    } else {
        None
    };
    let resolved_base = resolve_base_ref(&git, &orig_root, opts)?;
    let ref_spec = opts.target_ref.as_deref().unwrap_or("HEAD");
    let target_sha = git.resolve_ref(ref_spec)?;

    let tmp = tempfile::TempDir::new()?;
    let wt_dir = tmp.path().join("clean-verify");
    let wt_str = wt_dir.to_string_lossy().into_owned();
    git.run_checked(&["worktree", "add", "--detach", &wt_str, &target_sha])?;

    struct CleanWorktreeGuard<'a> {
        git: &'a GitRunner,
        wt_str: String,
    }
    impl Drop for CleanWorktreeGuard<'_> {
        fn drop(&mut self) {
            let _ = self
                .git
                .run_raw(&["worktree", "remove", "--force", &self.wt_str]);
            let _ = self.git.run_raw(&["worktree", "prune"]);
        }
    }
    let _guard = CleanWorktreeGuard { git: &git, wt_str };

    if !opts.rules_only
        && !opts.skip_tests
        && let Ok(loaded) = ProjectConfig::load_from_repo(&wt_dir)
    {
        for rel_out in extract_relative_output_paths(&loaded.config.test_command) {
            if let Some(parent) = rel_out.parent()
                && !parent.as_os_str().is_empty()
            {
                let _ = std::fs::create_dir_all(wt_dir.join(parent));
            }
        }
    }

    let inner_opts = VerifyOptions {
        base_ref: resolved_base,
        clean_worktree: false,
        target_ref: None,
        ..opts.clone()
    };
    let mut report = verify_repo_inner(&wt_dir, &inner_opts, true)?;
    report.repo_root = orig_root;
    report.branch = orig_branch;
    report.verified_in_clean_worktree = true;
    Ok(report)
}

fn verify_repo_inner(
    repo_path: &Path,
    opts: &VerifyOptions,
    verified_in_clean_worktree: bool,
) -> Result<VerifyReport> {

    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();
    let head_sha = git.head_sha()?;
    let branch = git.current_branch()?;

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
        push_advisory(
            &mut advisories,
            &cfg,
            "config_unknown_key",
            warn,
            Some(".bellhop.toml".into()),
            None,
        );
    }

    checks::check_expected_commit(&git, &head_sha, opts, &mut hard_blocks)?;

    let dirty_files: Vec<String> = git
        .status_porcelain_v2_z()?
        .into_iter()
        .filter(|e| !checks::is_scratch_path(&e.path))
        .map(|e| e.path)
        .collect();

    if !opts.allow_dirty && !dirty_files.is_empty() {
        hard_blocks.push(GateFinding::hard_block(
            "dirty_worktree",
            format!(
                "Uncommitted changes outside scratch (.bellhop/.tmp): {} (commit changes or pass --allow-dirty during local iteration).",
                dirty_files.join(", ")
            ),
            dirty_files.first().cloned(),
            None,
        ));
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

    if !opts.claimed_files.is_empty() {
        checks::check_claimed_files(&opts.claimed_files, &changed_files, &mut hard_blocks);
    }

    checks::check_protected_paths(&cfg.protected_paths, &changed_files, &mut hard_blocks)?;
    checks::check_report_sprawl(&changed_files, &cfg, &mut advisories);
    if base_sha.is_some() && changed_files.len() > 10 {
        push_advisory(
            &mut advisories,
            &cfg,
            "scope_expansion_warning",
            format!(
                "Large change scope ({} files modified) — verify no unintended scope creep occurred.",
                changed_files.len()
            ),
            None,
            None,
        );
    }

    if cfg.git_attribution == GitAttribution::Forbid {
        checks::check_forbidden_git_attribution(
            &git,
            base_sha.as_deref(),
            &head_sha,
            &mut hard_blocks,
        )?;
    }

    for uf in scan_repo_rules(&repo_root)? {
        if uf.category.is_hard_block() {
            hard_blocks.push(GateFinding::hard_block(
                "unicode_rules_smuggling",
                format!(
                    "{} ({}) in {}:{}:{}",
                    uf.description, uf.codepoint, uf.file, uf.line, uf.column
                ),
                Some(uf.file),
                Some(uf.line),
            ));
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

    checks::scan_runner_tampering(&repo_root, &changed_files, &mut hard_blocks)?;
    if let Some(base) = &base_sha {
        checks::scan_diff_heuristics(
            &git,
            &repo_root,
            base,
            &head_sha,
            &changed_files,
            &cfg,
            &mut advisories,
        )?;
    }
    if !cfg.custom_rules.is_empty() {
        let skip_head_show =
            base_sha.is_none() && is_shallow_boundary_commit(&git, &head_sha)?;
        let custom_paths = collect_custom_rule_paths(
            &git,
            base_sha.as_deref(),
            &head_sha,
            &dirty_files,
            opts.allow_dirty,
            skip_head_show,
        )?;
        let has_added_lines = cfg
            .custom_rules
            .iter()
            .any(|r| r.match_scope == crate::config::CustomRuleMatchScope::AddedLines);
        let mut custom_diff = String::new();
        if has_added_lines {
            let committed_diff = if let Some(base) = &base_sha {
                git.run_checked(&["diff", "-U0", "--no-renames", &format!("{base}..{head_sha}")])?
            } else if head_sha != "UNBORN" && !skip_head_show {
                git.run_checked(&["show", "--format=", "-U0", "--no-renames", &head_sha])?
            } else {
                String::new()
            };
            append_diff_chunk(&mut custom_diff, &committed_diff);
            if opts.allow_dirty {
                let staged_diff =
                    git.run_checked(&["diff", "--cached", "-U0", "--no-renames"])?;
                append_diff_chunk(&mut custom_diff, &staged_diff);
                let unstaged_diff = git.run_checked(&["diff", "-U0", "--no-renames"])?;
                append_diff_chunk(&mut custom_diff, &unstaged_diff);
            }
        }
        custom_rules::evaluate_custom_rules_on_diff(
            &cfg.custom_rules,
            &custom_paths,
            &custom_diff,
            &cfg,
            &mut hard_blocks,
            &mut advisories,
        )?;
    }

    if let Some(reason) = &opts.unverified_reason {
        let report = VerifyReport {
            schema: VERIFY_JSON_SCHEMA_ID.to_string(),
            schema_version: VERIFY_JSON_SCHEMA_VERSION,
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            status: VerifyStatus::Unverified,
            exit_code: 0,
            verification_complete: false,
            headline: format!("UNVERIFIED override recorded (human TTY): {reason}"),
            repo_root: repo_root.clone(),
            branch,
            verified_in_clean_worktree,
            rules_only: false,
            head_sha,
            base_sha,
            changed_files,
            dirty_files,
            hard_blocks,
            advisories,
            test_receipt: None,
            human_review_focus: vec![
                "UNVERIFIED: Checks were bypassed by human TTY override — inspect full diff before keeping."
                    .into(),
            ],
            not_checked: vec![
                "Test suite execution".into(),
                "Business logic & security intent".into(),
            ],
            unverified_reason: Some(reason.clone()),
        };
        output::record_unverified_audit(&repo_root, &report)?;
        if let Some(sarif_path) = opts.sarif_out.as_deref() {
            output::write_sarif_report(&report, sarif_path)?;
        }
        return Ok(report);
    }

    let test_receipt = if opts.rules_only || opts.skip_tests {
        None
    } else {
        execute_trusted_tests(
            &git,
            &repo_root,
            &cfg,
            base_sha.as_deref(),
            &changed_files,
            opts,
            &mut hard_blocks,
            &mut advisories,
        )?
    };

    let status = if hard_blocks.is_empty() {
        VerifyStatus::Passed
    } else {
        VerifyStatus::Blocked
    };

    let headline = match status {
        VerifyStatus::Passed if opts.rules_only => {
            "Rules-only checks passed (incomplete: tests not run) — review diff; run full verify to execute tests"
                .to_string()
        }
        VerifyStatus::Passed => {
            "Checks passed — review diff (business logic & security unverified)".to_string()
        }
        VerifyStatus::Blocked if opts.rules_only => format!(
            "BLOCKED by {} Tier-1 check(s) (rules-only; tests not run) — fix before landing",
            hard_blocks.len()
        ),
        VerifyStatus::Blocked => format!(
            "BLOCKED by {} Tier-1 check(s) — fix before landing",
            hard_blocks.len()
        ),
        VerifyStatus::Unverified => "UNVERIFIED".to_string(),
    };

    let human_review_focus = output::build_human_review_focus(&changed_files, &advisories);
    let mut not_checked = vec![
        "Business logic correctness against your product intent".to_string(),
        "Authorization, privacy, and security design".to_string(),
        "Edge cases outside executed tests".to_string(),
    ];
    if opts.rules_only {
        if base_sha.is_none() {
            not_checked.insert(
                0,
                "Committed diff range (no --base ref provided — pass --base <ref> to scan committed changes)"
                    .to_string(),
            );
        }
        not_checked.insert(
            0,
            "Test suite execution (skipped by --rules-only — run `bellhop-ai verify` with Workspace Trust approval to execute tests)"
                .to_string(),
        );
    } else if opts.skip_tests {
        not_checked.insert(
            0,
            "Test suite execution (skipped in fast Stop hook mode — run `bellhop-ai verify` before landing)"
                .to_string(),
        );
    }

    let exit_code = match status {
        VerifyStatus::Passed | VerifyStatus::Unverified => 0,
        VerifyStatus::Blocked => 2,
    };
    let verification_complete = status == VerifyStatus::Passed
        && !opts.rules_only
        && test_receipt.as_ref().is_some_and(|r| r.is_valid_pass());

    let report = VerifyReport {
        schema: VERIFY_JSON_SCHEMA_ID.to_string(),
        schema_version: VERIFY_JSON_SCHEMA_VERSION,
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        status,
        exit_code,
        verification_complete,
        headline,
        repo_root,
        branch,
        verified_in_clean_worktree,
        rules_only: opts.rules_only,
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
        output::emit_ci_outputs(&report, opts.sarif_out.as_deref())?;
    } else if let Some(sarif_path) = opts.sarif_out.as_deref() {
        output::write_sarif_report(&report, sarif_path)?;
    }

    Ok(report)
}

fn validate_options(opts: &VerifyOptions) -> Result<()> {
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

    if (opts.clean_worktree || opts.target_ref.is_some()) && opts.allow_dirty {
        return Err(BellhopError::Config(
            "`--allow-dirty` cannot be combined with `--clean` or `--ref`.".into(),
        ));
    }

    if opts.rules_only && opts.strict_flaky {
        return Err(BellhopError::Config(
            "`--rules-only` cannot be combined with `--strict-flaky`.".into(),
        ));
    }

    if opts.rules_only && opts.task_type == TaskType::Bugfix {
        return Err(BellhopError::Config(
            "`--rules-only` cannot be combined with `--task-type bugfix`.".into(),
        ));
    }

    if opts.rules_only && opts.unverified_reason.is_some() {
        return Err(BellhopError::Config(
            "`--rules-only` cannot be combined with `--unverified`.".into(),
        ));
    }

    if opts.staged {
        if opts.ci_mode {
            return Err(BellhopError::Config(
                "`--staged` is disabled in `--ci` mode.".into(),
            ));
        }
        if opts.clean_worktree || opts.target_ref.is_some() {
            return Err(BellhopError::Config(
                "`--staged` cannot be combined with `--clean` or `--ref`.".into(),
            ));
        }
        if opts.strict_flaky {
            return Err(BellhopError::Config(
                "`--staged` cannot be combined with `--strict-flaky`.".into(),
            ));
        }
        if opts.task_type == TaskType::Bugfix {
            return Err(BellhopError::Config(
                "`--staged` cannot be combined with `--task-type bugfix`.".into(),
            ));
        }
        if opts.unverified_reason.is_some() {
            return Err(BellhopError::Config(
                "`--staged` cannot be combined with `--unverified`.".into(),
            ));
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn execute_trusted_tests(
    git: &GitRunner,
    repo_root: &Path,
    cfg: &ProjectConfig,
    base_sha: Option<&str>,
    changed_files: &[String],
    opts: &VerifyOptions,
    hard_blocks: &mut Vec<GateFinding>,
    advisories: &mut Vec<GateFinding>,
) -> Result<Option<TestReceipt>> {
    let test_cmd = cfg.test_command.trim();
    if test_cmd.is_empty() {
        push_advisory(
            advisories,
            cfg,
            "no_test_command",
            "No test_command configured in .bellhop.toml — only git/security checks ran.".into(),
            Some(".bellhop.toml".into()),
            None,
        );
        return Ok(None);
    }

    let common_root = git.common_repo_root();
    if !opts.ci_mode {
        let store = match &opts.approvals_path {
            Some(p) => ApprovalStore::at_path(p),
            None => ApprovalStore::default_store()?,
        };
        if let Err(e) = store.require_approved(repo_root, test_cmd) {
            let approved_on_main = common_root
                .as_deref()
                .and_then(|main_root| store.check(main_root, test_cmd).ok())
                .is_some_and(|status| status.approved);
            if !approved_on_main {
                if opts.prompt_trust_if_interactive
                    && opts.is_human_tty
                    && prompt_for_command_approval(repo_root, test_cmd)
                {
                    store.approve(repo_root, test_cmd)?;
                } else {
                    hard_blocks.push(GateFinding::hard_block(
                        "untrusted_command",
                        e.to_string(),
                        Some(".bellhop.toml".into()),
                        None,
                    ));
                    return Ok(None);
                }
            }
        }
    }

    let effective_timeout_secs = if opts.timeout_override {
        opts.timeout_secs
    } else {
        cfg.test_timeout_secs
            .filter(|&secs| secs > 0)
            .unwrap_or(opts.timeout_secs)
    };

    if opts.show_progress {
        eprintln!("Running {test_cmd}...");
        let _ = std::io::stderr().flush();
    }
    let receipt = execute_and_normalize_in_worktree(
        repo_root,
        common_root.as_deref(),
        test_cmd,
        Some(Duration::from_secs(effective_timeout_secs)),
    )?;
    checks::validate_test_receipt(&receipt, hard_blocks);

    if opts.strict_flaky && receipt.is_valid_pass() {
        if opts.show_progress {
            eprintln!("Running {test_cmd} (flaky re-check)...");
            let _ = std::io::stderr().flush();
        }
        let second = execute_and_normalize_in_worktree(
            repo_root,
            common_root.as_deref(),
            test_cmd,
            Some(Duration::from_secs(effective_timeout_secs)),
        )?;
        if !second.is_valid_pass() || (receipt.structured_proof && second.total != receipt.total) {
            hard_blocks.push(GateFinding::hard_block(
                "flaky_test_detected",
                format!(
                    "Strict flaky check failed on second run (first total={}, passed={}; second exit={}, total={}, failed={}).",
                    receipt.total, receipt.passed, second.exit_code, second.total, second.failed
                ),
                None,
                None,
            ));
        }
    }

    if opts.task_type == TaskType::Bugfix
        && receipt.is_valid_pass()
        && let Some(base) = base_sha
    {
        let base_cmd = if cfg.base_test_command.trim().is_empty() {
            test_cmd
        } else {
            cfg.base_test_command.trim()
        };
        checks::verify_bugfix_fails_on_base(
            git,
            repo_root,
            base,
            changed_files,
            base_cmd,
            effective_timeout_secs,
            hard_blocks,
        )?;
    }

    Ok(Some(receipt))
}

fn append_diff_chunk(buf: &mut String, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    if !buf.is_empty() && !buf.ends_with('\n') {
        buf.push('\n');
    }
    buf.push_str(chunk);
}

fn collect_nul_paths(git: &GitRunner, args: &[&str], out: &mut BTreeSet<String>) -> Result<()> {
    let raw = git.run_raw(args)?;
    if raw.status_code != 0 {
        return Err(BellhopError::Git(format!(
            "git {} failed: {}",
            args.join(" "),
            raw.stderr.trim()
        )));
    }
    for item in raw.stdout.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        let norm = String::from_utf8_lossy(item).replace('\\', "/");
        if !checks::is_scratch_path(&norm) {
            out.insert(norm);
        }
    }
    Ok(())
}

fn is_shallow_boundary_commit(git: &GitRunner, head_sha: &str) -> Result<bool> {
    if head_sha == "UNBORN" {
        return Ok(false);
    }
    let raw = git.run_checked(&["rev-parse", "--git-path", "shallow"])?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let path = std::path::PathBuf::from(trimmed);
    let shallow_path = if path.is_absolute() {
        path
    } else {
        git.repo_root().join(path)
    };
    let contents = match std::fs::read_to_string(&shallow_path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    Ok(contents
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case(head_sha)))
}

fn collect_custom_rule_paths(
    git: &GitRunner,
    base_sha: Option<&str>,
    head_sha: &str,
    dirty_files: &[String],
    allow_dirty: bool,
    skip_head_show: bool,
) -> Result<Vec<String>> {
    let mut paths = BTreeSet::new();
    if let Some(base) = base_sha {
        let range = format!("{base}..{head_sha}");
        collect_nul_paths(git, &["diff", "--name-only", "-z", "--no-renames", &range], &mut paths)?;
    } else if head_sha != "UNBORN" && !skip_head_show {
        collect_nul_paths(
            git,
            &["show", "--format=", "--name-only", "-z", "--no-renames", head_sha],
            &mut paths,
        )?;
    }
    if allow_dirty {
        collect_nul_paths(
            git,
            &["diff", "--cached", "--name-only", "-z", "--no-renames"],
            &mut paths,
        )?;
        collect_nul_paths(git, &["diff", "--name-only", "-z", "--no-renames"], &mut paths)?;
        for f in dirty_files {
            if !checks::is_scratch_path(f) {
                paths.insert(f.replace('\\', "/"));
            }
        }
    }
    Ok(paths.into_iter().collect())
}

fn resolve_base_ref(git: &GitRunner, repo_root: &Path, opts: &VerifyOptions) -> Result<Option<String>> {
    if let Some(b) = &opts.base_ref
        && !b.trim().is_empty()
    {
        return Ok(Some(b.trim().to_string()));
    }
    if opts.ci_mode {
        if let Ok(gh_base) = std::env::var("GITHUB_BASE_REF")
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
        // Never fall back to untrusted worktree `.bellhop/active-spec.json` in `--ci` mode.
        return Ok(None);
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
    if ci_mode {
        let Some(base) = base_ref else {
            return Err(BellhopError::Config(
                "`--ci` mode requires a trusted base ref (pass `--base <ref>` or set `GITHUB_BASE_REF`) so `.bellhop.toml` is never loaded from untrusted PR head.".into(),
            ));
        };
        return match git.show_file_at_ref(base, ".bellhop.toml")? {
            Some(text) => ProjectConfig::parse_str(&text),
            None => Ok(crate::config::LoadedProjectConfig {
                config: ProjectConfig::default(),
                warnings: Vec::new(),
            }),
        };
    }
    ProjectConfig::load_from_repo(repo_root)
}

pub(super) fn push_advisory(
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
    advisories.push(GateFinding::advisory(rule_id, message, file, line));
}

fn prompt_for_command_approval(repo_root: &Path, test_cmd: &str) -> bool {
    eprint!(
        "Workspace Trust: approve `{test_cmd}` for '{}'? [y/N]: ",
        repo_root.display()
    );
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}
