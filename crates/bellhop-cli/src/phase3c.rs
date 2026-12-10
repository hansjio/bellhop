//! CLI handlers for `v0.3.0` Phase 3C (`loadout`, `perks`).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Subcommand, ValueEnum};

use bellhop_core::Result;
use bellhop_core::git::GitRunner;
use bellhop_core::global_config::GlobalConfig;
use bellhop_core::loadout::{
    LoadoutKind, add_to_library, default_library_root, disable_package, enable_package,
    list_library, loadout_status,
};
use bellhop_core::perks::{evaluate_perks, init_perks_file};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliLoadoutKind {
    /// Skill folder or `SKILL.md` copied into `.agents/skills/<id>`.
    Skills,
    /// Specification template copied into `.bellhop/specs/<id>`.
    Specs,
    /// MCP server bundle copied into `.bellhop/mcps/<id>`.
    Mcps,
}

impl From<CliLoadoutKind> for LoadoutKind {
    fn from(val: CliLoadoutKind) -> Self {
        match val {
            CliLoadoutKind::Skills => LoadoutKind::Skills,
            CliLoadoutKind::Specs => LoadoutKind::Specs,
            CliLoadoutKind::Mcps => LoadoutKind::Mcps,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum LoadoutAction {
    /// Import a skill, spec, or MCP package into `~/.bellhop/library/` after Unicode safety scanning.
    Add {
        /// Package kind (`skills`, `specs`, or `mcps`).
        #[arg(value_enum)]
        kind: CliLoadoutKind,
        /// Short package identifier (`[a-zA-Z0-9_-]`, 1-64 chars).
        id: String,
        /// Source file or directory to copy into your central Bellhop library.
        source: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// List packages stored in `~/.bellhop/library/` and whether they are enabled in this folder.
    List {
        /// Path to the project directory (defaults to the current directory; works with or without Git).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Copy a verified package from `~/.bellhop/library/` into this project and hide it via `.git/info/exclude`.
    Enable {
        /// Package kind (`skills`, `specs`, or `mcps`).
        #[arg(value_enum)]
        kind: CliLoadoutKind,
        /// Package identifier in `~/.bellhop/library/` to enable here.
        id: String,
        /// Path to the project directory (defaults to the current directory; works with or without Git).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Remove Bellhop-managed files for an enabled package from this project.
    Disable {
        /// Package kind (`skills`, `specs`, or `mcps`).
        #[arg(value_enum)]
        kind: CliLoadoutKind,
        /// Package identifier to remove from this project.
        id: String,
        /// Path to the project directory (defaults to the current directory; works with or without Git).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Show enabled loadout packages, drift/update status, conflicts, and estimated token size.
    Status {
        /// Path to the project directory (defaults to the current directory; works with or without Git).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
pub struct PerksArgs {
    /// Path to the project directory (defaults to the current directory; works with or without Git).
    #[arg(default_value = ".")]
    pub repo: PathBuf,
    /// Write a starter `~/.config/bellhop-ai/perks.toml` so you can mark `entitled = true` on your plans.
    #[arg(long)]
    pub init: bool,
    /// Overwrite an existing `perks.toml` when `--init` is passed.
    #[arg(long)]
    pub force: bool,
    /// Print machine-readable JSON instead of plain text.
    #[arg(long)]
    pub json: bool,
}

fn resolve_project_dir(path: &Path) -> PathBuf {
    if let Ok(git) = GitRunner::discover(path) {
        return git.repo_root().to_path_buf();
    }
    if path == Path::new(".") {
        return std::env::current_dir().unwrap_or_else(|_| path.to_path_buf());
    }
    path.to_path_buf()
}

pub fn cmd_loadout(action: LoadoutAction) -> Result<ExitCode> {
    let lib_root = default_library_root()?;
    match action {
        LoadoutAction::Add {
            kind,
            id,
            source,
            json,
        } => {
            let pkg = add_to_library(&lib_root, kind.into(), &id, &source)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&pkg).unwrap());
            } else {
                anstream::println!(
                    "Added {} '{}' to library ({} files, {} bytes, sha256={}...)",
                    pkg.kind.as_dir_name(),
                    pkg.id,
                    pkg.file_count,
                    pkg.total_bytes,
                    &pkg.sha256[..12]
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        LoadoutAction::List { repo, json } => {
            let repo_root = resolve_project_dir(&repo);
            let packages = list_library(Some(&repo_root), &lib_root)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&packages).unwrap());
            } else if packages.is_empty() {
                anstream::println!(
                    "Library is empty ({}). Add a package with `bellhop-ai loadout add skills <id> <path>`.",
                    lib_root.display()
                );
            } else {
                for p in &packages {
                    anstream::println!(
                        "  [{}] {}/{} ({} files, ~{} tokens, {})",
                        if p.enabled { "enabled" } else { "available" },
                        p.kind.as_dir_name(),
                        p.id,
                        p.file_count,
                        p.total_bytes.div_ceil(4),
                        &p.sha256[..12]
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        LoadoutAction::Enable {
            kind,
            id,
            repo,
            json,
        } => {
            let repo_root = resolve_project_dir(&repo);
            let entry = enable_package(&repo_root, &lib_root, kind.into(), &id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&entry).unwrap());
            } else {
                anstream::println!(
                    "Enabled {}/{} -> {} ({} files; managed copy)",
                    entry.kind.as_dir_name(),
                    entry.id,
                    entry.target_dir,
                    entry.files.len()
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        LoadoutAction::Disable {
            kind,
            id,
            repo,
            json,
        } => {
            let repo_root = resolve_project_dir(&repo);
            let removed = disable_package(&repo_root, kind.into(), &id)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "removed": removed,
                        "id": id,
                    }))
                    .unwrap()
                );
            } else if removed {
                anstream::println!("Disabled and removed managed copy for '{id}'.");
            } else {
                anstream::println!("Package '{id}' is not enabled in this project.");
            }
            Ok(ExitCode::SUCCESS)
        }
        LoadoutAction::Status { repo, json } => {
            let repo_root = resolve_project_dir(&repo);
            let status = loadout_status(&repo_root, &lib_root)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&status).unwrap());
            } else {
                anstream::println!(
                    "Loadout status for {} (~{} tokens total):",
                    status.repo_root.display(),
                    status.total_est_tokens
                );
                if status.entries.is_empty() {
                    anstream::println!("  (no managed loadout packages enabled)");
                }
                for e in &status.entries {
                    anstream::println!(
                        "  - {}/{} (~{} tokens, drift={}, update={})",
                        e.kind.as_dir_name(),
                        e.id,
                        e.est_tokens,
                        e.drifted,
                        e.update_available
                    );
                }
                for c in &status.conflicts {
                    anstream::println!("  warning: {c}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

pub fn cmd_perks(args: PerksArgs) -> Result<ExitCode> {
    if args.init {
        let (path, created) = init_perks_file(None, args.force)?;
        if !args.json {
            anstream::println!(
                "{} {} (edit `entitled = true` for plans you have).",
                if created { "Wrote" } else { "Kept existing" },
                path.display()
            );
        }
    }
    let repo_root = resolve_project_dir(&args.repo);
    let gcfg = GlobalConfig::load_or_default(None)
        .ok()
        .map(|(_, l)| l.config);
    let rep = evaluate_perks(Some(&repo_root), None, gcfg.as_ref(), None)?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&rep).unwrap());
    } else {
        anstream::println!(
            "Bellhop Perks & Capabilities (evaluated {}, source={}):",
            rep.evaluated_date,
            rep.catalog_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "built-in dated catalog".to_string())
        );
        for p in &rep.perks {
            let stale_tag = if p.stale { " [stale >90d]" } else { "" };
            anstream::println!(
                "  - {} ({}, {:?}, {:?}, verified={}{}): {}",
                p.id,
                p.plan_hint,
                p.execution_plane,
                p.status,
                p.verified_date,
                stale_tag,
                p.when_to_use
            );
        }
        if !rep.installed_repo_skills.is_empty() {
            anstream::println!(
                "  installed repo skills: {}",
                rep.installed_repo_skills.join(", ")
            );
        }
        if !rep.installed_repo_mcps.is_empty() {
            anstream::println!(
                "  installed repo MCPs: {}",
                rep.installed_repo_mcps.join(", ")
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}
