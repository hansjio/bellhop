//! `<2 KB` repo-reconciled session handoff (`.bellhop/HANDOFF.md`),
//! SHA-anchored plain-English `WORK_LOG.md` digest, and `check-claims` doc verification.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::ProjectConfig;
use crate::git::GitRunner;
use crate::preflight::ActiveSpec;
use crate::verify::{VerifyReport, VerifyStatus};
use crate::Result;

/// Maximum allowed byte budget for `.bellhop/HANDOFF.md` (`<2 KB`).
pub const HANDOFF_MAX_BYTES: usize = 2048;

/// Summary returned by [`generate_handoff`].
#[derive(Debug, Clone, Serialize)]
pub struct HandoffReport {
    pub path: PathBuf,
    pub bytes: usize,
    pub branch: Option<String>,
    pub head_sha: String,
    pub base_sha: Option<String>,
    pub verified: bool,
    pub next_step: String,
    pub content: String,
}

/// Claim verification status for `check_claims`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClaimStatus {
    Verified,
    Stale,
}

/// Single checked documentation claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClaimFinding {
    pub source_file: String,
    pub line: usize,
    pub claim: String,
    pub status: ClaimStatus,
    pub detail: String,
}

/// Aggregate result from [`check_claims`].
#[derive(Debug, Clone, Serialize)]
pub struct CheckClaimsReport {
    pub repo_root: PathBuf,
    pub checked_files: Vec<String>,
    pub total_claims: usize,
    pub verified_count: usize,
    pub stale_count: usize,
    pub findings: Vec<ClaimFinding>,
}

/// Summary returned by [`write_work_log_digest`].
#[derive(Debug, Clone, Serialize)]
pub struct DigestReport {
    pub path: PathBuf,
    pub head_sha: String,
    pub commits_included: usize,
    pub files_touched: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HandoffMeta {
    next_step: String,
    next_step_is_explicit: bool,
    next_step_sha: String,
}

/// Saved explicit `--next` step loaded from `.bellhop/handoff-meta.json` or `.bellhop/HANDOFF.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedHandoffNext {
    pub next_step: String,
    pub written_sha: String,
    pub is_stale: bool,
}

/// Read any saved explicit `--next` step for `SessionStart` inline surfacing.
pub fn read_saved_handoff_next(
    repo_root: &Path,
    current_head_sha: &str,
) -> Option<SavedHandoffNext> {
    let handoff_path = repo_root.join(".bellhop").join("HANDOFF.md");
    if !handoff_path.is_file() {
        return None;
    }

    let meta_path = repo_root.join(".bellhop").join("handoff-meta.json");
    if let Ok(text) = std::fs::read_to_string(&meta_path)
        && let Ok(meta) = serde_json::from_str::<HandoffMeta>(&text)
    {
        let trimmed = meta.next_step.trim();
        if meta.next_step_is_explicit && !trimmed.is_empty() {
            return Some(SavedHandoffNext {
                next_step: trimmed.to_string(),
                written_sha: meta.next_step_sha.clone(),
                is_stale: meta.next_step_sha != current_head_sha,
            });
        }
        return None;
    }

    // Legacy HANDOFF.md without handoff-meta.json
    let parsed = parse_explicit_next_from_handoff(&handoff_path)?;
    Some(SavedHandoffNext {
        next_step: parsed,
        written_sha: current_head_sha.to_string(),
        is_stale: false,
    })
}

/// Generate `<repo>/.bellhop/HANDOFF.md` strictly under `2048` bytes from real Git + spec state.
pub fn generate_handoff(
    repo_path: &Path,
    next_step_override: Option<&str>,
    verify_report: Option<&VerifyReport>,
) -> Result<HandoffReport> {
    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();
    let head_sha = git.head_sha()?;
    let branch = git.current_branch()?;
    let cfg = ProjectConfig::load_from_repo(&repo_root)?.config;

    let spec = load_active_spec(&repo_root);
    let base_sha = spec
        .as_ref()
        .map(|s| s.base_sha.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            git.infer_default_base_ref()
                .and_then(|r| git.resolve_ref(&r).ok())
        });

    let diff_stat = match &base_sha {
        Some(base) if base != &head_sha => git.diff_stat(base, &head_sha).unwrap_or_default(),
        _ => String::new(),
    };

    let dirty_files: Vec<String> = git
        .status_porcelain_v2_z()?
        .into_iter()
        .map(|e| e.path)
        .filter(|p| !p.starts_with(".bellhop/") && !p.starts_with(".tmp/") && !p.starts_with("target/"))
        .collect();

    let mut constraints = Vec::new();
    if let Some(s) = &spec {
        for g in &s.anti_goals {
            if !constraints.contains(g) {
                constraints.push(g.clone());
            }
        }
    }
    if constraints.is_empty() {
        constraints.push(
            "Do NOT edit protected files (AGENTS.md, CLAUDE.md, .bellhop.toml, .env*).".to_string(),
        );
        constraints.push("Do NOT weaken/skip tests or claim unverified checks passed.".to_string());
    }

    let verified = verify_report.is_some_and(|r| r.status == VerifyStatus::Passed);
    let test_line = match verify_report {
        Some(r) => match (&r.status, &r.test_receipt) {
            (VerifyStatus::Passed, Some(rec)) => format!(
                "VERIFIED ({:?}): {}/{} passed (failed={}, skipped={}) via `{}`",
                rec.runner, rec.passed, rec.total, rec.failed, rec.skipped, rec.command
            ),
            (VerifyStatus::Passed, None) => "VERIFIED (git/rules checks only; no test_command)".to_string(),
            (VerifyStatus::Blocked, _) => format!(
                "BLOCKED ({} hard blocks) — fix before landing",
                r.hard_blocks.len()
            ),
            (VerifyStatus::Unverified, _) => format!(
                "UNVERIFIED (human TTY override): {}",
                r.unverified_reason.as_deref().unwrap_or("")
            ),
        },
        None => {
            if cfg.test_command.trim().is_empty() {
                "UNVERIFIED — configure test_command and run `bellhop-ai verify`".to_string()
            } else {
                format!(
                    "UNVERIFIED — run `bellhop-ai verify` (configured: `{}`)",
                    cfg.test_command.trim()
                )
            }
        }
    };

    let (raw_next, is_explicit, written_sha, rendered_next) = match next_step_override {
        Some(s) if !s.trim().is_empty() => {
            let trimmed = s.trim().to_string();
            (trimmed.clone(), true, head_sha.clone(), trimmed)
        }
        _ => {
            let existing = load_existing_explicit_next(&repo_root, &head_sha);
            if let Some((saved_step, saved_sha)) = existing {
                let rendered = if saved_sha != head_sha {
                    let short = &saved_sha[..saved_sha.len().min(7)];
                    format!("{saved_step} *(written at `{short}`, HEAD moved)*")
                } else {
                    saved_step.clone()
                };
                (saved_step, true, saved_sha, rendered)
            } else {
                let generic = if !dirty_files.is_empty() {
                    format!(
                        "Review/test uncommitted changes ({}) and run `bellhop-ai verify`.",
                        dirty_files
                            .iter()
                            .take(4)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                } else if !verified {
                    "Run `bellhop-ai verify` to confirm checks, then inspect git diff.".to_string()
                } else {
                    "Review diff for business logic & security, then commit/merge.".to_string()
                };
                (generic.clone(), false, head_sha.clone(), generic)
            }
        }
    };

    let content = render_handoff_within_budget(
        branch.as_deref(),
        &head_sha,
        base_sha.as_deref(),
        &test_line,
        &constraints,
        &diff_stat,
        &dirty_files,
        &rendered_next,
    );

    let out_dir = repo_root.join(".bellhop");
    std::fs::create_dir_all(&out_dir)?;
    let out_path = out_dir.join("HANDOFF.md");
    std::fs::write(&out_path, &content)?;
    let meta = HandoffMeta {
        next_step: raw_next,
        next_step_is_explicit: is_explicit,
        next_step_sha: written_sha,
    };
    let meta_path = out_dir.join("handoff-meta.json");
    std::fs::write(&meta_path, serde_json::to_string_pretty(&meta).unwrap())?;

    Ok(HandoffReport {
        path: out_path,
        bytes: content.len(),
        branch,
        head_sha,
        base_sha,
        verified,
        next_step: rendered_next,
        content,
    })
}

fn is_generic_next_step(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("Review/test uncommitted changes (")
        || t.starts_with("Run `bellhop-ai verify` to confirm checks")
        || t.starts_with("Review diff for business logic & security")
}

fn parse_explicit_next_from_handoff(handoff_path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(handoff_path).ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("- **Next Atomic Step:** ") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() && !is_generic_next_step(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn load_existing_explicit_next(repo_root: &Path, current_head_sha: &str) -> Option<(String, String)> {
    let meta_path = repo_root.join(".bellhop").join("handoff-meta.json");
    if let Ok(text) = std::fs::read_to_string(&meta_path)
        && let Ok(meta) = serde_json::from_str::<HandoffMeta>(&text)
    {
        let trimmed = meta.next_step.trim();
        if meta.next_step_is_explicit && !trimmed.is_empty() {
            let sha = if meta.next_step_sha.trim().is_empty() {
                current_head_sha.to_string()
            } else {
                meta.next_step_sha
            };
            return Some((trimmed.to_string(), sha));
        }
        return None;
    }

    let handoff_path = repo_root.join(".bellhop").join("HANDOFF.md");
    parse_explicit_next_from_handoff(&handoff_path)
        .map(|step| (step, current_head_sha.to_string()))
}

#[allow(clippy::too_many_arguments)]
fn render_handoff_within_budget(
    branch: Option<&str>,
    head_sha: &str,
    base_sha: Option<&str>,
    test_line: &str,
    constraints: &[String],
    diff_stat: &str,
    dirty_files: &[String],
    next_step: &str,
) -> String {
    let head_short = &head_sha[..head_sha.len().min(12)];
    let base_short = base_sha.map(|s| &s[..s.len().min(12)]).unwrap_or("none");
    let branch_str = branch.unwrap_or("(detached)");

    let mut stat_lines: Vec<String> = diff_stat
        .lines()
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let mut dirty_preview = dirty_files.to_vec();

    loop {
        let mut s = String::new();
        s.push_str("# Bellhop Session Handoff\n");
        s.push_str(&format!(
            "- **Branch:** `{branch_str}` | **HEAD:** `{head_short}` | **Base:** `{base_short}`\n"
        ));
        s.push_str(&format!("- **Checks:** {test_line}\n"));
        s.push_str(&format!("- **Next Atomic Step:** {next_step}\n\n"));

        s.push_str("## Pinned Do-Not Constraints\n");
        for c in constraints {
            s.push_str(&format!("- {c}\n"));
        }

        if !dirty_preview.is_empty() {
            s.push_str("\n## Uncommitted Files\n");
            for f in &dirty_preview {
                s.push_str(&format!("- `{f}`\n"));
            }
        }

        if !stat_lines.is_empty() {
            s.push_str("\n## Diff Summary\n```text\n");
            for line in &stat_lines {
                s.push_str(line);
                s.push('\n');
            }
            s.push_str("```\n");
        }

        if s.len() <= HANDOFF_MAX_BYTES {
            return s;
        }

        // Trim verbose sections first so HEAD, checks, constraints, and next step survive.
        if stat_lines.len() > 1 {
            let keep = stat_lines.len() / 2;
            let summary = stat_lines.last().cloned();
            stat_lines.truncate(keep);
            if let Some(last) = summary
                && !stat_lines.contains(&last)
            {
                stat_lines.push(last);
            }
            continue;
        }
        if !stat_lines.is_empty() {
            stat_lines.clear();
            continue;
        }
        if dirty_preview.len() > 3 {
            dirty_preview.truncate(3);
            continue;
        }
        if !dirty_preview.is_empty() {
            dirty_preview.clear();
            continue;
        }

        // Last resort: truncate cleanly on a char boundary under 2048 bytes.
        let mut end = HANDOFF_MAX_BYTES.saturating_sub(4);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
        s.push_str("...\n");
        return s;
    }
}

fn load_active_spec(repo_root: &Path) -> Option<ActiveSpec> {
    let path = repo_root.join(".bellhop").join("active-spec.json");
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<ActiveSpec>(&text).ok()
}

/// Verify `verified_at: <sha>` anchors and backticked repo path / `path::symbol` claims in docs.
pub fn check_claims(repo_path: &Path, doc_files: &[String]) -> Result<CheckClaimsReport> {
    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();

    let targets = if doc_files.is_empty() {
        discover_claim_docs(&repo_root)
    } else {
        doc_files
            .iter()
            .map(|s| s.replace('\\', "/"))
            .collect()
    };

    let sha_re = Regex::new(r"verified_at:\s*`?([0-9a-fA-F]{7,40})`?").unwrap();
    let code_span_re = Regex::new(r"`([^`\n]+)`").unwrap();

    let mut findings = Vec::new();
    for rel_doc in &targets {
        let full_doc = repo_root.join(rel_doc);
        let Ok(text) = std::fs::read_to_string(&full_doc) else {
            findings.push(ClaimFinding {
                source_file: rel_doc.clone(),
                line: 1,
                claim: rel_doc.clone(),
                status: ClaimStatus::Stale,
                detail: format!("Document '{rel_doc}' does not exist."),
            });
            continue;
        };

        for (idx, line) in text.lines().enumerate() {
            let line_no = idx + 1;
            for cap in sha_re.captures_iter(line) {
                let sha = &cap[1];
                let exists = git.commit_exists(sha).unwrap_or(false);
                findings.push(ClaimFinding {
                    source_file: rel_doc.clone(),
                    line: line_no,
                    claim: format!("verified_at:{sha}"),
                    status: if exists {
                        ClaimStatus::Verified
                    } else {
                        ClaimStatus::Stale
                    },
                    detail: if exists {
                        format!("Commit {sha} exists in repository.")
                    } else {
                        format!("Commit {sha} does not exist in repository.")
                    },
                });
            }

            for cap in code_span_re.captures_iter(line) {
                let span = cap[1].trim();
                if let Some((path_part, sym_part)) = parse_path_or_symbol_claim(span) {
                    if let Some(resolved_path) = resolve_repo_file(&repo_root, &path_part) {
                        if let Some(sym) = sym_part {
                            let ok = file_contains_symbol(&repo_root.join(&resolved_path), &sym);
                            findings.push(ClaimFinding {
                                source_file: rel_doc.clone(),
                                line: line_no,
                                claim: span.to_string(),
                                status: if ok {
                                    ClaimStatus::Verified
                                } else {
                                    ClaimStatus::Stale
                                },
                                detail: if ok {
                                    format!("Found symbol '{sym}' in '{resolved_path}'.")
                                } else {
                                    format!("Symbol '{sym}' not found in '{resolved_path}'.")
                                },
                            });
                        } else {
                            findings.push(ClaimFinding {
                                source_file: rel_doc.clone(),
                                line: line_no,
                                claim: span.to_string(),
                                status: ClaimStatus::Verified,
                                detail: format!("Path '{resolved_path}' exists."),
                            });
                        }
                    } else {
                        findings.push(ClaimFinding {
                            source_file: rel_doc.clone(),
                            line: line_no,
                            claim: span.to_string(),
                            status: ClaimStatus::Stale,
                            detail: format!("Referenced path '{path_part}' does not exist."),
                        });
                    }
                }
            }
        }
    }

    let total_claims = findings.len();
    let verified_count = findings
        .iter()
        .filter(|f| f.status == ClaimStatus::Verified)
        .count();
    let stale_count = total_claims.saturating_sub(verified_count);

    Ok(CheckClaimsReport {
        repo_root,
        checked_files: targets,
        total_claims,
        verified_count,
        stale_count,
        findings,
    })
}

fn discover_claim_docs(repo_root: &Path) -> Vec<String> {
    let mut docs = Vec::new();
    for rel in ["WORK_LOG.md", "docs/WORK_LOG.md"] {
        if repo_root.join(rel).is_file() {
            docs.push(rel.to_string());
        }
    }
    let adr_dir = repo_root.join("docs").join("adr");
    if let Ok(entries) = std::fs::read_dir(&adr_dir) {
        let mut adrs = Vec::new();
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|ext| ext == "md") {
                let name = e.file_name().to_string_lossy().into_owned();
                adrs.push(format!("docs/adr/{name}"));
            }
        }
        adrs.sort();
        docs.extend(adrs);
    }
    docs
}

fn parse_path_or_symbol_claim(span: &str) -> Option<(String, Option<String>)> {
    if span.contains(' ')
        || span.contains("://")
        || span.contains('*')
        || span.contains('<')
        || span.contains('>')
        || span.starts_with("http")
        || span.starts_with("~/")
        || span.starts_with("$HOME/")
        || span.starts_with(".bellhop/")
        || span.starts_with(".tmp/")
    {
        return None;
    }
    let (path_raw, sym) = match span.split_once("::") {
        Some((p, s)) if !p.is_empty() && !s.is_empty() => (p, Some(s.to_string())),
        _ => (span, None),
    };
    let has_ext = matches!(
        Path::new(path_raw).extension().and_then(|e| e.to_str()),
        Some("rs" | "py" | "ts" | "tsx" | "js" | "jsx" | "go" | "toml" | "md" | "json")
    );
    if path_raw.contains('/') && (has_ext || sym.is_some()) {
        Some((path_raw.trim_start_matches("./").to_string(), sym))
    } else if sym.is_some() && has_ext {
        Some((path_raw.to_string(), sym))
    } else {
        None
    }
}

fn resolve_repo_file(repo_root: &Path, path_part: &str) -> Option<String> {
    let norm = path_part.replace('\\', "/");
    if repo_root.join(&norm).is_file() {
        return Some(norm);
    }
    None
}

fn file_contains_symbol(path: &Path, symbol: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let escaped = regex::escape(symbol);
    let re = Regex::new(&format!(r"\b{escaped}\b")).unwrap();
    re.is_match(&text)
}

/// Append a plain-English, SHA-anchored entry to `WORK_LOG.md` built from real Git history.
pub fn write_work_log_digest(
    repo_path: &Path,
    base_ref: Option<&str>,
    title: &str,
    summary_note: Option<&str>,
    rejected_alternatives: &[String],
    verify_report: Option<&VerifyReport>,
) -> Result<DigestReport> {
    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();
    let head_sha = git.head_sha()?;
    let short_sha = &head_sha[..head_sha.len().min(7)];

    let log_output = match base_ref {
        Some(base) => git
            .run_checked(&["log", "--format=%h %s", &format!("{base}..{head_sha}")])
            .unwrap_or_default(),
        None => git
            .run_checked(&["log", "-n", "5", "--format=%h %s", &head_sha])
            .unwrap_or_default(),
    };
    let commits: Vec<String> = log_output
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    let mut files = BTreeSet::new();
    if let Some(base) = base_ref
        && let Ok(changed) = git.diff_names_z(base, &head_sha)
    {
        for f in changed {
            files.insert(f);
        }
    }

    let verify_line = match verify_report {
        Some(r) => format!("{:?} — {}", r.status, r.headline),
        None => "Not run in this digest call".to_string(),
    };

    let mut entry = String::new();
    entry.push_str(&format!("\n## {title} (`verified_at: {short_sha}`)\n"));
    if let Some(note) = summary_note
        && !note.trim().is_empty()
    {
        entry.push_str(&format!("- **Summary:** {}\n", note.trim()));
    }
    entry.push_str(&format!("- **Verification:** {verify_line}\n"));

    if !commits.is_empty() {
        entry.push_str("- **Commits:**\n");
        for c in &commits {
            entry.push_str(&format!("  - `{c}`\n"));
        }
    }

    if !files.is_empty() {
        entry.push_str("- **Files Touched:**\n");
        for f in &files {
            entry.push_str(&format!("  - `{f}`\n"));
        }
    }

    if !rejected_alternatives.is_empty() {
        entry.push_str("- **Rejected Alternatives:**\n");
        for alt in rejected_alternatives {
            entry.push_str(&format!("  - {alt}\n"));
        }
    }

    let work_log = repo_root.join("WORK_LOG.md");
    let mut existing = if work_log.is_file() {
        std::fs::read_to_string(&work_log)?
    } else {
        "# Project Work Log (Human Digest)\n\n> Built from real Git commits and verified receipts.\n".to_string()
    };
    existing.push_str(&entry);
    std::fs::write(&work_log, existing)?;

    Ok(DigestReport {
        path: work_log,
        head_sha,
        commits_included: commits.len(),
        files_touched: files.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn setup_repo() -> (TempDir, GitRunner, String) {
        let dir = TempDir::new().unwrap();
        let git_init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(git_init.status.success());

        let git = GitRunner::new(dir.path()).unwrap();
        git.run_checked(&["config", "user.name", "Bellhop Test"]).unwrap();
        git.run_checked(&["config", "user.email", "bellhop-test.invalid"])
            .unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn compute_sum() -> i32 { 42 }\n")
            .unwrap();
        std::fs::write(dir.path().join(".gitignore"), ".bellhop/\n").unwrap();
        git.run_checked(&["add", "."]).unwrap();
        git.run_checked(&["commit", "-m", "initial"]).unwrap();
        let sha = git.head_sha().unwrap();
        (dir, git, sha)
    }

    #[test]
    fn handoff_stays_strictly_under_2kb_even_with_large_diff() {
        let (dir, git, base_sha) = setup_repo();
        for i in 0..80 {
            let p = dir.path().join(format!("src/module_{i:02}.rs"));
            std::fs::write(p, format!("pub fn f_{i}() -> i32 {{ {i} }}\n")).unwrap();
        }
        git.run_checked(&["add", "."]).unwrap();
        git.run_checked(&["commit", "-m", "many files"]).unwrap();

        std::fs::create_dir_all(dir.path().join(".bellhop")).unwrap();
        std::fs::write(
            dir.path().join(".bellhop/active-spec.json"),
            format!(
                r#"{{"schema_version":1,"base_sha":"{base_sha}","prompt":"x","task_type":"general","test_command":"cargo test","anti_goals":["Do NOT touch .env"],"questions":[]}}"#
            ),
        )
        .unwrap();

        let report = generate_handoff(dir.path(), Some("Run verify"), None).unwrap();
        assert!(report.bytes <= HANDOFF_MAX_BYTES, "bytes={}", report.bytes);
        assert!(report.content.contains("Do NOT touch .env"));
        assert!(report.content.contains("Run verify"));
    }

    #[test]
    fn check_claims_catches_stale_paths_symbols_and_shas() {
        let (dir, _git, sha) = setup_repo();
        let short = &sha[..7];
        let doc = format!(
            "# Log\n- `verified_at: {short}`\n- Home config: `~/.config/bellhop-ai/approvals.toml`\n- Template: `<repo>/.bellhop.toml`\n- Real symbol: `src/lib.rs::compute_sum`\n- Missing symbol: `src/lib.rs::nonexistent_fn`\n- Missing file: `src/ghost.rs`\n- Bad SHA: `verified_at: deadbeef1234`\n"
        );
        std::fs::write(dir.path().join("WORK_LOG.md"), doc).unwrap();

        let report = check_claims(dir.path(), &[]).unwrap();
        assert_eq!(report.total_claims, 5);
        assert_eq!(report.verified_count, 2);
        assert_eq!(report.stale_count, 3);
    }

    #[test]
    fn digest_appends_anchored_work_log_entry() {
        let (dir, git, base_sha) = setup_repo();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn compute_sum() -> i32 { 99 }\n")
            .unwrap();
        git.run_checked(&["add", "."]).unwrap();
        git.run_checked(&["commit", "-m", "update compute_sum"]).unwrap();

        let digest = write_work_log_digest(
            dir.path(),
            Some(&base_sha),
            "Update compute_sum",
            Some("Updated return value."),
            &["Hardcoded magic struct".into()],
            None,
        )
        .unwrap();
        assert_eq!(digest.commits_included, 1);
        assert_eq!(digest.files_touched, 1);

        let claims = check_claims(dir.path(), &["WORK_LOG.md".into()]).unwrap();
        assert_eq!(claims.stale_count, 0);
        assert!(claims.verified_count >= 2);
    }

    #[test]
    fn auto_handoff_preserves_explicit_next_step_and_flags_when_head_moves() {
        let (dir, git, base_sha) = setup_repo();
        let rep = generate_handoff(dir.path(), Some("SENTINEL step"), None).unwrap();
        assert!(rep.content.contains("SENTINEL step"));

        // Automatic refresh (next_step_override = None) at same HEAD preserves SENTINEL.
        let same_head = generate_handoff(dir.path(), None, None).unwrap();
        assert!(same_head.content.contains("SENTINEL step"));
        assert!(!same_head.content.contains("HEAD moved"));
        let saved = read_saved_handoff_next(dir.path(), &base_sha).unwrap();
        assert_eq!(saved.next_step, "SENTINEL step");
        assert!(!saved.is_stale);

        // Move HEAD forward and refresh automatically: still preserves SENTINEL with stale note.
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn compute_sum() -> i32 { 7 }\n")
            .unwrap();
        git.run_checked(&["add", "src/lib.rs"]).unwrap();
        git.run_checked(&["commit", "-m", "advance head"]).unwrap();
        let new_head = git.head_sha().unwrap();

        let moved_head = generate_handoff(dir.path(), None, None).unwrap();
        assert!(moved_head.content.contains("SENTINEL step"));
        assert!(moved_head.content.contains("HEAD moved"));
        let stale = read_saved_handoff_next(dir.path(), &new_head).unwrap();
        assert!(stale.is_stale);
    }
}
