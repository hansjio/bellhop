//! Anti-automation-bias review cues, unverified audit persistence, and CI SARIF outputs.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::Result;

use super::{GateFinding, VerifyReport, lookup_rule};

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

pub(super) fn write_sarif_report(report: &VerifyReport, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let sarif = build_sarif_json(report);
    std::fs::write(path, serde_json::to_string_pretty(&sarif).unwrap())?;
    Ok(())
}

pub(super) fn emit_ci_outputs(report: &VerifyReport, sarif_out: Option<&Path>) -> Result<()> {
    if let Some(path) = sarif_out {
        write_sarif_report(report, path)?;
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
    let mut rules_map: BTreeMap<&str, (&str, String, &str)> = BTreeMap::new();

    for b in &report.hard_blocks {
        rules_map.entry(b.rule_id.as_str()).or_insert_with(|| {
            (
                "error",
                if b.message.is_empty() {
                    format!("Bellhop Tier-1 Hard Block: {}", b.rule_id)
                } else {
                    b.message.clone()
                },
                b.remediation.as_str(),
            )
        });
        results.push(sarif_result(b, "error"));
    }
    for a in &report.advisories {
        rules_map.entry(a.rule_id.as_str()).or_insert_with(|| {
            (
                "warning",
                if a.message.is_empty() {
                    format!("Bellhop Tier-2 Advisory: {}", a.rule_id)
                } else {
                    a.message.clone()
                },
                a.remediation.as_str(),
            )
        });
        results.push(sarif_result(a, "warning"));
    }

    let rules: Vec<serde_json::Value> = rules_map
        .into_iter()
        .map(|(id, (level, fallback_desc, finding_remediation))| {
            let spec = lookup_rule(id);
            let short_desc = spec.map(|s| s.summary.to_string()).unwrap_or(fallback_desc);
            let remediation = spec
                .map(|s| s.remediation)
                .filter(|r| !r.is_empty())
                .or_else(|| (!finding_remediation.is_empty()).then_some(finding_remediation));
            let mut obj = serde_json::json!({
                "id": id,
                "shortDescription": { "text": short_desc },
                "defaultConfiguration": { "level": level },
            });
            if let Some(help_text) = remediation
                && let Some(map) = obj.as_object_mut()
            {
                map.insert(
                    "help".to_string(),
                    serde_json::json!({ "text": help_text }),
                );
            }
            obj
        })
        .collect();

    serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "bellhop-ai",
                    "semanticVersion": env!("CARGO_PKG_VERSION"),
                    "informationUri": "https://github.com/hansjio/bellhop",
                    "rules": rules,
                }
            },
            "results": results,
        }]
    })
}

fn normalize_sarif_uri(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return ".bellhop.toml".to_string();
    };
    let posix = raw.replace('\\', "/");
    let mut trimmed = posix.as_str();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    if trimmed.is_empty() {
        ".bellhop.toml".to_string()
    } else {
        trimmed.to_string()
    }
}

fn sarif_result(f: &GateFinding, level: &str) -> serde_json::Value {
    let uri = normalize_sarif_uri(f.file.as_deref());
    let start_line = f.line.unwrap_or(1).max(1);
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

    #[test]
    fn sarif_output_includes_driver_metadata_deduped_rules_posix_uris_and_valid_lines() {
        use super::super::{VERIFY_JSON_SCHEMA_ID, VERIFY_JSON_SCHEMA_VERSION, VerifyStatus};
        use std::path::PathBuf;

        let report = VerifyReport {
            schema: VERIFY_JSON_SCHEMA_ID.to_string(),
            schema_version: VERIFY_JSON_SCHEMA_VERSION,
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            status: VerifyStatus::Blocked,
            exit_code: 2,
            verification_complete: false,
            headline: "BLOCKED".into(),
            repo_root: PathBuf::from("."),
            branch: Some("main".into()),
            verified_in_clean_worktree: false,
            rules_only: true,
            head_sha: "abc1234".into(),
            base_sha: Some("def5678".into()),
            changed_files: vec![],
            dirty_files: vec![],
            hard_blocks: vec![
                GateFinding::hard_block(
                    "test_forced_exit_zero",
                    "exit 0 in test A".into(),
                    Some(r".\tests\test_a.py".into()),
                    Some(0),
                ),
                GateFinding::hard_block(
                    "test_forced_exit_zero",
                    "exit 0 in test B".into(),
                    Some("./tests/test_b.py".into()),
                    Some(12),
                ),
            ],
            advisories: vec![GateFinding::advisory(
                "test_skip_added",
                "skip added".into(),
                Some("".into()),
                None,
            )],
            test_receipt: None,
            human_review_focus: vec![],
            not_checked: vec![],
            unverified_reason: None,
        };

        let sarif = build_sarif_json(&report);
        assert_eq!(sarif["version"], "2.1.0");
        let driver = &sarif["runs"][0]["tool"]["driver"];
        assert_eq!(driver["name"], "bellhop-ai");
        assert_eq!(driver["informationUri"], "https://github.com/hansjio/bellhop");

        let rules = driver["rules"].as_array().expect("rules array");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0]["id"], "test_forced_exit_zero");
        assert_eq!(rules[0]["defaultConfiguration"]["level"], "error");
        assert!(rules[0]["help"]["text"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(rules[1]["id"], "test_skip_added");
        assert_eq!(rules[1]["defaultConfiguration"]["level"], "warning");

        let results = sarif["runs"][0]["results"].as_array().expect("results array");
        assert_eq!(results.len(), 3);
        assert_eq!(
            results[0]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
            "tests/test_a.py"
        );
        assert_eq!(
            results[0]["locations"][0]["physicalLocation"]["region"]["startLine"],
            1
        );
        assert_eq!(
            results[1]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
            "tests/test_b.py"
        );
        assert_eq!(
            results[1]["locations"][0]["physicalLocation"]["region"]["startLine"],
            12
        );
        assert_eq!(
            results[2]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
            ".bellhop.toml"
        );
        assert_eq!(
            results[2]["locations"][0]["physicalLocation"]["region"]["startLine"],
            1
        );
    }
}
