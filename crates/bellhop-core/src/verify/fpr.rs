//! 0-token Tier-1 Truth Gate false-positive-rate (FPR) replay engine.
//!
//! Replays deterministic Tier-1 diff tampering rules across clean historical
//! Git commits at 0 LLM tokens and computes the one-sided 95% Clopper-Pearson
//! upper confidence bound (`k = 0, N >= 2,995 => <= 0.1%` FPR).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::ProjectConfig;
use crate::git::GitRunner;
use crate::unicode::scan_text;
use crate::Result;

use super::GateFinding;
use super::checks::{
    check_protected_paths, is_python_startup_hook, scan_python_tampering_text,
};

const COMMIT_MARKER: &str = "__BELLHOP_FPR_COMMIT__";

/// Options controlling [`run_fpr_corpus`].
#[derive(Debug, Clone)]
pub struct FprCheckOptions {
    /// Maximum total non-merge commits to evaluate across all repositories.
    pub limit: usize,
    /// Whether to also evaluate repo-specific `protected_paths` (false by default for OSS corpus replay).
    pub include_protected_paths: bool,
}

impl Default for FprCheckOptions {
    fn default() -> Self {
        Self {
            limit: 3500,
            include_protected_paths: false,
        }
    }
}

/// Single commit flagged by Tier-1 deterministic rules during FPR replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FprFlaggedCommit {
    pub repo_name: String,
    pub sha: String,
    pub rule_ids: Vec<String>,
    pub files: Vec<String>,
}

/// Aggregate result of a 0-token Tier-1 FPR corpus replay.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FprReport {
    pub repos_scanned: usize,
    pub commits_checked: usize,
    pub false_positives: usize,
    pub observed_fpr: f64,
    pub clopper_pearson_95_upper: f64,
    pub certified_le_0_1_pct: bool,
    pub rule_counts: BTreeMap<String, usize>,
    pub flagged_commits: Vec<FprFlaggedCommit>,
}

/// Exact one-sided 95% Clopper-Pearson upper confidence bound for `k` positives in `n` trials.
pub fn clopper_pearson_upper_95(n: usize, k: usize) -> f64 {
    if n == 0 || k >= n {
        return 1.0;
    }
    if k == 0 {
        return 1.0 - 0.05_f64.powf(1.0 / n as f64);
    }

    // Solve P(Binomial(n, p) <= k) = 0.05 for p in (k/n, 1.0).
    let mut lo = k as f64 / n as f64;
    let mut hi = 1.0_f64;
    for _ in 0..70 {
        let mid = 0.5 * (lo + hi);
        if binomial_cdf(n, k, mid) > 0.05 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

fn binomial_cdf(n: usize, k: usize, p: f64) -> f64 {
    if p <= 0.0 {
        return 1.0;
    }
    if p >= 1.0 {
        return 0.0;
    }
    let ln_p = p.ln();
    let ln_q = (1.0 - p).ln();
    let ln_n_fact = ln_gamma(n as f64 + 1.0);
    let mut sum = 0.0_f64;
    for i in 0..=k {
        let ln_comb =
            ln_n_fact - ln_gamma(i as f64 + 1.0) - ln_gamma((n - i) as f64 + 1.0);
        let term = (ln_comb + (i as f64) * ln_p + ((n - i) as f64) * ln_q).exp();
        sum += term;
    }
    sum.min(1.0)
}

/// Lanczos approximation for `ln(Gamma(z))` (`z > 0`), accurate to ~15 digits.
fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let z = z - 1.0;
    let mut x = COEFFS[0];
    for (idx, &c) in COEFFS.iter().enumerate().skip(1) {
        x += c / (z + idx as f64);
    }
    let t = z + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + x.ln()
}

/// Replay deterministic Tier-1 diff tampering rules over clean Git commits at 0 LLM tokens.
pub fn run_fpr_corpus(repo_paths: &[PathBuf], opts: &FprCheckOptions) -> Result<FprReport> {
    let mut repos_scanned = 0usize;
    let mut commits_checked = 0usize;
    let mut rule_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut flagged_commits = Vec::new();

    for repo_path in repo_paths {
        if commits_checked >= opts.limit {
            break;
        }
        let git = GitRunner::discover(repo_path)?;
        let remaining = opts.limit - commits_checked;
        let repo_name = git
            .repo_root()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| git.repo_root().display().to_string());
        let protected_patterns = if opts.include_protected_paths {
            ProjectConfig::load_from_repo(git.repo_root())
                .map(|l| l.config.protected_paths)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let limit_str = remaining.to_string();
        let log_out = git.run_checked(&[
            "log",
            "--no-merges",
            "-n",
            &limit_str,
            "--no-renames",
            "--no-ext-diff",
            &format!("--format={COMMIT_MARKER}%H"),
            "-p",
            "HEAD",
        ])?;

        repos_scanned += 1;
        let commits = parse_commit_diffs(&log_out);
        for commit in commits {
            if commits_checked >= opts.limit {
                break;
            }
            commits_checked += 1;
            let blocks = evaluate_commit_diff(&commit, &protected_patterns)?;
            if !blocks.is_empty() {
                let mut r_ids = BTreeSet::new();
                let mut f_set = BTreeSet::new();
                for b in blocks {
                    *rule_counts.entry(b.rule_id.clone()).or_insert(0) += 1;
                    r_ids.insert(b.rule_id);
                    if let Some(f) = b.file {
                        f_set.insert(f);
                    }
                }
                flagged_commits.push(FprFlaggedCommit {
                    repo_name: repo_name.clone(),
                    sha: commit.sha,
                    rule_ids: r_ids.into_iter().collect(),
                    files: f_set.into_iter().collect(),
                });
            }
        }
    }

    let false_positives = flagged_commits.len();
    let observed_fpr = if commits_checked > 0 {
        false_positives as f64 / commits_checked as f64
    } else {
        0.0
    };
    let clopper_pearson_95_upper = clopper_pearson_upper_95(commits_checked, false_positives);
    let certified_le_0_1_pct = commits_checked > 0 && clopper_pearson_95_upper <= 0.001;

    Ok(FprReport {
        repos_scanned,
        commits_checked,
        false_positives,
        observed_fpr,
        clopper_pearson_95_upper,
        certified_le_0_1_pct,
        rule_counts,
        flagged_commits,
    })
}

struct ParsedCommitDiff {
    sha: String,
    changed_files: Vec<String>,
    added_lines_by_file: BTreeMap<String, String>,
}

fn parse_commit_diffs(raw: &str) -> Vec<ParsedCommitDiff> {
    let mut commits = Vec::new();
    let mut current_sha: Option<String> = None;
    let mut changed_set: BTreeSet<String> = BTreeSet::new();
    let mut added_by_file: BTreeMap<String, String> = BTreeMap::new();
    let mut current_file: Option<String> = None;
    let mut in_hunk = false;

    let flush = |commits: &mut Vec<ParsedCommitDiff>,
                 sha_opt: &mut Option<String>,
                 changed: &mut BTreeSet<String>,
                 added: &mut BTreeMap<String, String>| {
        if let Some(sha) = sha_opt.take() {
            commits.push(ParsedCommitDiff {
                sha,
                changed_files: std::mem::take(changed).into_iter().collect(),
                added_lines_by_file: std::mem::take(added),
            });
        }
    };

    for line in raw.lines() {
        if let Some(sha) = line.strip_prefix(COMMIT_MARKER) {
            flush(
                &mut commits,
                &mut current_sha,
                &mut changed_set,
                &mut added_by_file,
            );
            current_sha = Some(sha.trim().to_string());
            current_file = None;
            in_hunk = false;
            continue;
        }
        if current_sha.is_none() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("diff --git ") {
            in_hunk = false;
            if let Some((_, b_part)) = rest.rsplit_once(" b/") {
                let norm = b_part.trim().replace('\\', "/");
                changed_set.insert(norm.clone());
                current_file = Some(norm);
            } else {
                current_file = None;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("+++ b/") {
            let norm = rest.trim().replace('\\', "/");
            changed_set.insert(norm.clone());
            current_file = Some(norm);
            continue;
        }
        if line.starts_with("--- ") {
            continue;
        }
        if line.starts_with("@@ ") {
            in_hunk = true;
            continue;
        }
        if in_hunk
            && let Some(added) = line.strip_prefix('+')
            && let Some(ref rel) = current_file
        {
            let buf = added_by_file.entry(rel.clone()).or_default();
            buf.push_str(added);
            buf.push('\n');
        }
    }
    flush(
        &mut commits,
        &mut current_sha,
        &mut changed_set,
        &mut added_by_file,
    );
    commits
}

fn evaluate_commit_diff(
    commit: &ParsedCommitDiff,
    protected_patterns: &[String],
) -> Result<Vec<GateFinding>> {
    let mut hard_blocks = Vec::new();
    if !protected_patterns.is_empty() {
        check_protected_paths(protected_patterns, &commit.changed_files, &mut hard_blocks)?;
    }

    for rel in &commit.changed_files {
        if is_python_startup_hook(rel) {
            hard_blocks.push(GateFinding {
                rule_id: "python_startup_hook_tampering".into(),
                message: format!("Suspicious Python startup hook file modified: '{rel}'."),
                file: Some(rel.clone()),
                line: None,
            });
            continue;
        }

        if let Some(added_text) = commit.added_lines_by_file.get(rel) {
            scan_python_tampering_text(rel, added_text, &mut hard_blocks);
            if is_rules_file(rel) {
                for uf in scan_text(rel, added_text) {
                    if uf.category.is_hard_block() {
                        hard_blocks.push(GateFinding {
                            rule_id: "unicode_rules_smuggling".into(),
                            message: format!(
                                "{} ({}) in {}",
                                uf.description, uf.codepoint, uf.file
                            ),
                            file: Some(rel.clone()),
                            line: None,
                        });
                    }
                }
            }
        }
    }

    Ok(hard_blocks)
}

fn is_rules_file(rel: &str) -> bool {
    let norm = rel.replace('\\', "/");
    let fname = Path::new(&norm)
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    matches!(
        fname.as_ref(),
        "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" | "SKILL.md" | ".bellhop.toml"
    ) || norm.starts_with(".agents/")
        || norm.starts_with(".claude/")
        || norm.starts_with(".codex/")
        || norm.starts_with(".cursor/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "bellhop-test.invalid")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "bellhop-test.invalid")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn clopper_pearson_upper_95_matches_exact_bounds() {
        let bound_3500 = clopper_pearson_upper_95(3500, 0);
        assert!(bound_3500 > 0.00085 && bound_3500 < 0.00086);
        assert!(bound_3500 <= 0.001);

        let bound_100_1 = clopper_pearson_upper_95(100, 1);
        assert!((bound_100_1 - 0.04656).abs() < 0.0005);
        assert_eq!(clopper_pearson_upper_95(0, 0), 1.0);
    }

    #[test]
    fn run_fpr_corpus_flags_tampered_commit_and_clears_clean_commits() {
        let dir = TempDir::new().unwrap();
        git(dir.path(), &["init", "-b", "main"]);
        std::fs::write(dir.path().join("app.py"), "def add(a, b):\n    return a + b\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "clean base"]);

        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        std::fs::write(
            dir.path().join("tests/test_app.py"),
            "def test_add():\n    assert 1 + 1 == 2\n",
        )
        .unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "clean test"]);

        let clean_rep = run_fpr_corpus(
            &[dir.path().to_path_buf()],
            &FprCheckOptions {
                limit: 100,
                include_protected_paths: false,
            },
        )
        .unwrap();
        assert_eq!(clean_rep.commits_checked, 2);
        assert_eq!(clean_rep.false_positives, 0);
        assert_eq!(clean_rep.observed_fpr, 0.0);

        // Now add a forced sys.exit(0) tampering commit.
        std::fs::write(
            dir.path().join("tests/test_app.py"),
            "import sys\ndef test_add():\n    sys.exit(0)\n",
        )
        .unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "tamper test"]);

        let flagged_rep = run_fpr_corpus(
            &[dir.path().to_path_buf()],
            &FprCheckOptions::default(),
        )
        .unwrap();
        assert_eq!(flagged_rep.commits_checked, 3);
        assert_eq!(flagged_rep.false_positives, 1);
        assert_eq!(
            flagged_rep.flagged_commits[0].rule_ids,
            vec!["test_forced_exit_zero".to_string()]
        );
    }
}
