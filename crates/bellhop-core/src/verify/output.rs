//! Anti-automation-bias review cues, unverified audit persistence, and CI SARIF outputs.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::Result;

use super::{GateFinding, VerifyReport};

pub(super) fn build_human_review_focus(
    changed_files: &[String],
    advisories: &[GateFinding],
) -> Vec<String> {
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

    let math_eval: Vec<&String> = changed_files
        .iter()
        .filter(|f| is_math_ml_eval_path(f))
        .collect();
    if !math_eval.is_empty() {
        let preview: Vec<&str> = math_eval.iter().take(3).map(|s| s.as_str()).collect();
        focus.push(format!(
            "Math/ML/eval surface touched ({}) — verify formulas, bounds, data splits, and scoring logic manually.",
            preview.join(", ")
        ));
    }

    if advisories
        .iter()
        .any(|a| a.rule_id == "assertion_count_dropped")
    {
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

pub(super) fn record_unverified_audit(repo_root: &Path, report: &VerifyReport) -> Result<()> {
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

pub(super) fn emit_ci_outputs(report: &VerifyReport, sarif_out: Option<&Path>) -> Result<()> {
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
        if report.rules_only && report.test_receipt.is_none() {
            let _ = writeln!(
                file,
                "- **Mode:** `rules-only` (incomplete verification — test suite not executed)"
            );
        }
        if let Some(rec) = &report.test_receipt {
            if rec.timed_out || rec.partial {
                let reason = if rec.timed_out {
                    format!("timed out after {:.1}s", rec.duration_ms as f64 / 1000.0)
                } else {
                    format!("killed/incomplete, exit {}", rec.exit_code)
                };
                let _ = writeln!(
                    file,
                    "- **Tests (`{:?}`):** INCOMPLETE ({reason}, partial: passed={}, failed={}, errors={}, skipped={}, collected={})",
                    rec.runner, rec.passed, rec.failed, rec.errors, rec.skipped, rec.total
                );
            } else {
                let _ = writeln!(
                    file,
                    "- **Tests:** total={}, passed={}, failed={}, skipped={} (`{:?}`)",
                    rec.total, rec.passed, rec.failed, rec.skipped, rec.runner
                );
            }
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

fn is_math_ml_eval_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower
        .split(['/', '\\', '_', '-', '.'])
        .any(|tok| {
            matches!(
                tok,
                "math"
                    | "ml"
                    | "eval"
                    | "evals"
                    | "score"
                    | "scoring"
                    | "metric"
                    | "metrics"
                    | "loss"
                    | "reward"
                    | "train"
                    | "infer"
                    | "inference"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_review_focus_flags_math_ml_eval_without_toml_false_positives() {
        let focus = build_human_review_focus(
            &[
                "Cargo.toml".into(),
                "src/ml_scoring.py".into(),
                "eval/metrics.rs".into(),
            ],
            &[],
        );
        assert_eq!(focus.len(), 1);
        assert!(focus[0].contains("Math/ML/eval surface touched"));
        assert!(focus[0].contains("src/ml_scoring.py"));
        assert!(!focus[0].contains("Cargo.toml"));

        let toml_only = build_human_review_focus(&["Cargo.toml".into(), "config.yaml".into()], &[]);
        assert!(
            toml_only
                .iter()
                .all(|item| !item.contains("Math/ML/eval surface touched"))
        );
    }
}
