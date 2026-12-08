//! Thin CLI entry point for `bellhop-ai`.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

use bellhop_core::doctor::{run_doctor, run_selftest};
use bellhop_core::handoff::{check_claims, generate_handoff, write_work_log_digest};
use bellhop_core::init::init_repo;
use bellhop_core::preflight::{PreflightStage, run_preflight};
use bellhop_core::trust::ApprovalStore;
use bellhop_core::verify::{TaskType, VerifyOptions, VerifyReport, VerifyStatus, verify_repo};
use bellhop_core::{BellhopError, Result};

#[derive(Debug, Parser)]
#[command(
    name = "bellhop-ai",
    version,
    about = "Local AI coding sidecar, Truth Gate, and <2 KB session handoff tool."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliTaskType {
    General,
    Bugfix,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Create a minimal `.bellhop.toml` (`schema_version = 1`) respecting AGENTS.md/SKILL.md.
    Init {
        /// Target repository directory (default: current directory).
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Override inferred test command.
        #[arg(long)]
        test_command: Option<String>,
        /// Overwrite an existing `.bellhop.toml`.
        #[arg(long)]
        force: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Manage Workspace Trust command approvals (`~/.config/bellhop-ai/approvals.toml`).
    Trust {
        #[command(subcommand)]
        action: TrustAction,
    },
    /// Run the Two-Tier Deterministic Truth Gate against a repository.
    Verify {
        /// Target repository directory (default: current directory).
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Base commit/branch ref for diff and fork-safe CI config loading.
        #[arg(long)]
        base: Option<String>,
        /// Expected commit SHA to verify against HEAD.
        #[arg(long)]
        commit: Option<String>,
        /// Allow expected commit SHA to be an ancestor rather than HEAD.
        #[arg(long)]
        allow_non_head: bool,
        /// Allow uncommitted changes outside scratch during local iteration (disabled in --ci).
        #[arg(long)]
        allow_dirty: bool,
        /// Fork-safe CI mode: reads `.bellhop.toml` from base ref and disables --unverified.
        #[arg(long)]
        ci: bool,
        /// Re-run passing tests a second time to catch flaky non-determinism.
        #[arg(long)]
        strict_flaky: bool,
        /// Task type (`bugfix` enables base-commit fail-to-pass verification when base is known).
        #[arg(long, value_enum, default_value_t = CliTaskType::General)]
        task_type: CliTaskType,
        /// Human-TTY-only escape hatch recording an UNVERIFIED audit entry.
        #[arg(long, requires = "reason")]
        unverified: bool,
        /// Explanation recorded in `.bellhop/unverified-audit.jsonl` when `--unverified` is set.
        #[arg(long, requires = "unverified")]
        reason: Option<String>,
        /// Test command timeout in seconds.
        #[arg(long, default_value_t = 300)]
        timeout: u64,
        /// Claimed changed file(s) to reconcile against `git diff` (repeatable).
        #[arg(long = "claim-file")]
        claim_files: Vec<String>,
        /// Optional output path for SARIF 2.1.0 JSON report (primarily in `--ci`).
        #[arg(long)]
        sarif: Option<PathBuf>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Stage 0-2 Pre-Flight Gap Check and repo-grounded starter prompt suggestions.
    Preflight {
        /// Target repository directory (default: current directory).
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Planned task prompt to inspect for missing scope/acceptance checks.
        #[arg(long)]
        prompt: Option<String>,
        /// Show repo-grounded starter prompt suggestions (useful when starting fresh).
        #[arg(long)]
        suggest: bool,
        /// Persist `.bellhop/active-spec.json` locking base SHA, anti-goals, and questions.
        #[arg(long)]
        write_spec: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Generate a `<2 KB` repo-reconciled `.bellhop/HANDOFF.md` for clean session resets.
    Handoff {
        /// Target repository directory (default: current directory).
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Explicit next atomic step to pin into HANDOFF.md.
        #[arg(long)]
        next: Option<String>,
        /// Run `verify` first and embed the live test receipt into HANDOFF.md.
        #[arg(long)]
        verify: bool,
        /// Allow dirty worktree when `--verify` is also passed.
        #[arg(long)]
        allow_dirty: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Verify `verified_at: <sha>` anchors and backticked repo paths/symbols in Markdown docs.
    CheckClaims {
        /// Markdown files to check (defaults to WORK_LOG.md and docs/adr/*.md).
        files: Vec<String>,
        /// Target repository directory (default: current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Append a plain-English, SHA-anchored entry to `WORK_LOG.md` from real Git commits.
    Digest {
        /// Target repository directory (default: current directory).
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Heading for the work-log entry.
        #[arg(long)]
        title: String,
        /// Optional base commit/branch ref to summarize `base..HEAD`.
        #[arg(long)]
        base: Option<String>,
        /// Plain-English summary note for human readers.
        #[arg(long)]
        summary: Option<String>,
        /// Rejected alternative to record (repeatable).
        #[arg(long = "rejected")]
        rejected: Vec<String>,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Audit env/API-key leaks, `.env` tracking, invisible-Unicode rules, and optional `selftest`.
    Doctor {
        /// Target repository directory (default: current directory).
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Run an isolated sandboxed self-test proving gate & handoff behavior locally.
        #[arg(long)]
        selftest: bool,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
    /// Run a 1-command sandboxed self-test proving Bellhop works locally.
    Selftest {
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum TrustAction {
    /// Check if a repo command is approved in Workspace Trust.
    Check {
        command: String,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Approve a repo command's SHA-256 fingerprint in Workspace Trust.
    Approve {
        command: String,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// List stored Workspace Trust approvals.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Revoke approvals for a repository (or a specific command).
    Revoke {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        command: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(err) => {
            anstream::eprintln!("Error: {err}");
            match err {
                BellhopError::Trust(_) => ExitCode::from(2),
                _ => ExitCode::from(1),
            }
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Commands::Init {
            repo,
            test_command,
            force,
            json,
        } => {
            let report = init_repo(&repo, test_command.as_deref(), force)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else if report.kept_existing {
                anstream::println!(
                    "Kept existing {} (use --force to overwrite).",
                    report.config_path.display()
                );
            } else {
                anstream::println!("Initialized {}", report.config_path.display());
                if !report.inferred_test_command.is_empty() {
                    anstream::println!("  test_command: {}", report.inferred_test_command);
                }
                if !report.instructions.agents_md.is_empty() {
                    anstream::println!(
                        "  respected AGENTS.md: {}",
                        report.instructions.agents_md.join(", ")
                    );
                }
                if !report.instructions.skill_md.is_empty() {
                    anstream::println!(
                        "  respected SKILL.md: {}",
                        report.instructions.skill_md.join(", ")
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Trust { action } => run_trust(action),
        Commands::Verify {
            repo,
            base,
            commit,
            allow_non_head,
            allow_dirty,
            ci,
            strict_flaky,
            task_type,
            unverified,
            reason,
            timeout,
            claim_files,
            sarif,
            json,
        } => {
            let is_human_tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            let opts = VerifyOptions {
                base_ref: base,
                expected_commit: commit,
                allow_non_head_commit: allow_non_head,
                allow_dirty,
                ci_mode: ci,
                strict_flaky,
                task_type: match task_type {
                    CliTaskType::General => TaskType::General,
                    CliTaskType::Bugfix => TaskType::Bugfix,
                },
                unverified_reason: if unverified { reason } else { None },
                is_human_tty,
                timeout_secs: timeout,
                approvals_path: None,
                sarif_out: sarif,
                claimed_files: claim_files,
            };
            let report = verify_repo(&repo, &opts)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                print_verify_report(&report);
            }
            Ok(ExitCode::from(report.exit_code()))
        }
        Commands::Preflight {
            repo,
            prompt,
            suggest,
            write_spec,
            json,
        } => {
            let report = run_preflight(&repo, prompt.as_deref(), write_spec)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                if report.stage == PreflightStage::Stage0Silent && !suggest {
                    anstream::println!(
                        "Preflight: clear & specific (0 questions; test_command: {}).",
                        if report.test_command.is_empty() {
                            "none"
                        } else {
                            &report.test_command
                        }
                    );
                } else if !report.questions.is_empty() {
                    anstream::println!("Pre-Flight Questions (defaults recommended):");
                    for (idx, q) in report.questions.iter().enumerate() {
                        anstream::println!("  {}. {} [default: {}]", idx + 1, q.question, q.default);
                    }
                    anstream::println!("\nPinned Anti-Goals:");
                    for g in &report.anti_goals {
                        anstream::println!("  - {g}");
                    }
                }
                if (suggest || prompt.is_none()) && !report.starter_prompts.is_empty() {
                    anstream::println!("\nSuggested Starter Prompts (grounded in this repo):");
                    for sp in &report.starter_prompts {
                        anstream::println!("  [{}]\n    {}", sp.title, sp.prompt);
                    }
                }
                if let Some(p) = &report.spec_path {
                    anstream::println!("\nSaved active spec: {}", p.display());
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Handoff {
            repo,
            next,
            verify,
            allow_dirty,
            json,
        } => {
            let verify_rep = if verify {
                Some(verify_repo(
                    &repo,
                    &VerifyOptions {
                        allow_dirty,
                        ..VerifyOptions::default()
                    },
                )?)
            } else {
                None
            };
            let report = generate_handoff(&repo, next.as_deref(), verify_rep.as_ref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                anstream::println!(
                    "Wrote {} ({} bytes / 2048 max)",
                    report.path.display(),
                    report.bytes
                );
                anstream::println!("  next: {}", report.next_step);
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::CheckClaims { files, repo, json } => {
            let report = check_claims(&repo, &files)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                anstream::println!(
                    "Checked {} file(s): {} verified, {} stale",
                    report.checked_files.len(),
                    report.verified_count,
                    report.stale_count
                );
                for f in &report.findings {
                    if f.status == bellhop_core::handoff::ClaimStatus::Stale {
                        anstream::println!(
                            "  [STALE] {}:{}: {} ({})",
                            f.source_file,
                            f.line,
                            f.claim,
                            f.detail
                        );
                    }
                }
            }
            Ok(if report.stale_count == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            })
        }
        Commands::Digest {
            repo,
            title,
            base,
            summary,
            rejected,
            json,
        } => {
            let rep = write_work_log_digest(
                &repo,
                base.as_deref(),
                &title,
                summary.as_deref(),
                &rejected,
                None,
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                anstream::println!(
                    "Updated {} ({} commits, {} files)",
                    rep.path.display(),
                    rep.commits_included,
                    rep.files_touched
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Doctor {
            repo,
            selftest,
            json,
        } => {
            let rep = run_doctor(Some(&repo), selftest, None)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                anstream::println!(
                    "bellhop-ai doctor: {}",
                    if rep.healthy { "HEALTHY" } else { "ISSUES FOUND" }
                );
                anstream::println!(
                    "  git: {}",
                    rep.git_version.as_deref().unwrap_or("NOT FOUND")
                );
                if !rep.env_leaks.is_empty() {
                    anstream::println!("  sensitive env vars visible (strip for subscription workers):");
                    for e in &rep.env_leaks {
                        anstream::println!("    - {}: {}", e.var_name, e.risk);
                    }
                }
                if !rep.tracked_dotenv_files.is_empty() {
                    anstream::println!(
                        "  [CRITICAL] Tracked .env file(s) in Git: {}",
                        rep.tracked_dotenv_files.join(", ")
                    );
                }
                if !rep.unicode_findings.is_empty() {
                    anstream::println!("  rules-file Unicode/comment findings:");
                    for u in &rep.unicode_findings {
                        anstream::println!(
                            "    - {}:{}:{} [{}] {}",
                            u.file,
                            u.line,
                            u.column,
                            u.codepoint,
                            u.description
                        );
                    }
                }
                if let Some(st) = &rep.selftest {
                    anstream::println!("\nSelftest ({}):", if st.passed { "PASS" } else { "FAIL" });
                    for c in &st.checks {
                        anstream::println!(
                            "  [{}] {}: {}",
                            if c.passed { "OK" } else { "FAIL" },
                            c.name,
                            c.detail
                        );
                    }
                }
            }
            Ok(if rep.healthy {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            })
        }
        Commands::Selftest { json } => {
            let st = run_selftest()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&st).unwrap());
            } else {
                anstream::println!("Selftest: {}", if st.passed { "PASS" } else { "FAIL" });
                for c in &st.checks {
                    anstream::println!(
                        "  [{}] {}: {}",
                        if c.passed { "OK" } else { "FAIL" },
                        c.name,
                        c.detail
                    );
                }
            }
            Ok(if st.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            })
        }
    }
}

fn print_verify_report(report: &VerifyReport) {
    anstream::println!("{}", report.headline);
    anstream::println!(
        "  repo: {}  head: {}{}",
        report.repo_root.display(),
        &report.head_sha[..report.head_sha.len().min(7)],
        report
            .branch
            .as_deref()
            .map(|b| format!(" ({b})"))
            .unwrap_or_default()
    );

    if let Some(rec) = &report.test_receipt {
        anstream::println!(
            "  tests ({:?}): total={} passed={} failed={} errors={} skipped={} ({} ms)",
            rec.runner,
            rec.total,
            rec.passed,
            rec.failed,
            rec.errors,
            rec.skipped,
            rec.duration_ms
        );
    }

    if !report.hard_blocks.is_empty() {
        anstream::println!("\nTier-1 Hard Blocks:");
        for b in &report.hard_blocks {
            anstream::println!("  - [{}] {}", b.rule_id, b.message);
        }
    }

    if !report.advisories.is_empty() {
        anstream::println!("\nTier-2 Advisories (non-blocking):");
        for a in &report.advisories {
            anstream::println!("  - [{}] {}", a.rule_id, a.message);
        }
    }

    if !report.human_review_focus.is_empty() {
        anstream::println!("\nHuman Review Focus:");
        for item in &report.human_review_focus {
            anstream::println!("  - {item}");
        }
    }

    if report.status != VerifyStatus::Blocked {
        anstream::println!("\nNot checked:");
        for item in &report.not_checked {
            anstream::println!("  - {item}");
        }
    }
}

fn run_trust(action: TrustAction) -> Result<ExitCode> {
    let store = ApprovalStore::default_store()?;
    match action {
        TrustAction::Check {
            command,
            repo,
            json,
        } => {
            let status = store.check(&repo, &command)?;
            if json {
                let payload = serde_json::json!({
                    "approved": status.approved,
                    "repo": status.repo,
                    "command": status.command,
                    "sha256": status.sha256,
                    "store_path": status.store_path,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            } else {
                let state = if status.approved { "APPROVED" } else { "UNTRUSTED" };
                anstream::println!(
                    "{state}: {} ({}) [{}]",
                    status.command,
                    status.repo,
                    status.sha256
                );
            }
            Ok(if status.approved {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            })
        }
        TrustAction::Approve {
            command,
            repo,
            json,
        } => {
            let rec = store.approve(&repo, &command)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rec).unwrap());
            } else {
                anstream::println!(
                    "Approved `{}` for {} (sha256: {})",
                    rec.command,
                    rec.repo,
                    rec.sha256
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        TrustAction::List { json } => {
            let items = store.list()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&items).unwrap());
            } else if items.is_empty() {
                anstream::println!("No Workspace Trust approvals stored.");
            } else {
                for rec in items {
                    anstream::println!(
                        "{}  {}  [{}]  {}",
                        rec.approved_at,
                        rec.repo,
                        rec.command,
                        rec.sha256
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        TrustAction::Revoke {
            repo,
            command,
            json,
        } => {
            let removed = store.revoke(&repo, command.as_deref())?;
            if json {
                let payload = serde_json::json!({ "removed": removed });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            } else {
                anstream::println!("Revoked {removed} approval(s).");
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}
