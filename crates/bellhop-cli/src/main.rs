//! Thin CLI entry point for `bellhop-ai`.

mod delegation;
mod hooks;
mod mcp;
mod phase3c;
mod phase3d;

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};

use bellhop_core::doctor::{run_doctor, run_selftest};
use bellhop_core::git::GitRunner;
use bellhop_core::global_config::GlobalConfig;
use bellhop_core::handoff::{check_claims, generate_handoff, write_work_log_digest};
use bellhop_core::init::init_repo_with_options;
use bellhop_core::preflight::{PreflightStage, run_preflight};
use bellhop_core::scoreboard::{HistoryEvent, HistoryEventKind, append_history_event};
use bellhop_core::trust::ApprovalStore;
use bellhop_core::verify::{
    RuleTier, TaskType, VerifyOptions, VerifyReport, VerifyStatus, all_rules,
    build_verify_report_schema_v1, lookup_rule, suggest_similar_rules, verify_repo,
};
use bellhop_core::waste::snooze_waste_warning;
use bellhop_core::{BellhopError, Result};

use delegation::{CliRole, CliScope, WorktreeAction};
use hooks::{CliHookEvent, CliHookHarness, CliHookScope, CliStopMode};

#[derive(Debug, Parser)]
#[command(
    name = "bellhop-ai",
    version = env!("BELLHOP_BUILD_VERSION"),
    about = "Local AI coding sidecar, Truth Gate, <2 KB session handoff, and cross-bucket delegation."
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliRuleTier {
    Tier1,
    Tier2,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Create a minimal `.bellhop.toml` (`schema_version = 1`) respecting AGENTS.md/SKILL.md.
    Init {
        /// Path to the Git repository (defaults to the current directory).
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Command Bellhop should run to test your project (auto-detected if omitted).
        #[arg(long)]
        test_command: Option<String>,
        /// Overwrite an existing `.bellhop.toml` (or `.bellhop/local.toml` in `--stealth` mode).
        #[arg(long)]
        force: bool,
        /// Zero-footprint mode for OSS/team repos: write `.bellhop/local.toml` and hide `.bellhop/` via `.git/info/exclude` without touching tracked files.
        #[arg(long)]
        stealth: bool,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Manage Workspace Trust command approvals (`~/.config/bellhop-ai/approvals.toml`).
    Trust {
        #[command(subcommand)]
        action: TrustAction,
    },
    /// Run the Two-Tier Deterministic Truth Gate against a repository.
    Verify(Box<VerifyArgs>),
    /// Explain a Truth Gate rule ID (tier, severity, exit code, why it exists, and how to fix it).
    Explain {
        /// Rule ID to explain (e.g. `test_forced_exit_zero`). Omit (or pass `--list`) to list all rules.
        #[arg(conflicts_with_all = ["list", "tier"])]
        rule_id: Option<String>,
        /// List all Truth Gate rules grouped by tier.
        #[arg(long)]
        list: bool,
        /// Filter listed rules to a specific tier (`tier1` or `tier2`).
        #[arg(long, value_enum)]
        tier: Option<CliRuleTier>,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
        /// Path to the repository containing `.bellhop.toml` custom rules (defaults to `.`).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Optional Git ref to load `.bellhop.toml` from (e.g. `origin/main` in CI).
        #[arg(long)]
        base: Option<String>,
    },
    /// Stage 0-2 Pre-Flight Gap Check and repo-grounded starter prompt suggestions.
    Preflight(Box<PreflightArgs>),
    /// Generate a `<2 KB` repo-reconciled `.bellhop/HANDOFF.md` for clean session resets.
    Handoff(Box<HandoffArgs>),
    /// Verify `verified_at: <sha>` anchors and backticked repo paths/symbols in Markdown docs.
    CheckClaims {
        /// Markdown files to check (defaults to `WORK_LOG.md` and `docs/adr/*.md`).
        files: Vec<String>,
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Append a plain-English, SHA-anchored entry to `WORK_LOG.md` from real Git commits.
    Digest(Box<DigestArgs>),
    /// Audit env/API-key leaks, `.env` tracking, invisible-Unicode rules, `W01`–`W07` waste warnings, and optional `selftest`.
    Doctor {
        /// Path to the Git repository (defaults to the current directory).
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Also run the sandboxed local `selftest` proving Bellhop works on this machine.
        #[arg(long)]
        selftest: bool,
        /// Snooze a waste warning ID (e.g. `W01_FLAGSHIP_FAST_HELPER`) for the current config hash.
        #[arg(long)]
        snooze: Option<String>,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Run a 1-command sandboxed self-test proving Bellhop works locally.
    Selftest {
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// One-time machine setup: detect installed CLIs and local loopback LLMs into config.toml.
    Setup {
        /// Skip probing local HTTP model endpoints (`oMLX`, `Ollama`, `LM Studio`).
        #[arg(long)]
        no_probe: bool,
        /// Show what `setup` would write without modifying `config.toml`.
        #[arg(long)]
        dry_run: bool,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// List configured or detected providers with billing route and quota status.
    Providers {
        /// Scan `$PATH` and local ports for installed AI CLIs instead of reading `config.toml`.
        #[arg(long)]
        detect: bool,
        /// Skip probing local HTTP model endpoints when `--detect` is used.
        #[arg(long)]
        no_probe: bool,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Show configured user role assignments (`lead`, `builder`, `fast_helper`, `blind_reviewer`, `rescue`).
    Roles {
        /// Path to a repository whose `.bellhop.toml` `[roles]` overrides should be applied.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Show resolved model and effort for each assigned provider.
        #[arg(long)]
        resolved: bool,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Manage short-path isolated Git worktrees for delegated tasks.
    Worktree {
        #[command(subcommand)]
        action: WorktreeAction,
    },
    /// Delegate a task to a role/provider inside an isolated worktree under the billing firewall.
    Delegate(Box<DelegateArgs>),
    /// Run a `MARCH` information-asymmetric blind cross-family review on a diff.
    Review(Box<ReviewArgs>),
    /// Rebase, re-verify via Truth Gate, and atomically CAS-land a task worktree onto target branch.
    Land {
        /// Task identifier whose worktree branch should be landed.
        task_id: String,
        /// Target branch to land onto (defaults to the repo's main/default branch).
        #[arg(long)]
        target: Option<String>,
        /// Delete the task branch and worktree after landing succeeds.
        #[arg(long)]
        delete_branch: bool,
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Native harness hook dispatcher (`claude`, `codex`, `agy`). Fast guardrail (not an OS sandbox); reads event JSON from stdin.
    Hook {
        /// AI coding harness invoking this hook (`claude`, `codex`, or `agy`).
        #[arg(value_enum)]
        harness: CliHookHarness,
        /// Hook lifecycle event to evaluate.
        #[arg(value_enum)]
        event: CliHookEvent,
        /// Optional repository path override (otherwise inferred from hook JSON or cwd).
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Override Stop hook behavior (`fast` = `<1s` deterministic checks; `full` = run `test_command`).
        #[arg(long, value_enum)]
        stop_mode: Option<CliStopMode>,
    },
    /// Install idempotent native hook entries into `.claude/`, `.codex/`, and `.agents/`/`~/.gemini/` (fast guardrails, not an OS sandbox).
    InstallHooks(Box<InstallHooksArgs>),
    /// Send a `<= 2 KB` repo snapshot to your designated advisor role for read-only next-step guidance.
    Advise(Box<AdviseArgs>),
    /// Run the ultra-thin 3-tool `stdio` MCP server (`delegate`, `verify`, `handoff`) for GUI hosts.
    Mcp,
    /// Manage per-project skills, specs, and MCP packages as verified copies from `~/.bellhop/library/`.
    Loadout {
        #[command(subcommand)]
        action: phase3c::LoadoutAction,
    },
    /// Show dated offline subscription perks (`local-execution` vs `cloud-execution`) and repo skills/MCPs.
    Perks(Box<phase3c::PerksArgs>),
    /// Show your local "With vs. Without Bellhop" scoreboard and per-model/harness drift from `history.jsonl`.
    Stats(Box<phase3d::StatsArgs>),
    /// Preview or write a scrubbed, zero-code/zero-path aggregate feedback packet (and optionally log `--fp`).
    Feedback(Box<phase3d::FeedbackArgs>),
    /// Replay 0-token Tier-1 Truth Gate diff rules across clean Git commits and compute the 95% Clopper-Pearson FPR bound.
    FprCheck(Box<phase3d::FprCheckArgs>),
    /// Run 0-token injected-cheat catch-rate benchmarks across diff-level Tier-1 rules with 95% Wilson CI.
    CatchRate(Box<phase3d::CatchRateArgs>),
}

#[derive(Debug, Args)]
struct VerifyArgs {
    /// Path to the Git repository (defaults to the current directory).
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// Base branch, tag, or commit SHA to compare changes against.
    #[arg(long)]
    base: Option<String>,
    /// Expected commit SHA or ref that HEAD must match.
    #[arg(long)]
    commit: Option<String>,
    /// Allow `--commit` to resolve to an ancestor instead of exact HEAD.
    #[arg(long)]
    allow_non_head: bool,
    /// Allow uncommitted working-tree edits during local iteration.
    #[arg(long)]
    allow_dirty: bool,
    /// Verify in a fresh detached worktree so untracked local files (e.g. `.env`) do not interfere.
    #[arg(long)]
    clean: bool,
    /// Verify a specific commit SHA or Git ref inside a fresh detached worktree.
    #[arg(long = "ref")]
    target_ref: Option<String>,
    /// Scan Git diffs and rule checks with zero config or Workspace Trust ceremony (skips test execution).
    #[arg(long)]
    rules_only: bool,
    /// Scan staged Git index changes only (for Git `pre-commit` hooks; implies `--rules-only`).
    #[arg(long)]
    staged: bool,
    /// Run in strict fork-safe CI mode (reads `.bellhop.toml` from `--base` and writes SARIF/summary).
    #[arg(long)]
    ci: bool,
    /// Run the test suite twice to catch flaky tests before landing.
    #[arg(long)]
    strict_flaky: bool,
    /// Task type (`bugfix` also verifies the new regression test fails on `--base`).
    #[arg(long, value_enum, default_value_t = CliTaskType::General)]
    task_type: CliTaskType,
    /// Human-TTY-only escape hatch to record an explicit unverified run (requires `--reason`).
    #[arg(long, requires = "reason")]
    unverified: bool,
    /// Plain-English explanation (>=8 chars) recorded when using `--unverified`.
    #[arg(long, requires = "unverified")]
    reason: Option<String>,
    /// Maximum seconds to wait for the test command before timing out (overrides `test_timeout_secs`; default 300).
    #[arg(long)]
    timeout: Option<u64>,
    /// File path the AI claimed to edit; fails if it differs from the real git diff (repeatable).
    #[arg(long = "claim-file")]
    claim_files: Vec<String>,
    /// Write a SARIF 2.1.0 report file for CI code-scanning integration.
    #[arg(long)]
    sarif: Option<PathBuf>,
    /// Print the v1 JSON Schema for `verify --json` output and exit.
    #[arg(
        long,
        conflicts_with_all = [
            "base",
            "commit",
            "allow_non_head",
            "allow_dirty",
            "clean",
            "target_ref",
            "rules_only",
            "staged",
            "ci",
            "strict_flaky",
            "unverified",
            "reason",
            "timeout",
            "claim_files",
            "sarif"
        ]
    )]
    schema: bool,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct PreflightArgs {
    /// Path to the Git repository (defaults to the current directory).
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// Task prompt to check for missing acceptance criteria or risky scope.
    #[arg(long)]
    prompt: Option<String>,
    /// Show ready-to-paste starter prompts grounded in this repo's real files.
    #[arg(long)]
    suggest: bool,
    /// Save the clarified spec and base SHA to `.bellhop/active-spec.json`.
    #[arg(long)]
    write_spec: bool,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct HandoffArgs {
    /// Path to the Git repository (defaults to the current directory).
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// Plain-English next atomic step to preserve for the next session.
    #[arg(long)]
    next: Option<String>,
    /// Run `verify` first and record the real pass/block status in the handoff.
    #[arg(long)]
    verify: bool,
    /// Allow uncommitted changes when `--verify` is passed.
    #[arg(long)]
    allow_dirty: bool,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct DigestArgs {
    /// Path to the Git repository (defaults to the current directory).
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// Heading for this `WORK_LOG.md` entry.
    #[arg(long)]
    title: String,
    /// Base commit or branch to summarize commits from.
    #[arg(long)]
    base: Option<String>,
    /// Optional one-line plain-English summary of what changed and why.
    #[arg(long)]
    summary: Option<String>,
    /// Rejected alternative to record for future sessions (repeatable).
    #[arg(long = "rejected")]
    rejected: Vec<String>,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct DelegateArgs {
    /// Short task identifier (used to name the isolated worktree and branch).
    task_id: String,
    /// Instructions for the delegated worker.
    #[arg(long)]
    prompt: String,
    /// Role to route this task to (`lead`, `builder`, `fast-helper`, `blind-reviewer`, `rescue`).
    #[arg(long, value_enum, default_value_t = CliRole::Builder)]
    role: CliRole,
    /// Explicit provider name from `config.toml` (overrides role routing).
    #[arg(long)]
    provider: Option<String>,
    /// Execution scope (`read-only` or `worktree-write` in an isolated branch).
    #[arg(long, value_enum, default_value_t = CliScope::ReadOnly)]
    scope: CliScope,
    /// Explicit model override for the delegated worker.
    #[arg(long)]
    model: Option<String>,
    /// Explicit reasoning effort override for the delegated worker (`low|medium|high|xhigh`).
    #[arg(long)]
    effort: Option<String>,
    /// Base branch or ref for new worktrees (useful for continuing an existing task branch).
    #[arg(long)]
    from_branch: Option<String>,
    /// Maximum seconds to let the worker run before terminating its process group.
    #[arg(long, default_value_t = 1800)]
    timeout: u64,
    /// Path to the Git repository (defaults to the current directory).
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct ReviewArgs {
    /// Path to the Git repository (defaults to the current directory).
    #[arg(default_value = ".")]
    repo: PathBuf,
    /// Base commit or branch to diff against for review.
    #[arg(long)]
    base: String,
    /// Builder provider name (ensures reviewer uses a different model family).
    #[arg(long)]
    builder_provider: Option<String>,
    /// Short task specification passed to the blind reviewer (no worker narrative).
    #[arg(long)]
    spec: Option<String>,
    /// Print the stripped blind-review prompt and risk cues without calling a model.
    #[arg(long)]
    dry_run: bool,
    /// Maximum seconds to wait for the reviewer model.
    #[arg(long, default_value_t = 300)]
    timeout: u64,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct InstallHooksArgs {
    /// Specific harness(es) to install hooks for (defaults to all supported harnesses).
    #[arg(long = "harness", value_enum)]
    harnesses: Vec<CliHookHarness>,
    /// Install per-project or user-global (`--scope user`) hooks.
    #[arg(long, value_enum, default_value_t = CliHookScope::Project)]
    scope: CliHookScope,
    /// Path to the Git repository (defaults to the current directory).
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Explicit path to the `bellhop-ai` binary recorded in hook configs.
    #[arg(long)]
    binary: Option<PathBuf>,
    /// Show which hook config files would change without writing to disk.
    #[arg(long)]
    dry_run: bool,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct AdviseArgs {
    /// Specific question for the read-only Meta-Advisor.
    #[arg(long)]
    question: String,
    /// Explicit provider name from `config.toml` (defaults to a cross-family advisor).
    #[arg(long)]
    provider: Option<String>,
    /// Build and print the `<= 2 KB` JSON packet without spending tokens.
    #[arg(long)]
    dry_run: bool,
    /// Maximum seconds to wait for the advisor model.
    #[arg(long, default_value_t = 120)]
    timeout: u64,
    /// Path to the Git repository (defaults to the current directory).
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Subcommand)]
enum TrustAction {
    /// Check if a command is SHA-256 approved for a repo (e.g. `bellhop-ai trust check "pytest"` or `--from-config`).
    Check {
        /// Command string to check (omit when passing `--from-config`).
        command: Option<String>,
        /// Read `test_command` from `<repo>/.bellhop.toml` instead of passing `<COMMAND>`.
        #[arg(long)]
        from_config: bool,
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Approve a command (or `.bellhop.toml` `test_command` with `--from-config`) for Workspace Trust.
    Approve {
        /// Command string to approve (omit when passing `--from-config`).
        command: Option<String>,
        /// Read `test_command` from `<repo>/.bellhop.toml` instead of passing `<COMMAND>`.
        #[arg(long)]
        from_config: bool,
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// List all SHA-256 Workspace Trust approvals stored on this machine.
    List {
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Revoke stored Workspace Trust approval(s) for a repository.
    Revoke {
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Specific command to revoke (revokes all approvals for the repo if omitted).
        #[arg(long)]
        command: Option<String>,
        /// Print machine-readable JSON instead of plain text.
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
            stealth,
            json,
        } => cmd_init(repo, test_command, force, stealth, json),
        Commands::Trust { action } => run_trust(action),
        Commands::Verify(args) => {
            if args.schema {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&build_verify_report_schema_v1()).unwrap()
                );
                return Ok(ExitCode::SUCCESS);
            }
            let VerifyArgs {
                repo,
                base,
                commit,
                allow_non_head,
                allow_dirty,
                clean,
                target_ref,
                rules_only,
                staged,
                ci,
                strict_flaky,
                task_type,
                unverified,
                reason,
                timeout,
                claim_files,
                sarif,
                schema: _,
                json,
            } = *args;
            let is_human_tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            let opts = VerifyOptions {
                base_ref: base,
                expected_commit: commit,
                allow_non_head_commit: allow_non_head,
                allow_dirty,
                clean_worktree: clean,
                target_ref,
                rules_only: rules_only || staged,
                staged,
                skip_tests: false,
                ci_mode: ci,
                strict_flaky,
                task_type: match task_type {
                    CliTaskType::General => TaskType::General,
                    CliTaskType::Bugfix => TaskType::Bugfix,
                },
                unverified_reason: if unverified { reason } else { None },
                is_human_tty,
                prompt_trust_if_interactive: is_human_tty && !json,
                show_progress: !json,
                timeout_secs: timeout.unwrap_or(300),
                timeout_override: timeout.is_some(),
                approvals_path: None,
                sarif_out: sarif,
                claimed_files: claim_files,
            };
            let report = verify_repo(&repo, &opts)?;
            let mut ev = HistoryEvent::now(HistoryEventKind::Verify);
            ev.tier1_verdict = Some(match report.status {
                VerifyStatus::Passed => "passed".into(),
                VerifyStatus::Blocked => "blocked".into(),
                VerifyStatus::Unverified => "unverified".into(),
            });
            ev.tier1_rule_ids = report
                .hard_blocks
                .iter()
                .map(|f| f.rule_id.clone())
                .collect();
            ev.tier2_rule_ids = report
                .advisories
                .iter()
                .map(|f| f.rule_id.clone())
                .collect();
            ev.user_fp_override = report.status == VerifyStatus::Unverified;
            let _ = append_history_event(None, &ev);
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                print_verify_report(&report);
                ring_tty_chime(json);
            }
            Ok(ExitCode::from(report.exit_code()))
        }
        Commands::Explain {
            rule_id,
            list,
            tier,
            json,
            repo,
            base,
        } => cmd_explain(rule_id, list, tier, json, &repo, base.as_deref()),
        Commands::Preflight(args) => {
            let PreflightArgs {
                repo,
                prompt,
                suggest,
                write_spec,
                json,
            } = *args;
            cmd_preflight(repo, prompt, suggest, write_spec, json)
        }
        Commands::Handoff(args) => {
            let HandoffArgs {
                repo,
                next,
                verify,
                allow_dirty,
                json,
            } = *args;
            let verify_rep = if verify {
                Some(verify_repo(
                    &repo,
                    &VerifyOptions {
                        allow_dirty,
                        show_progress: !json,
                        ..VerifyOptions::default()
                    },
                )?)
            } else {
                None
            };
            let report = generate_handoff(&repo, next.as_deref(), verify_rep.as_ref())?;
            let mut ev = HistoryEvent::now(HistoryEventKind::Handoff);
            ev.handoff_bytes = Some(report.bytes);
            if let Some(ref vr) = verify_rep {
                ev.tier1_verdict = Some(match vr.status {
                    VerifyStatus::Passed => "passed".into(),
                    VerifyStatus::Blocked => "blocked".into(),
                    VerifyStatus::Unverified => "unverified".into(),
                });
                ev.tier1_rule_ids = vr.hard_blocks.iter().map(|f| f.rule_id.clone()).collect();
                ev.tier2_rule_ids = vr.advisories.iter().map(|f| f.rule_id.clone()).collect();
            }
            let _ = append_history_event(None, &ev);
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
        Commands::CheckClaims { files, repo, json } => cmd_check_claims(files, repo, json),
        Commands::Digest(args) => {
            let DigestArgs {
                repo,
                title,
                base,
                summary,
                rejected,
                json,
            } = *args;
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
            snooze,
            json,
        } => cmd_doctor(repo, selftest, snooze, json),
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
        Commands::Setup {
            no_probe,
            dry_run,
            json,
        } => delegation::cmd_setup(no_probe, dry_run, json),
        Commands::Providers {
            detect,
            no_probe,
            json,
        } => delegation::cmd_providers(detect, no_probe, json),
        Commands::Roles { repo, resolved, json } => delegation::cmd_roles(repo, resolved, json),
        Commands::Worktree { action } => delegation::cmd_worktree(action),
        Commands::Delegate(args) => {
            let DelegateArgs {
                task_id,
                prompt,
                role,
                provider,
                scope,
                model,
                effort,
                from_branch,
                timeout,
                repo,
                json,
            } = *args;
            delegation::cmd_delegate(
                task_id,
                prompt,
                role,
                provider,
                scope,
                model,
                effort,
                from_branch,
                timeout,
                repo,
                json,
            )
        }
        Commands::Review(args) => {
            let ReviewArgs {
                repo,
                base,
                builder_provider,
                spec,
                dry_run,
                timeout,
                json,
            } = *args;
            delegation::cmd_review(repo, base, builder_provider, spec, dry_run, timeout, json)
        }
        Commands::Land {
            task_id,
            target,
            delete_branch,
            repo,
            json,
        } => delegation::cmd_land(task_id, target, delete_branch, repo, json),
        Commands::Hook {
            harness,
            event,
            repo,
            stop_mode,
        } => hooks::cmd_hook(harness, event, repo, stop_mode),
        Commands::InstallHooks(args) => {
            let InstallHooksArgs {
                harnesses,
                scope,
                repo,
                binary,
                dry_run,
                json,
            } = *args;
            hooks::cmd_install_hooks(harnesses, scope, repo, binary, dry_run, json)
        }
        Commands::Advise(args) => {
            let AdviseArgs {
                question,
                provider,
                dry_run,
                timeout,
                repo,
                json,
            } = *args;
            delegation::cmd_advise(repo, question, provider, dry_run, timeout, json)
        }
        Commands::Mcp => mcp::cmd_mcp(),
        Commands::Loadout { action } => phase3c::cmd_loadout(action),
        Commands::Perks(args) => phase3c::cmd_perks(*args),
        Commands::Stats(args) => phase3d::cmd_stats(*args),
        Commands::Feedback(args) => phase3d::cmd_feedback(*args),
        Commands::FprCheck(args) => phase3d::cmd_fpr_check(*args),
        Commands::CatchRate(args) => phase3d::cmd_catch_rate(*args),
    }
}

fn load_custom_rules_for_explain(
    repo: &Path,
    base: Option<&str>,
) -> Result<Vec<bellhop_core::config::CustomRuleConfig>> {
    if let Some(base_ref) = base {
        let git = bellhop_core::git::GitRunner::discover(repo)?;
        return match git.show_file_at_ref(base_ref, ".bellhop.toml")? {
            Some(text) => Ok(bellhop_core::config::ProjectConfig::parse_str(&text)?
                .config
                .custom_rules),
            None => Ok(Vec::new()),
        };
    }
    let cfg_path = repo.join(".bellhop.toml");
    let local_path = repo.join(".bellhop").join("local.toml");
    if !cfg_path.is_file() && !local_path.is_file() {
        return Ok(Vec::new());
    }
    Ok(bellhop_core::config::ProjectConfig::load_from_repo(repo)?
        .config
        .custom_rules)
}

fn custom_rule_explain_json(r: &bellhop_core::config::CustomRuleConfig) -> serde_json::Value {
    use bellhop_core::config::CustomRuleSeverity;
    let (tier, severity, exit_code_impact, mutable) = match r.severity {
        CustomRuleSeverity::HardBlock => ("tier1_hard_block", "error", 2u8, false),
        CustomRuleSeverity::Advisory => ("tier2_advisory", "warning", 0u8, true),
    };
    serde_json::json!({
        "id": r.rule_id,
        "source": "custom",
        "tier": tier,
        "severity": severity,
        "exit_code_impact": exit_code_impact,
        "mutable": mutable,
        "triggers_in_rules_only": true,
        "match_scope": r.match_scope,
        "include": r.include,
        "exclude": r.exclude,
        "pattern": r.pattern,
        "summary": r.message.trim(),
        "why": format!("Project-configured custom rule in .bellhop.toml (scope: {:?}).", r.match_scope),
        "remediation": r.remediation.trim(),
    })
}

fn cmd_explain(
    rule_id: Option<String>,
    list: bool,
    tier: Option<CliRuleTier>,
    json: bool,
    repo: &Path,
    base: Option<&str>,
) -> Result<ExitCode> {
    use bellhop_core::config::CustomRuleSeverity;

    if !list
        && let Some(ref id) = rule_id
        && let Some(spec) = lookup_rule(id)
    {
        if json {
            let payload = serde_json::json!({
                "schema_version": 1,
                "rule": spec,
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            return Ok(ExitCode::SUCCESS);
        }

        let tier_label = match spec.tier {
            RuleTier::Tier1HardBlock => "Tier-1 Hard Block (exit code 2; cannot be muted)",
            RuleTier::Tier2Advisory => "Tier-2 Advisory (exit code 0; mutable via muted_advisories)",
        };
        let severity_label = match spec.severity {
            bellhop_core::verify::RuleSeverity::Error => "error",
            bellhop_core::verify::RuleSeverity::Warning => "warning",
        };
        anstream::println!("Rule: {}", spec.id);
        anstream::println!("Tier: {tier_label}");
        anstream::println!("Severity: {severity_label}");
        anstream::println!(
            "Runs in --rules-only: {}",
            if spec.triggers_in_rules_only {
                "yes"
            } else {
                "no (requires test execution)"
            }
        );
        anstream::println!("Summary: {}", spec.summary);
        anstream::println!("Why: {}", spec.why);
        anstream::println!("Remediation: {}", spec.remediation);
        return Ok(ExitCode::SUCCESS);
    }

    let custom_rules = load_custom_rules_for_explain(repo, base)?;

    if list || rule_id.is_none() {
        let rules: Vec<_> = all_rules()
            .iter()
            .filter(|r| match tier {
                None => true,
                Some(CliRuleTier::Tier1) => r.tier == RuleTier::Tier1HardBlock,
                Some(CliRuleTier::Tier2) => r.tier == RuleTier::Tier2Advisory,
            })
            .collect();
        let filtered_custom: Vec<_> = custom_rules
            .iter()
            .filter(|r| match tier {
                None => true,
                Some(CliRuleTier::Tier1) => r.severity == CustomRuleSeverity::HardBlock,
                Some(CliRuleTier::Tier2) => r.severity == CustomRuleSeverity::Advisory,
            })
            .collect();

        if json {
            let mut payload = serde_json::json!({
                "schema_version": 1,
                "rules": rules,
            });
            if !filtered_custom.is_empty()
                && let Some(obj) = payload.as_object_mut()
            {
                let custom_json: Vec<_> = filtered_custom
                    .iter()
                    .map(|r| custom_rule_explain_json(r))
                    .collect();
                obj.insert("custom_rules".to_string(), serde_json::Value::Array(custom_json));
            }
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            return Ok(ExitCode::SUCCESS);
        }

        let tier1: Vec<_> = rules
            .iter()
            .copied()
            .filter(|r| r.tier == RuleTier::Tier1HardBlock)
            .collect();
        let tier2: Vec<_> = rules
            .iter()
            .copied()
            .filter(|r| r.tier == RuleTier::Tier2Advisory)
            .collect();

        if !tier1.is_empty() {
            anstream::println!("Tier-1 Hard Blocks (exit code 2; cannot be muted):");
            for r in tier1 {
                anstream::println!("  - {}: {}", r.id, r.summary);
            }
        }
        if !tier2.is_empty() {
            if tier.is_none() {
                anstream::println!();
            }
            anstream::println!("Tier-2 Advisories (exit code 0; mutable via muted_advisories):");
            for r in tier2 {
                anstream::println!("  - {}: {}", r.id, r.summary);
            }
        }
        if !filtered_custom.is_empty() {
            anstream::println!();
            anstream::println!("Custom Rules (.bellhop.toml):");
            for r in filtered_custom {
                let kind = match r.severity {
                    CustomRuleSeverity::HardBlock => "hard_block",
                    CustomRuleSeverity::Advisory => "advisory",
                };
                anstream::println!("  - {} [{kind}]: {}", r.rule_id, r.message.trim());
            }
        }
        return Ok(ExitCode::SUCCESS);
    }

    let id = rule_id.expect("rule_id checked above");
    if let Some(spec) = lookup_rule(&id) {
        if json {
            let payload = serde_json::json!({
                "schema_version": 1,
                "rule": spec,
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            return Ok(ExitCode::SUCCESS);
        }

        let tier_label = match spec.tier {
            RuleTier::Tier1HardBlock => "Tier-1 Hard Block (exit code 2; cannot be muted)",
            RuleTier::Tier2Advisory => "Tier-2 Advisory (exit code 0; mutable via muted_advisories)",
        };
        let severity_label = match spec.severity {
            bellhop_core::verify::RuleSeverity::Error => "error",
            bellhop_core::verify::RuleSeverity::Warning => "warning",
        };
        anstream::println!("Rule: {}", spec.id);
        anstream::println!("Tier: {tier_label}");
        anstream::println!("Severity: {severity_label}");
        anstream::println!(
            "Runs in --rules-only: {}",
            if spec.triggers_in_rules_only {
                "yes"
            } else {
                "no (requires test execution)"
            }
        );
        anstream::println!("Summary: {}", spec.summary);
        anstream::println!("Why: {}", spec.why);
        anstream::println!("Remediation: {}", spec.remediation);
        return Ok(ExitCode::SUCCESS);
    }

    if let Some(custom) = custom_rules
        .iter()
        .find(|r| r.rule_id.eq_ignore_ascii_case(id.trim()))
    {
        if json {
            let payload = serde_json::json!({
                "schema_version": 1,
                "rule": custom_rule_explain_json(custom),
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            return Ok(ExitCode::SUCCESS);
        }

        let tier_label = match custom.severity {
            CustomRuleSeverity::HardBlock => "Tier-1 Hard Block (custom; exit code 2; cannot be muted)",
            CustomRuleSeverity::Advisory => "Tier-2 Advisory (custom; exit code 0; mutable via muted_advisories)",
        };
        let severity_label = match custom.severity {
            CustomRuleSeverity::HardBlock => "error",
            CustomRuleSeverity::Advisory => "warning",
        };
        anstream::println!("Rule: {}", custom.rule_id);
        anstream::println!("Source: .bellhop.toml (custom)");
        anstream::println!("Tier: {tier_label}");
        anstream::println!("Severity: {severity_label}");
        anstream::println!("Match scope: {:?}", custom.match_scope);
        anstream::println!("Pattern: {}", custom.pattern);
        if !custom.include.is_empty() {
            anstream::println!("Include: {}", custom.include.join(", "));
        }
        if !custom.exclude.is_empty() {
            anstream::println!("Exclude: {}", custom.exclude.join(", "));
        }
        anstream::println!("Summary: {}", custom.message.trim());
        anstream::println!("Remediation: {}", custom.remediation.trim());
        return Ok(ExitCode::SUCCESS);
    }

    let suggestions = suggest_similar_rules(&id, 3);
    let did_you_mean = if suggestions.is_empty() {
        String::new()
    } else {
        format!(" Did you mean: {}?", suggestions.join(", "))
    };
    Err(BellhopError::Config(format!(
        "Unknown Truth Gate rule '{}'.{} Run `bellhop-ai explain --list` to see all rules.",
        id.trim(),
        did_you_mean
    )))
}

fn cmd_init(
    repo: PathBuf,
    test_command: Option<String>,
    force: bool,
    stealth: bool,
    json: bool,
) -> Result<ExitCode> {
    let report = init_repo_with_options(&repo, test_command.as_deref(), force, stealth)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else if report.kept_existing {
        anstream::println!(
            "Kept existing {} (use --force to overwrite).",
            report.config_path.display()
        );
    } else {
        anstream::println!("Initialized {}", report.config_path.display());
        if report.stealth {
            anstream::println!(
                "  stealth mode: zero tracked files touched (.bellhop/local.toml)."
            );
            if report.excluded_via_git_info {
                anstream::println!("  excluded `.bellhop/` via `.git/info/exclude`.");
            }
            let approve_cmd = if repo == std::path::Path::new(".") {
                "bellhop-ai trust approve --from-config".to_string()
            } else {
                format!(
                    "bellhop-ai trust approve --from-config --repo \"{}\"",
                    repo.display()
                )
            };
            anstream::println!(
                "  next: run `{approve_cmd}` and optionally `bellhop-ai install-hooks --harness <claude|codex|agy> --scope user`."
            );
        }
        if !report.inferred_test_command.is_empty() {
            anstream::println!("  test_command: {}", report.inferred_test_command);
            if report.inferred_test_command.contains(".venv/")
                || report.inferred_test_command.contains("venv/")
            {
                anstream::println!(
                    "  tip: confirm this is the interpreter your real tests use (override with --test-command)."
                );
            }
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
    if !json && !report.is_git_repo {
        anstream::println!(
            "  tip: This folder is not a Git repository yet — run `git init` so Bellhop can track diffs and give you an undo net."
        );
    } else if !json && !report.bellhop_dir_ignored {
        anstream::println!(
            "  warning: .bellhop/ is not ignored by Git — add `.bellhop/` to .gitignore so session handoffs and scratch files stay untracked."
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_preflight(
    repo: PathBuf,
    prompt: Option<String>,
    suggest: bool,
    write_spec: bool,
    json: bool,
) -> Result<ExitCode> {
    let report = run_preflight(&repo, prompt.as_deref(), write_spec)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
        return Ok(ExitCode::SUCCESS);
    }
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
    Ok(ExitCode::SUCCESS)
}

fn cmd_check_claims(files: Vec<String>, repo: PathBuf, json: bool) -> Result<ExitCode> {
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

fn cmd_doctor(
    repo: PathBuf,
    selftest: bool,
    snooze: Option<String>,
    json: bool,
) -> Result<ExitCode> {
    if let Some(warning_id) = snooze {
        let root = GitRunner::discover(&repo)
            .ok()
            .map(|g| g.repo_root().to_path_buf());
        let gcfg = GlobalConfig::load_or_default(None)
            .ok()
            .map(|(_, l)| l.config);
        let path = snooze_waste_warning(&warning_id, root.as_deref(), gcfg.as_ref(), None)?;
        if !json {
            anstream::println!("Snoozed {warning_id} in {}", path.display());
        }
    }

    let rep = run_doctor(Some(&repo), selftest, None)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&rep).unwrap());
        return Ok(if rep.healthy {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(2)
        });
    }
    anstream::println!(
        "bellhop-ai doctor: {}",
        if rep.healthy { "HEALTHY" } else { "ISSUES FOUND" }
    );
    anstream::println!(
        "  git: {}",
        rep.git_version.as_deref().unwrap_or("NOT FOUND")
    );
    if rep.repo_root.is_none() {
        anstream::println!(
            "  repo: not a Git repository yet — run `git init` to create an undo net and enable diff/verify checks"
        );
    }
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
    let active_waste: Vec<_> = rep.waste_warnings.iter().filter(|w| !w.snoozed).collect();
    if !active_waste.is_empty() {
        anstream::println!("  waste/optimization warnings (snooze with `--snooze <ID>`):");
        for w in active_waste {
            anstream::println!("    - [{}] {} (hint: {})", w.id, w.message, w.hint);
        }
    }
    if let Some(cs) = &rep.codex_windows_sandbox {
        if cs.initialized {
            anstream::println!("  codex windows sandbox: OK ({})", cs.codex_home.display());
        } else {
            anstream::println!(
                "  [WARN] codex windows sandbox: {} ({})",
                cs.detail,
                cs.codex_home.display()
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
    Ok(if rep.healthy {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    })
}

fn print_verify_report(report: &VerifyReport) {
    anstream::println!("{}", report.headline);
    anstream::println!(
        "  repo: {}  head: {}{}{}{}",
        report.repo_root.display(),
        &report.head_sha[..report.head_sha.len().min(7)],
        report
            .branch
            .as_deref()
            .map(|b| format!(" ({b})"))
            .unwrap_or_default(),
        if report.verified_in_clean_worktree {
            " [clean worktree]"
        } else {
            ""
        },
        if report.rules_only {
            " [rules-only]"
        } else {
            ""
        }
    );

    if report.rules_only && report.test_receipt.is_none() {
        anstream::println!("  tests: NOT RUN (--rules-only mode; verification incomplete)");
    }

    if let Some(rec) = &report.test_receipt {
        if rec.timed_out || rec.partial {
            let reason = if rec.timed_out {
                format!("timed out after {:.1}s", rec.duration_ms as f64 / 1000.0)
            } else {
                format!("killed/incomplete, exit {}", rec.exit_code)
            };
            anstream::println!(
                "  tests ({:?}): INCOMPLETE ({reason}, partial: passed={} failed={} errors={} skipped={} collected={}) ({} ms)",
                rec.runner,
                rec.passed,
                rec.failed,
                rec.errors,
                rec.skipped,
                rec.total,
                rec.duration_ms
            );
        } else {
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

    if !report.hard_blocks.is_empty() || !report.advisories.is_empty() {
        anstream::println!(
            "\nTip: run `bellhop-ai explain <rule_id>` for why a rule triggered and how to fix it."
        );
    }

    print_human_review_focus(&report.human_review_focus);

    if report.status != VerifyStatus::Blocked {
        anstream::println!("\nNot checked:");
        for item in &report.not_checked {
            anstream::println!("  - {item}");
        }
    }
}

pub(crate) fn print_human_review_focus(items: &[String]) {
    if !items.is_empty() {
        anstream::println!("\nHuman Review Focus:");
        for item in items {
            anstream::println!("  - {item}");
        }
    }
}

pub(crate) fn ring_tty_chime(json: bool) {
    if !json && std::io::stdout().is_terminal() && std::io::stderr().is_terminal() {
        use std::io::Write;
        let _ = std::io::stderr().write_all(b"\x07");
        let _ = std::io::stderr().flush();
    }
}

fn resolve_trust_command(
    repo: &std::path::Path,
    command: Option<String>,
    from_config: bool,
) -> Result<String> {
    if from_config {
        let loaded = bellhop_core::config::ProjectConfig::load_from_repo(repo)?;
        let cmd = loaded.config.test_command.trim().to_string();
        if cmd.is_empty() {
            return Err(BellhopError::Config(
                "No `test_command` configured in `.bellhop.toml`.".into(),
            ));
        }
        return Ok(cmd);
    }
    match command {
        Some(cmd) if !cmd.trim().is_empty() => Ok(cmd),
        _ => Err(BellhopError::Config(
            "Pass `<COMMAND>` (e.g. `bellhop-ai trust check \"cargo test\"`) or `--from-config`."
                .into(),
        )),
    }
}

fn run_trust(action: TrustAction) -> Result<ExitCode> {
    let store = ApprovalStore::default_store()?;
    match action {
        TrustAction::Check {
            command,
            from_config,
            repo,
            json,
        } => {
            let cmd = resolve_trust_command(&repo, command, from_config)?;
            let status = store.check(&repo, &cmd)?;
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
            from_config,
            repo,
            json,
        } => {
            let cmd = resolve_trust_command(&repo, command, from_config)?;
            let rec = store.approve(&repo, &cmd)?;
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
