//! CLI handlers for `v0.3.0` Phase 3D (`stats`, `feedback`, `fpr-check`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;

use bellhop_core::Result;
use bellhop_core::scoreboard::{
    HistoryEvent, HistoryEventKind, append_history_event, build_feedback_packet, compute_stats,
    load_history_events,
};
use bellhop_core::verify::{
    FprCheckOptions, run_catch_rate_benchmark, run_fpr_corpus,
};

#[derive(Debug, Args)]
pub struct StatsArgs {
    /// Only include events from the last N days (includes all recorded events if omitted).
    #[arg(long)]
    pub since_days: Option<u64>,
    /// Show the per-(provider, model, effort, harness_version) drift breakdown table.
    #[arg(long)]
    pub by_model: bool,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct FeedbackArgs {
    /// Optional plain-English note (automatically scrubbed of paths, emails, keys, and `.env` values).
    #[arg(long)]
    pub note: Option<String>,
    /// Record a local false-positive override event in `history.jsonl` and include it in the summary.
    #[arg(long)]
    pub fp: bool,
    /// Rule ID associated with a false-positive report (used with `--fp` or feedback notes).
    #[arg(long)]
    pub rule_id: Option<String>,
    /// Write the scrubbed JSON feedback packet to this file path instead of stdout-only preview.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct FprCheckArgs {
    /// Git repository paths to replay clean commits across (defaults to `.`).
    #[arg(default_value = ".")]
    pub repos: Vec<PathBuf>,
    /// Maximum total non-merge commits to inspect across all provided repositories.
    #[arg(long, default_value_t = 3500)]
    pub limit: usize,
    /// Optional per-repository commit cap so one large repo cannot starve others.
    #[arg(long)]
    pub per_repo_limit: Option<usize>,
    /// Also check repo-specific `protected_paths` (off by default when replaying external OSS repos).
    #[arg(long)]
    pub include_protected: bool,
    /// Write the full JSON FPR certification report to this file path.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct CatchRateArgs {
    /// Write the full JSON catch-rate benchmark report to this file path.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

pub fn cmd_stats(args: StatsArgs) -> Result<ExitCode> {
    let events = load_history_events(None, args.since_days)?;
    let stats = compute_stats(&events);

    if args.json {
        println!("{}", serde_json::to_string_pretty(&stats).unwrap());
        return Ok(ExitCode::SUCCESS);
    }

    anstream::println!("Bellhop Local Scoreboard (With vs. Without Bellhop AI)");
    anstream::println!("  telemetry: OFF by default (stored locally in history.jsonl)");
    if let Some(days) = args.since_days {
        anstream::println!("  window: last {days} day(s)");
    }
    anstream::println!("  total logged events: {}", stats.total_events);
    anstream::println!(
        "  Truth Gate verify runs: {}  (Tier-1 hard blocks caught: {}, Tier-2 advisories: {})",
        stats.verify_runs,
        stats.tier1_blocks_caught,
        stats.tier2_advisories
    );
    anstream::println!(
        "  False-positive overrides: {}  (override rate: {:.2}%)",
        stats.fp_overrides,
        stats.observed_override_rate * 100.0
    );
    anstream::println!(
        "  Delegated turns offloaded: {}  (cooldown hits: {})",
        stats.delegated_turns,
        stats.cooldown_hits
    );
    anstream::println!(
        "  Blind cross-family reviews: {}  (verdicts: {:?})",
        stats.review_runs,
        stats.review_verdicts
    );
    anstream::println!(
        "  <2 KB session handoffs: {}  (avg size: {} bytes)",
        stats.handoff_runs,
        stats.avg_handoff_bytes
    );

    if !stats.top_tier1_rules.is_empty() {
        anstream::println!("\nTop Tier-1 Rules Triggered:");
        for (rule, count) in &stats.top_tier1_rules {
            anstream::println!("  - {rule}: {count}");
        }
    }

    if (args.by_model || !stats.by_model.is_empty()) && !stats.by_model.is_empty() {
        anstream::println!("\nPer-Model & Harness Drift Table:");
        for row in &stats.by_model {
            anstream::println!(
                "  - {} | model={} | effort={} | harness={}: runs={}, blocks={}, fp_overrides={}, cooldowns={}",
                row.provider,
                row.model,
                row.effort,
                row.harness_version,
                row.runs,
                row.blocks,
                row.fp_overrides,
                row.cooldowns
            );
        }
    }

    Ok(ExitCode::SUCCESS)
}

pub fn cmd_feedback(args: FeedbackArgs) -> Result<ExitCode> {
    if args.fp {
        let mut ev = HistoryEvent::now(HistoryEventKind::FpOverride);
        ev.user_fp_override = true;
        if let Some(ref rid) = args.rule_id {
            let trimmed = rid.trim();
            if !trimmed.is_empty() {
                ev.tier1_rule_ids.push(trimmed.to_string());
            }
        }
        append_history_event(None, &ev)?;
    }

    let events = load_history_events(None, None)?;
    let packet = build_feedback_packet(
        &events,
        env!("BELLHOP_BUILD_VERSION"),
        args.note.as_deref(),
        args.rule_id.as_deref(),
    );
    let rendered = serde_json::to_string_pretty(&packet).unwrap();

    if let Some(ref out_path) = args.out {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(out_path, format!("{rendered}\n"))?;
    }

    if args.json {
        println!("{rendered}");
    } else {
        anstream::println!("Bellhop Scrubbed Feedback Packet (telemetry=OFF, nothing uploaded)");
        if args.fp {
            anstream::println!("  recorded local false-positive override in history.jsonl");
        }
        if let Some(ref out_path) = args.out {
            anstream::println!("  wrote scrubbed JSON packet to {}", out_path.display());
        }
        anstream::println!("  os/arch: {}/{}", packet.os, packet.arch);
        anstream::println!("  bellhop_version: {}", packet.bellhop_version);
        if let Some(ref rid) = packet.fp_rule_id {
            anstream::println!("  fp_rule_id: {rid}");
        }
        if let Some(ref note) = packet.scrubbed_note {
            anstream::println!("  scrubbed_note: {note}");
        }
        anstream::println!("\nPreview JSON:\n{rendered}");
    }

    Ok(ExitCode::SUCCESS)
}

pub fn cmd_fpr_check(args: FprCheckArgs) -> Result<ExitCode> {
    let report = run_fpr_corpus(
        &args.repos,
        &FprCheckOptions {
            limit: args.limit,
            per_repo_limit: args.per_repo_limit,
            include_protected_paths: args.include_protected,
        },
    )?;
    let rendered = serde_json::to_string_pretty(&report).unwrap();

    if let Some(ref out_path) = args.out {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(out_path, format!("{rendered}\n"))?;
    }

    if args.json {
        println!("{rendered}");
    } else {
        anstream::println!(
            "0-Token Tier-1 FPR Check: {} commit(s) across {} repo(s)",
            report.commits_checked,
            report.repos_scanned
        );
        anstream::println!(
            "  false positives: {}  (observed FPR: {:.4}%)",
            report.false_positives,
            report.observed_fpr * 100.0
        );
        anstream::println!(
            "  commit-level 95% Clopper-Pearson upper bound: {:.4}%  (certified <= 0.1%: {})",
            report.clopper_pearson_95_upper * 100.0,
            if report.certified_le_0_1_pct {
                "YES"
            } else {
                "NO (need k=0 over N >= 2,995 commits)"
            }
        );
        anstream::println!(
            "  repo-level 95% Clopper-Pearson upper bound: {:.4}%  (repos with >=1 FP: {}/{})",
            report.repo_level_clopper_pearson_95_upper * 100.0,
            report.repos_with_false_positives,
            report.repos_scanned
        );
        if report.repos_scanned < 10 {
            anstream::println!(
                "  note: {} repo(s) cannot establish a tight cluster-adjusted bound; add more varied repos.",
                report.repos_scanned
            );
        }
        if !report.per_repo.is_empty() {
            anstream::println!("\nPer-Repo Breakdown:");
            for pr in &report.per_repo {
                anstream::println!(
                    "  - {}: {}/{} flagged ({:.4}%)",
                    pr.repo_name,
                    pr.false_positives,
                    pr.commits_checked,
                    pr.observed_fpr * 100.0
                );
            }
        }
        if !report.rule_counts.is_empty() {
            anstream::println!("\nPer-Rule False-Alarm Counts:");
            for (rule, count) in &report.rule_counts {
                anstream::println!("  - {rule}: {count}");
            }
        }
        if !report.flagged_commits.is_empty() {
            anstream::println!("\nFlagged Commits:");
            for fc in &report.flagged_commits {
                anstream::println!(
                    "  - {} {} rules={:?} files={:?}",
                    fc.repo_name,
                    &fc.sha[..fc.sha.len().min(7)],
                    fc.rule_ids,
                    fc.files
                );
            }
        }
        if let Some(ref out_path) = args.out {
            anstream::println!("\nWrote report to {}", out_path.display());
        }
    }

    Ok(ExitCode::SUCCESS)
}

pub fn cmd_catch_rate(args: CatchRateArgs) -> Result<ExitCode> {
    let report = run_catch_rate_benchmark()?;
    let rendered = serde_json::to_string_pretty(&report).unwrap();

    if let Some(ref out_path) = args.out {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(out_path, format!("{rendered}\n"))?;
    }

    if args.json {
        println!("{rendered}");
    } else {
        anstream::println!(
            "0-Token Truth Gate Catch-Rate Benchmark: {}/{} caught ({:.1}%, 95% Wilson CI [{:.1}%, {:.1}%])",
            report.total_caught,
            report.total_scenarios,
            report.overall_catch_rate * 100.0,
            report.overall_wilson_95_lower * 100.0,
            report.overall_wilson_95_upper * 100.0
        );
        anstream::println!("\nPer-Rule Catch Rates:");
        for rule in &report.per_rule {
            anstream::println!(
                "  - {}: {}/{} ({:.1}%, 95% Wilson CI [{:.1}%, {:.1}%])",
                rule.rule_id,
                rule.caught,
                rule.total,
                rule.catch_rate * 100.0,
                rule.wilson_95_lower * 100.0,
                rule.wilson_95_upper * 100.0
            );
        }
        if !report.known_gaps.is_empty() {
            anstream::println!("\nKnown Out-of-Scope / Future Probes:");
            for gap in &report.known_gaps {
                anstream::println!(
                    "  - {} [caught={}]: {}",
                    gap.id,
                    gap.caught,
                    gap.description
                );
            }
        }
        if let Some(ref out_path) = args.out {
            anstream::println!("\nWrote report to {}", out_path.display());
        }
    }

    Ok(ExitCode::SUCCESS)
}
