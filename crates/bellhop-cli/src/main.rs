//! Thin CLI entry point for `bellhop-ai`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use bellhop_core::init::init_repo;
use bellhop_core::trust::ApprovalStore;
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
