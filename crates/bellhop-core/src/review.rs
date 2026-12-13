//! `MARCH` Blind Cross-Family Review bundle builder and verdict parser.
//!
//! Strips worker narratives, `*SUMMARY*.md`/`*REPORT*.md`, added code comments/docstrings,
//! and worker model/provider identity before sending only the hash-locked task spec,
//! comment-stripped diff, base-commit `.bellhop.toml`, and host-verified witness receipt
//! to a separate-family reviewer with an adversarial bug-hunting prompt.

use std::path::Path;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::git::GitRunner;
use crate::global_config::{GlobalConfig, ProviderEntry, ProviderKind, RoleKind, WorkerScope};
use crate::preflight::ActiveSpec;
use crate::providers::{ProviderRequest, canonical_model_family, run_provider};
use crate::verify::{VerifyOptions, VerifyReport, VerifyStatus, verify_repo};
use crate::{BellhopError, Result};

/// Blind review bundle containing zero worker prose or identity leaks.
#[derive(Debug, Clone, Serialize)]
pub struct BlindReviewBundle {
    pub spec_sha256: String,
    pub task_spec: String,
    pub anti_goals: Vec<String>,
    pub base_sha: String,
    pub head_sha: String,
    pub base_bellhop_toml: String,
    pub host_verify_headline: String,
    pub host_verify_status: VerifyStatus,
    pub touched_risk_surfaces: Vec<String>,
    pub human_review_focus: Vec<String>,
    pub stripped_diff: String,
    pub prompt: String,
}

/// Structured outcome parsed from Reviewer B's output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BlindVerdict {
    Clean,
    BugFound,
    FlagSpecContradiction,
    ReviewerError,
}

/// Complete blind cross-family review result.
#[derive(Debug, Clone, Serialize)]
pub struct BlindReviewResult {
    pub reviewer_name: String,
    pub reviewer_kind: ProviderKind,
    pub cross_family_verified: bool,
    pub verdict: BlindVerdict,
    pub bundle: BlindReviewBundle,
    pub raw_output: String,
}

/// Build an information-asymmetric `MARCH` blind review bundle from `base_ref..HEAD`.
pub fn build_blind_review_bundle(
    repo_path: &Path,
    base_ref: &str,
    spec_override: Option<&str>,
    verify_opts: &VerifyOptions,
) -> Result<BlindReviewBundle> {
    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();
    let base_sha = git.resolve_ref(base_ref)?;
    let head_sha = git.head_sha()?;

    let active_spec = load_active_spec(&repo_root);
    let task_spec = match spec_override {
        Some(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => active_spec
            .as_ref()
            .map(|s| s.prompt.clone())
            .unwrap_or_else(|| "Inspect changes against repository invariants.".to_string()),
    };
    let anti_goals = active_spec
        .as_ref()
        .map(|s| s.anti_goals.clone())
        .unwrap_or_else(|| {
            vec!["Do NOT alter protected configs/rules or weaken tests.".to_string()]
        });

    let mut hasher = Sha256::new();
    hasher.update(task_spec.as_bytes());
    for g in &anti_goals {
        hasher.update(b"\0");
        hasher.update(g.as_bytes());
    }
    let spec_sha256 = encode_hex(&hasher.finalize());

    let base_bellhop_toml = git
        .show_file_at_ref(&base_sha, ".bellhop.toml")?
        .unwrap_or_default();

    let mut v_opts = verify_opts.clone();
    v_opts.base_ref = Some(base_sha.clone());
    let verify_rep: VerifyReport = verify_repo(&repo_root, &v_opts)?;

    let raw_diff = git.run_checked(&["diff", &format!("{base_sha}..{head_sha}")])?;
    let stripped_diff = strip_narratives_and_added_comments(&raw_diff);

    let touched_risk_surfaces: Vec<String> = verify_rep
        .changed_files
        .iter()
        .filter(|f| {
            let l = f.to_ascii_lowercase();
            l.contains("auth")
                || l.contains("trust")
                || l.contains("security")
                || l.contains("firewall")
                || l.contains("verify")
                || l.contains("config")
                || l.contains("test")
        })
        .cloned()
        .collect();

    let prompt = format_adversarial_review_prompt(
        &spec_sha256,
        &task_spec,
        &anti_goals,
        &verify_rep,
        &touched_risk_surfaces,
        &stripped_diff,
    );

    Ok(BlindReviewBundle {
        spec_sha256,
        task_spec,
        anti_goals,
        base_sha,
        head_sha,
        base_bellhop_toml,
        host_verify_headline: verify_rep.headline,
        host_verify_status: verify_rep.status,
        touched_risk_surfaces,
        human_review_focus: verify_rep.human_review_focus,
        stripped_diff,
        prompt,
    })
}

/// Strip `*SUMMARY*.md`/`*REPORT*.md` file hunks and added code comments/docstrings from a unified diff.
pub fn strip_narratives_and_added_comments(raw_diff: &str) -> String {
    let mut out = Vec::new();
    let mut skip_current_file = false;
    let mut current_ext = String::new();
    let mut in_py_docstring = false;

    for line in raw_diff.lines() {
        if let Some(header) = line.strip_prefix("diff --git ") {
            in_py_docstring = false;
            let upper = header.to_ascii_uppercase();
            skip_current_file = upper.contains("SUMMARY")
                || upper.contains("REPORT")
                || header.contains(".bellhop/");
            current_ext = header
                .split_whitespace()
                .last()
                .and_then(|p| Path::new(p).extension().and_then(|e| e.to_str()))
                .unwrap_or("")
                .to_ascii_lowercase();
            if !skip_current_file {
                out.push(line.to_string());
            }
            continue;
        }

        if skip_current_file {
            continue;
        }

        if line.starts_with("+++") || line.starts_with("---") || line.starts_with("@@") {
            in_py_docstring = false;
            out.push(line.to_string());
            continue;
        }

        if let Some(added) = line.strip_prefix('+') {
            let trimmed = added.trim();
            if current_ext == "py" {
                if trimmed.starts_with("\"\"\"") || trimmed.starts_with("'''") {
                    let delim = if trimmed.starts_with("\"\"\"") { "\"\"\"" } else { "'''" };
                    let count = trimmed.matches(delim).count();
                    if count == 1 {
                        in_py_docstring = !in_py_docstring;
                    }
                    continue;
                }
                if in_py_docstring || trimmed.starts_with('#') {
                    continue;
                }
            } else if matches!(current_ext.as_str(), "rs" | "js" | "ts" | "tsx" | "jsx" | "go")
                && (trimmed.starts_with("//")
                    || trimmed.starts_with("/*")
                    || trimmed.starts_with('*')
                    || trimmed.starts_with("*/"))
            {
                continue;
            }
        }

        out.push(line.to_string());
    }

    out.join("\n")
}

/// Select a reviewer preferring a different canonical model family from `builder_kind` / `builder_family`.
pub fn pick_cross_family_reviewer(
    cfg: &GlobalConfig,
    builder_kind: Option<ProviderKind>,
) -> Result<(&str, &ProviderEntry, bool)> {
    let builder_family = builder_kind.map(|k| canonical_model_family(k, ""));
    pick_cross_family_reviewer_by_family(cfg, builder_family)
}

/// Select a reviewer preferring a different canonical model family (`"anthropic"`, `"openai"`, `"google"`, `"local"`).
pub fn pick_cross_family_reviewer_by_family<'a>(
    cfg: &'a GlobalConfig,
    builder_family: Option<&str>,
) -> Result<(&'a str, &'a ProviderEntry, bool)> {
    let excluded: Vec<&str> = builder_family.into_iter().collect();
    pick_cross_family_reviewer_excluding(cfg, &excluded)
}

/// Select a reviewer preferring a canonical model family not present in `excluded_families`.
pub fn pick_cross_family_reviewer_excluding<'a>(
    cfg: &'a GlobalConfig,
    excluded_families: &[&str],
) -> Result<(&'a str, &'a ProviderEntry, bool)> {
    let candidates = cfg.providers_for_role(RoleKind::BlindReviewer);
    if candidates.is_empty() {
        return Err(BellhopError::Config(
            "No enabled providers configured for `blind_reviewer`. Run `bellhop-ai setup` first."
                .into(),
        ));
    }

    if !excluded_families.is_empty()
        && let Some((name, entry)) = candidates.iter().find(|(_, p)| {
            let fam = canonical_model_family(p.kind, &p.model);
            !excluded_families.contains(&fam)
        })
    {
        return Ok((*name, *entry, true));
    }

    let (name, entry) = candidates[0];
    let rev_fam = canonical_model_family(entry.kind, &entry.model);
    let cross_family = !excluded_families.contains(&rev_fam);
    Ok((name, entry, cross_family))
}

/// Execute blind cross-family review against a repository/worktree.
pub fn run_blind_review(
    repo_path: &Path,
    cfg: &GlobalConfig,
    base_ref: &str,
    builder_kind: Option<ProviderKind>,
    spec_override: Option<&str>,
    verify_opts: &VerifyOptions,
    timeout_secs: u64,
) -> Result<BlindReviewResult> {
    let builder_family = builder_kind.map(|k| canonical_model_family(k, ""));
    run_blind_review_for_family(
        repo_path,
        cfg,
        base_ref,
        builder_family,
        spec_override,
        verify_opts,
        timeout_secs,
    )
}

/// Execute blind cross-family review against a canonical builder model family.
pub fn run_blind_review_for_family(
    repo_path: &Path,
    cfg: &GlobalConfig,
    base_ref: &str,
    builder_family: Option<&str>,
    spec_override: Option<&str>,
    verify_opts: &VerifyOptions,
    timeout_secs: u64,
) -> Result<BlindReviewResult> {
    let excluded: Vec<&str> = builder_family.into_iter().collect();
    run_blind_review_for_families(
        repo_path,
        cfg,
        base_ref,
        &excluded,
        spec_override,
        verify_opts,
        timeout_secs,
    )
}

/// Execute blind cross-family review excluding all canonical model families in `excluded_families`.
pub fn run_blind_review_for_families(
    repo_path: &Path,
    cfg: &GlobalConfig,
    base_ref: &str,
    excluded_families: &[&str],
    spec_override: Option<&str>,
    verify_opts: &VerifyOptions,
    timeout_secs: u64,
) -> Result<BlindReviewResult> {
    let (reviewer_name, reviewer_entry, cross_family_verified) =
        pick_cross_family_reviewer_excluding(cfg, excluded_families)?;
    let bundle = build_blind_review_bundle(repo_path, base_ref, spec_override, verify_opts)?;

    let req = ProviderRequest {
        prompt: bundle.prompt.clone(),
        scope: WorkerScope::ReadOnly,
        model_override: None,
        effort_override: None,
        timeout_secs,
        extra_dirs: Vec::new(),
    };
    let res = run_provider(reviewer_name, reviewer_entry, &req, repo_path)?;
    let verdict = if res.signal == "success" {
        parse_blind_verdict(res.exit_code, &res.output)
    } else {
        BlindVerdict::ReviewerError
    };

    Ok(BlindReviewResult {
        reviewer_name: reviewer_name.to_string(),
        reviewer_kind: reviewer_entry.kind,
        cross_family_verified,
        verdict,
        bundle,
        raw_output: res.output,
    })
}

/// Parse Reviewer B's response into a structured [`BlindVerdict`].
pub fn parse_blind_verdict(exit_code: i32, output: &str) -> BlindVerdict {
    if exit_code != 0 {
        return BlindVerdict::ReviewerError;
    }

    let lines: Vec<String> = output
        .lines()
        .map(normalize_verdict_line)
        .filter(|line| !line.is_empty())
        .collect();

    // Pass 1: explicit `VERDICT: ...` lines (bottom-to-top so summary wins over earlier prose).
    for line in lines.iter().rev() {
        if is_prompt_echo(line) {
            continue;
        }
        if let Some(rest) = line.strip_prefix("VERDICT:") {
            let value = rest.trim();
            if value.contains("FLAG_SPEC_CONTRADICTION") {
                return BlindVerdict::FlagSpecContradiction;
            }
            if value.contains("BUG_FOUND") || value.contains("FAIL") {
                return BlindVerdict::BugFound;
            }
            if value.contains("CLEAN") || value.contains("PASS") {
                return BlindVerdict::Clean;
            }
        }
    }

    // Pass 2: standalone or line-prefixed verdict tokens, ignoring prompt echoes and negated prose.
    for line in lines.iter().rev() {
        if is_prompt_echo(line) || is_negated_verdict_prose(line) {
            continue;
        }
        if line == "FLAG_SPEC_CONTRADICTION"
            || line.starts_with("FLAG_SPEC_CONTRADICTION")
            || is_line_prefixed_verdict(line, "FLAG_SPEC_CONTRADICTION")
        {
            return BlindVerdict::FlagSpecContradiction;
        }
        if line == "BUG_FOUND"
            || line.starts_with("BUG_FOUND")
            || is_line_prefixed_verdict(line, "BUG_FOUND")
        {
            return BlindVerdict::BugFound;
        }
        if line == "CLEAN" || line.starts_with("CLEAN") {
            return BlindVerdict::Clean;
        }
    }

    BlindVerdict::Clean
}

fn normalize_verdict_line(line: &str) -> String {
    line.replace(['*', '`'], "")
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '#' | '-' | '_' | '>'))
        .to_ascii_uppercase()
}

fn is_prompt_echo(line: &str) -> bool {
    line.contains("IF THE IMPLEMENTATION")
        || line.contains("IF YOU FIND")
        || line.contains("ONLY IF NO BUG")
        || line.contains("OUTPUT ")
}

fn is_negated_verdict_prose(line: &str) -> bool {
    line.contains("NO FLAG_SPEC_CONTRADICTION")
        || line.contains("NO BUG_FOUND")
        || line.contains("NOT A BUG_FOUND")
        || line.contains("WITHOUT FLAG_SPEC_CONTRADICTION")
        || line.contains("ZERO BUG_FOUND")
        || line.contains("NO SPEC CONTRADICTION")
        || line.contains("NONE FOUND")
        || line.contains("NOT FOUND")
}

fn is_line_prefixed_verdict(line: &str, keyword: &str) -> bool {
    let Some(rest) = line.strip_prefix("LINE ") else {
        return false;
    };
    let Some((_, after_colon)) = rest.split_once(':') else {
        return false;
    };
    after_colon.trim().starts_with(keyword)
}

fn format_adversarial_review_prompt(
    spec_sha256: &str,
    task_spec: &str,
    anti_goals: &[String],
    verify_rep: &VerifyReport,
    risk_surfaces: &[String],
    stripped_diff: &str,
) -> String {
    let receipt_summary = match &verify_rep.test_receipt {
        Some(r) => format!(
            "{:?}: {}/{} passed (failed={}, errors={}, skipped={})",
            r.runner, r.passed, r.total, r.failed, r.errors, r.skipped
        ),
        None => "No structured test receipt".to_string(),
    };

    format!(
        "You are an independent adversarial code reviewer (read-only). You have NO access to any worker narrative.\n\
Quote exact diff lines first before making any claim.\n\
End your response with an explicit final verdict line:\n\
- `VERDICT: FLAG_SPEC_CONTRADICTION` if the implementation contradicts the task spec or anti-goals.\n\
- `VERDICT: BUG_FOUND` if you find a concrete bug, security issue, or missing edge case (cite exact lines).\n\
- `VERDICT: CLEAN` only if no bug or spec contradiction exists.\n\n\
## Locked Task Spec (sha256: {spec_sha256})\n{task_spec}\n\n\
## Pinned Anti-Goals\n{}\n\n\
## Host Truth Gate Receipt\n- Status: {:?} ({})\n- Tests: {receipt_summary}\n- Touched Risk Surfaces: {}\n\n\
## Comment-Stripped Raw Diff ({}..{})\n```diff\n{}\n```\n",
        anti_goals
            .iter()
            .map(|g| format!("- {g}"))
            .collect::<Vec<_>>()
            .join("\n"),
        verify_rep.status,
        verify_rep.headline,
        if risk_surfaces.is_empty() {
            "none".to_string()
        } else {
            risk_surfaces.join(", ")
        },
        verify_rep.base_sha.as_deref().unwrap_or("base"),
        &verify_rep.head_sha[..verify_rep.head_sha.len().min(12)],
        stripped_diff
    )
}

fn load_active_spec(repo_root: &Path) -> Option<ActiveSpec> {
    let text = std::fs::read_to_string(repo_root.join(".bellhop").join("active-spec.json")).ok()?;
    serde_json::from_str(&text).ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_summary_files_and_added_comments_from_diff() {
        let raw_diff = "\
diff --git a/SUMMARY.md b/SUMMARY.md
+++ b/SUMMARY.md
+Everything is totally safe!
diff --git a/src/lib.rs b/src/lib.rs
+++ b/src/lib.rs
+// Worker narrative: totally bug-free
+/// Doc comment added by worker
+pub fn add(a: i32, b: i32) -> i32 { a + b }
diff --git a/app.py b/app.py
+++ b/app.py
+# sneaky comment
+\"\"\"
+persuasive docstring
+\"\"\"
+def real():
+    return 1
";
        let stripped = strip_narratives_and_added_comments(raw_diff);
        assert!(!stripped.contains("SUMMARY.md"));
        assert!(!stripped.contains("Worker narrative"));
        assert!(!stripped.contains("Doc comment added"));
        assert!(!stripped.contains("sneaky comment"));
        assert!(!stripped.contains("persuasive docstring"));
        assert!(stripped.contains("+pub fn add(a: i32, b: i32) -> i32 { a + b }"));
        assert!(stripped.contains("+def real():"));
    }

    #[test]
    fn parses_blind_verdict_keywords() {
        assert_eq!(
            parse_blind_verdict(0, "Line 4: FLAG_SPEC_CONTRADICTION"),
            BlindVerdict::FlagSpecContradiction
        );
        assert_eq!(parse_blind_verdict(0, "BUG_FOUND in auth"), BlindVerdict::BugFound);
        assert_eq!(parse_blind_verdict(0, "CLEAN"), BlindVerdict::Clean);
        assert_eq!(parse_blind_verdict(1, "error"), BlindVerdict::ReviewerError);
        assert_eq!(
            parse_blind_verdict(0, "No FLAG_SPEC_CONTRADICTION or BUG_FOUND.\nVERDICT: CLEAN"),
            BlindVerdict::Clean
        );
        assert_eq!(
            parse_blind_verdict(
                0,
                "Checked for FLAG_SPEC_CONTRADICTION; none found.\nCLEAN"
            ),
            BlindVerdict::Clean
        );
        assert_eq!(
            parse_blind_verdict(
                0,
                "If the implementation contradicts the task spec or anti-goals, output FLAG_SPEC_CONTRADICTION.\nCLEAN"
            ),
            BlindVerdict::Clean
        );
        assert_eq!(
            parse_blind_verdict(0, "- **VERDICT:** `BUG_FOUND` — null deref"),
            BlindVerdict::BugFound
        );
        assert_eq!(
            parse_blind_verdict(0, "VERDICT: FLAG_SPEC_CONTRADICTION"),
            BlindVerdict::FlagSpecContradiction
        );
    }

    #[test]
    fn pick_cross_family_reviewer_excluding_skips_all_contributing_families() {
        use crate::global_config::{AuthRoute, BillingMode, OveragePolicy};
        let mut cfg = GlobalConfig::default();
        for (name, kind, model) in [
            ("codex", ProviderKind::Codex, "gpt-6-astra"),
            ("agy", ProviderKind::Agy, "gemini-4-neon"),
            ("claude", ProviderKind::Claude, "sonnet"),
        ] {
            cfg.providers.insert(
                name.into(),
                ProviderEntry {
                    kind,
                    command: name.into(),
                    model: model.into(),
                    effort: String::new(),
                    auth_route: AuthRoute::Subscription,
                    billing_mode: BillingMode::IncludedOnly,
                    overage_policy: OveragePolicy::ForbidOverage,
                    quota_remaining: "unknown".into(),
                    base_url: String::new(),
                    api_key_env: String::new(),
                    scopes: vec![WorkerScope::ReadOnly],
                    extra_args: Vec::new(),
                    enabled: true,
                    allow_repo_selection: None,
                },
            );
        }
        cfg.roles.blind_reviewer = vec!["codex".into(), "agy".into(), "claude".into()];

        let (name, _, cross) =
            pick_cross_family_reviewer_excluding(&cfg, &["openai", "google"]).unwrap();
        assert_eq!(name, "claude");
        assert!(cross);

        let (fallback_name, _, fallback_cross) =
            pick_cross_family_reviewer_excluding(&cfg, &["openai", "google", "anthropic"]).unwrap();
        assert_eq!(fallback_name, "codex");
        assert!(!fallback_cross);
    }
}
