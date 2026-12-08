//! Thin CLI entry point for `bellhop-ai`.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

use bellhop_core::init::init_repo;
use bellhop_core::trust::ApprovalStore;
use bellhop_core::verify::{TaskType, VerifyOptions, VerifyStatus, verify_repo};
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
    }
}

fn print_verify_report(report: &bellhop_core::verify::VerifyReport) {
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
