//! CLI handlers for `v0.3` native harness hooks (`hook`, `install-hooks`).

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::ValueEnum;

use bellhop_core::Result;
use bellhop_core::config::StopHookMode;
use bellhop_core::hooks::install::{HookInstallScope, InstallHooksOptions, install_hooks};
use bellhop_core::hooks::{HookEvent, HookHarness, dispatch_hook_with_mode};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliHookHarness {
    Claude,
    Codex,
    Agy,
    Git,
}

impl From<CliHookHarness> for HookHarness {
    fn from(val: CliHookHarness) -> Self {
        match val {
            CliHookHarness::Claude => HookHarness::Claude,
            CliHookHarness::Codex => HookHarness::Codex,
            CliHookHarness::Agy => HookHarness::Agy,
            CliHookHarness::Git => HookHarness::Git,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliHookEvent {
    PreToolUse,
    Stop,
    PreCompact,
    SessionStart,
    PreInvocation,
    PostInvocation,
}

impl From<CliHookEvent> for HookEvent {
    fn from(val: CliHookEvent) -> Self {
        match val {
            CliHookEvent::PreToolUse => HookEvent::PreToolUse,
            CliHookEvent::Stop => HookEvent::Stop,
            CliHookEvent::PreCompact => HookEvent::PreCompact,
            CliHookEvent::SessionStart => HookEvent::SessionStart,
            CliHookEvent::PreInvocation => HookEvent::PreInvocation,
            CliHookEvent::PostInvocation => HookEvent::PostInvocation,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliHookScope {
    Project,
    User,
}

impl From<CliHookScope> for HookInstallScope {
    fn from(val: CliHookScope) -> Self {
        match val {
            CliHookScope::Project => HookInstallScope::Project,
            CliHookScope::User => HookInstallScope::User,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliStopMode {
    Fast,
    Full,
}

impl From<CliStopMode> for StopHookMode {
    fn from(val: CliStopMode) -> Self {
        match val {
            CliStopMode::Fast => StopHookMode::Fast,
            CliStopMode::Full => StopHookMode::Full,
        }
    }
}

pub fn cmd_hook(
    harness: CliHookHarness,
    event: CliHookEvent,
    repo: Option<PathBuf>,
    stop_mode: Option<CliStopMode>,
) -> Result<ExitCode> {
    if matches!(harness, CliHookHarness::Claude) {
        // Suppress Rust's default stderr panic printer so catch_unwind fail-open
        // stays silent for Claude Code.
        std::panic::set_hook(Box::new(|_| {}));
    }

    let stdin_json = if std::io::stdin().is_terminal() {
        "{}".to_string()
    } else {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        buf
    };

    let outcome = dispatch_hook_with_mode(
        harness.into(),
        event.into(),
        &stdin_json,
        repo.as_deref(),
        stop_mode.map(Into::into),
    );
    if let Some(err) = &outcome.stderr {
        eprintln!("{err}");
    }
    if let Some(out) = &outcome.stdout {
        println!("{out}");
    }
    Ok(ExitCode::from(outcome.exit_code))
}

pub fn cmd_install_hooks(
    harnesses: Vec<CliHookHarness>,
    scope: CliHookScope,
    repo: PathBuf,
    binary: Option<PathBuf>,
    dry_run: bool,
    json: bool,
) -> Result<ExitCode> {
    let opts = InstallHooksOptions {
        repo: Some(repo),
        harnesses: harnesses.into_iter().map(Into::into).collect(),
        scope: scope.into(),
        binary_override: binary,
        dry_run,
    };
    let report = install_hooks(&opts)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        anstream::println!(
            "bellhop-ai install-hooks ({:?}{}) -> {}",
            report.scope,
            if report.dry_run { ", dry-run" } else { "" },
            report.binary_path
        );
        for cfg in &report.configs {
            anstream::println!(
                "  [{:?}] {} ({}) — events: {}",
                cfg.harness,
                cfg.config_path.display(),
                if cfg.changed {
                    if report.dry_run { "would update" } else { "updated" }
                } else {
                    "unchanged"
                },
                cfg.events.join(", ")
            );
            if let Some(note) = &cfg.note {
                anstream::println!("    note: {note}");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
