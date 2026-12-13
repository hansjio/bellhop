//! CLI handlers for `v0.2` commands (`setup`, `providers`, `roles`, `worktree`, `delegate`, `review`, `land`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Subcommand, ValueEnum};

use bellhop_core::advise::run_advise;
use bellhop_core::config::ProjectConfig;
use bellhop_core::git::GitRunner;
use bellhop_core::global_config::{GlobalConfig, RoleKind, WorkerScope};
use bellhop_core::providers::{
    ProviderRequest, canonical_model_family, collect_worktree_extra_dirs,
    detect_installed_providers, run_provider, setup_global_config,
};
use bellhop_core::review::{
    BlindVerdict, build_blind_review_bundle, run_blind_review_for_families,
};
use bellhop_core::scoreboard::{HistoryEvent, HistoryEventKind, append_history_event};
use bellhop_core::verify::{VerifyOptions, VerifyStatus};
use bellhop_core::worktree::WorktreeManager;
use bellhop_core::{BellhopError, Result};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliRole {
    Lead,
    Builder,
    FastHelper,
    BlindReviewer,
    Rescue,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliScope {
    ReadOnly,
    WorktreeWrite,
}

#[derive(Debug, Subcommand)]
pub enum WorktreeAction {
    /// Create or open an isolated short-path worktree for a task.
    Create {
        /// Short task identifier used to name the worktree and branch.
        task_id: String,
        /// Base branch or commit SHA to branch from (defaults to HEAD).
        #[arg(long)]
        base: Option<String>,
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// List Git worktrees for the repository.
    List {
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Save non-secret uncommitted edits as a cooldown WIP checkpoint commit.
    Wip {
        /// Task identifier whose worktree changes should be checkpointed.
        task_id: String,
        /// Plain-English note recorded in the WIP commit message.
        #[arg(long, default_value = "quota cooldown")]
        reason: String,
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print machine-readable JSON instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Remove a task worktree (and optionally delete its task branch).
    Remove {
        /// Task identifier whose worktree should be removed.
        task_id: String,
        /// Force removal even if the worktree has uncommitted changes.
        #[arg(long)]
        force: bool,
        /// Also delete the associated task branch after removing the worktree.
        #[arg(long)]
        delete_branch: bool,
        /// Path to the Git repository (defaults to the current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
}

pub fn cmd_setup(no_probe: bool, dry_run: bool, json: bool) -> Result<ExitCode> {
    let (path, cfg, detected) = setup_global_config(None, !no_probe, dry_run)?;
    if json {
        let payload = serde_json::json!({
            "config_path": path,
            "dry_run": dry_run,
            "detected_providers": detected,
            "roles": cfg.roles,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
    } else {
        anstream::println!(
            "bellhop-ai setup{} -> {}",
            if dry_run { " (dry-run)" } else { "" },
            path.display()
        );
        anstream::println!(
            "  detected providers: {}",
            if detected.is_empty() {
                "none".to_string()
            } else {
                detected.join(", ")
            }
        );
        anstream::println!("  lead: {:?}", cfg.roles.lead);
        anstream::println!("  builder: {:?}", cfg.roles.builder);
        anstream::println!("  blind_reviewer: {:?}", cfg.roles.blind_reviewer);
    }
    Ok(ExitCode::SUCCESS)
}

pub fn cmd_providers(detect: bool, no_probe: bool, json: bool) -> Result<ExitCode> {
    let items = if detect {
        detect_installed_providers(!no_probe)
    } else {
        let (_, loaded) = GlobalConfig::load_or_default(None)?;
        loaded.config.providers
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&items).unwrap());
    } else if items.is_empty() {
        anstream::println!("No providers configured. Run `bellhop-ai setup` first.");
    } else {
        for (name, p) in &items {
            anstream::println!(
                "{name} ({:?})  route={:?}  billing={:?}  overage={:?}  quota={}",
                p.kind,
                p.auth_route,
                p.billing_mode,
                p.overage_policy,
                p.quota_remaining
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn effective_config_for_repo(
    cfg: GlobalConfig,
    repo: Option<&std::path::Path>,
) -> Result<GlobalConfig> {
    let Some(path) = repo else {
        return Ok(cfg);
    };
    if !path.exists() {
        return Ok(cfg);
    }
    let root = GitRunner::discover(path)
        .ok()
        .map(|g| g.repo_root().to_path_buf())
        .unwrap_or_else(|| path.to_path_buf());
    let proj = ProjectConfig::load_from_repo(&root)?;
    cfg.effective_with_project_roles(&proj.config.roles)
}

pub fn cmd_roles(repo: PathBuf, resolved: bool, json: bool) -> Result<ExitCode> {
    let (_, loaded) = GlobalConfig::load_or_default(None)?;
    let cfg = effective_config_for_repo(loaded.config, Some(&repo))?;
    if !resolved {
        if json {
            println!("{}", serde_json::to_string_pretty(&cfg.roles).unwrap());
        } else {
            let r = &cfg.roles;
            anstream::println!("lead: {:?}", r.lead);
            anstream::println!("builder: {:?}", r.builder);
            anstream::println!("fast_helper: {:?}", r.fast_helper);
            anstream::println!("blind_reviewer: {:?}", r.blind_reviewer);
            anstream::println!("rescue: {:?}", r.rescue);
        }
        return Ok(ExitCode::SUCCESS);
    }

    let resolve_list = |names: &[String]| -> Vec<serde_json::Value> {
        names
            .iter()
            .map(|name| match cfg.providers.get(name) {
                Some(p) => serde_json::json!({
                    "provider": name,
                    "kind": p.kind,
                    "model": if p.model.trim().is_empty() { "<cli-default>" } else { p.model.trim() },
                    "effort": if p.effort.trim().is_empty() { "<cli-default>" } else { p.effort.trim() },
                    "enabled": p.enabled,
                }),
                None => serde_json::json!({
                    "provider": name,
                    "missing": true,
                }),
            })
            .collect()
    };

    let resolved_map = serde_json::json!({
        "lead": resolve_list(&cfg.roles.lead),
        "builder": resolve_list(&cfg.roles.builder),
        "fast_helper": resolve_list(&cfg.roles.fast_helper),
        "blind_reviewer": resolve_list(&cfg.roles.blind_reviewer),
        "rescue": resolve_list(&cfg.roles.rescue),
    });

    if json {
        println!("{}", serde_json::to_string_pretty(&resolved_map).unwrap());
    } else {
        for (role_name, list) in [
            ("lead", &cfg.roles.lead),
            ("builder", &cfg.roles.builder),
            ("fast_helper", &cfg.roles.fast_helper),
            ("blind_reviewer", &cfg.roles.blind_reviewer),
            ("rescue", &cfg.roles.rescue),
        ] {
            let formatted: Vec<String> = list
                .iter()
                .map(|name| match cfg.providers.get(name) {
                    Some(p) => {
                        let m = if p.model.trim().is_empty() { "<cli-default>" } else { p.model.trim() };
                        let e = if p.effort.trim().is_empty() { "<cli-default>" } else { p.effort.trim() };
                        format!("{name} ({:?}, model={m}, effort={e})", p.kind)
                    }
                    None => format!("{name} (missing)"),
                })
                .collect();
            anstream::println!("{role_name}: [{}]", formatted.join(", "));
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn cmd_worktree(action: WorktreeAction) -> Result<ExitCode> {
    match action {
        WorktreeAction::Create {
            task_id,
            base,
            repo,
            json,
        } => {
            let mgr = WorktreeManager::discover(&repo)?;
            let info = mgr.create(&task_id, base.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&info).unwrap());
            } else {
                anstream::println!(
                    "Worktree ready: {} (branch {}, base {})",
                    info.path.display(),
                    info.branch,
                    &info.base_sha[..info.base_sha.len().min(7)]
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        WorktreeAction::List { repo, json } => {
            let mgr = WorktreeManager::discover(&repo)?;
            let entries = mgr.list()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&entries).unwrap());
            } else {
                for (wt, br) in entries {
                    anstream::println!("{wt}  branch={br}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        WorktreeAction::Wip {
            task_id,
            reason,
            repo,
            json,
        } => {
            let mgr = WorktreeManager::discover(&repo)?;
            let sha = mgr.commit_wip(&task_id, &reason)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({ "wip_sha": sha })).unwrap()
                );
            } else {
                match sha {
                    Some(s) => anstream::println!("Saved WIP commit {s}"),
                    None => anstream::println!("No uncommitted worktree edits to checkpoint."),
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        WorktreeAction::Remove {
            task_id,
            force,
            delete_branch,
            repo,
        } => {
            let mgr = WorktreeManager::discover(&repo)?;
            mgr.remove(&task_id, force, delete_branch)?;
            anstream::println!("Removed worktree for {task_id}");
            Ok(ExitCode::SUCCESS)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_delegate(
    task_id: String,
    prompt: String,
    role: CliRole,
    provider_override: Option<String>,
    scope: CliScope,
    model: Option<String>,
    effort: Option<String>,
    from_branch: Option<String>,
    timeout: u64,
    repo: PathBuf,
    json: bool,
) -> Result<ExitCode> {
    let (_, loaded) = GlobalConfig::load_or_default(None)?;
    let cfg = effective_config_for_repo(loaded.config, Some(&repo))?;
    let mgr = WorktreeManager::discover(&repo)?;
    let wt = mgr.create(&task_id, from_branch.as_deref())?;

    let role_kind = match role {
        CliRole::Lead => RoleKind::Lead,
        CliRole::Builder => RoleKind::Builder,
        CliRole::FastHelper => RoleKind::FastHelper,
        CliRole::BlindReviewer => RoleKind::BlindReviewer,
        CliRole::Rescue => RoleKind::Rescue,
    };
    let worker_scope = match scope {
        CliScope::ReadOnly => WorkerScope::ReadOnly,
        CliScope::WorktreeWrite => WorkerScope::WorktreeWrite,
    };

    let (prov_name, entry) = if let Some(ref explicit) = provider_override {
        let p = cfg.providers.get(explicit).ok_or_else(|| {
            BellhopError::Config(format!("Unknown provider '{explicit}' in config.toml."))
        })?;
        (explicit.as_str(), p)
    } else {
        let candidates = cfg.providers_for_role(role_kind);
        *candidates.first().ok_or_else(|| {
            BellhopError::Config(format!(
                "No enabled providers configured for role {:?}. Run `bellhop-ai setup`.",
                role_kind
            ))
        })?
    };

    let extra_dirs = if worker_scope == WorkerScope::WorktreeWrite {
        let test_cmd = ProjectConfig::load_from_repo(mgr.repo_root())
            .map(|p| p.config.test_command)
            .unwrap_or_default();
        collect_worktree_extra_dirs(mgr.repo_root(), &wt.path, &test_cmd)
    } else {
        Vec::new()
    };

    // Checkpoint any leftover dirty edits from a prior interrupted/failed run without
    // changing WorktreeMeta authorship so a no-op follow-up run cannot claim prior work.
    if worker_scope == WorkerScope::WorktreeWrite
        && let Err(err) = mgr.commit_wip(&task_id, "pre-delegate leftover checkpoint")
    {
        eprintln!("  warning [worktree]: pre-delegate checkpoint failed: {err}");
    }

    let pre_snapshot = if worker_scope == WorkerScope::WorktreeWrite {
        GitRunner::new(&wt.path).ok().map(|g| {
            (
                g.head_sha().ok(),
                g.run_checked(&["status", "--porcelain=v1"]).ok(),
            )
        })
    } else {
        None
    };

    let req = ProviderRequest {
        prompt,
        scope: worker_scope,
        model_override: model.clone(),
        effort_override: effort.clone(),
        timeout_secs: timeout,
        extra_dirs,
    };
    let res = run_provider(prov_name, entry, &req, &wt.path)?;

    let mut ev = HistoryEvent::now(HistoryEventKind::Delegate);
    ev.provider = Some(res.provider.clone());
    ev.model_requested = model.or_else(|| {
        (!entry.model.trim().is_empty()).then(|| entry.model.trim().to_string())
    });
    ev.model_observed = (!res.model.trim().is_empty()).then(|| res.model.trim().to_string());
    ev.effort_requested = effort.or_else(|| {
        (!entry.effort.trim().is_empty()).then(|| entry.effort.trim().to_string())
    });
    ev.effort_observed = (!res.effort.trim().is_empty()).then(|| res.effort.trim().to_string());
    ev.cooldown_hit = res.signal.starts_with("usage_limit_exceeded");
    let _ = append_history_event(None, &ev);

    let is_cooldown = res.signal.starts_with("usage_limit_exceeded");
    let wip_res = if is_cooldown {
        mgr.commit_wip(&task_id, "usage limit cooldown")
    } else if worker_scope == WorkerScope::WorktreeWrite && res.exit_code == 0 && !res.timed_out {
        mgr.commit_wip(&task_id, &format!("delegate {} checkpoint", res.provider))
    } else {
        Ok(None)
    };
    let wip_sha = match wip_res {
        Ok(sha) => sha,
        Err(err) => {
            eprintln!("  warning [worktree]: checkpoint commit failed: {err}");
            None
        }
    };

    // Only record author_family when the run actually changed files or HEAD, so
    // failed/timed-out/no-op runs cannot overwrite the real builder's family.
    if worker_scope == WorkerScope::WorktreeWrite {
        let made_changes = wip_sha.is_some()
            || pre_snapshot.as_ref().is_some_and(|(pre_head, pre_status)| {
                GitRunner::new(&wt.path).ok().is_some_and(|g| {
                    g.head_sha().ok() != *pre_head
                        || g.run_checked(&["status", "--porcelain=v1"]).ok() != *pre_status
                })
            });
        if made_changes {
            let model_for_family = if res.model.trim().is_empty() {
                entry.model.trim()
            } else {
                res.model.trim()
            };
            let family = canonical_model_family(entry.kind, model_for_family);
            if let Err(err) = bellhop_core::worktree::record_worktree_author(
                &wt.path,
                &res.provider,
                model_for_family,
                family,
            ) {
                eprintln!("  warning [worktree]: failed to record author metadata: {err}");
            }
        }
    }

    if json {
        let payload = serde_json::json!({
            "worktree": wt.path,
            "branch": wt.branch,
            "result": res,
            "wip_sha": wip_sha,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
    } else {
        anstream::println!(
            "Delegated {} -> {} ({:?}, model={}, effort={}, billing={}, signal={})",
            task_id,
            res.provider,
            res.scope,
            res.model,
            res.effort,
            res.billing_audit,
            res.signal
        );
        if let Some(wip) = wip_sha {
            if is_cooldown {
                anstream::println!("  quota cooldown WIP commit saved: {wip}");
            } else {
                anstream::println!("  worktree checkpoint commit saved: {wip}");
            }
        }
        for warn in &res.sandbox_warnings {
            anstream::println!("  warning [sandbox]: {warn}");
        }
        if !res.output.trim().is_empty() {
            anstream::println!("\n{}", res.output.trim());
        }
        crate::ring_tty_chime(json);
    }

    Ok(if res.exit_code == 0 && !res.timed_out {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    })
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_review(
    repo: PathBuf,
    base: String,
    builder_provider: Option<String>,
    spec: Option<String>,
    dry_run: bool,
    timeout: u64,
    json: bool,
) -> Result<ExitCode> {
    let (_, loaded) = GlobalConfig::load_or_default(None)?;
    let cfg = effective_config_for_repo(loaded.config, Some(&repo))?;
    let mut excluded_families: Vec<String> = GitRunner::discover(&repo)
        .ok()
        .and_then(|g| bellhop_core::worktree::read_worktree_meta(g.repo_root()))
        .map(|meta| {
            let mut fams = meta.contributing_families;
            if let Some(last) = meta.author_family
                && !fams.iter().any(|f| f == &last)
            {
                fams.push(last);
            }
            fams
        })
        .unwrap_or_default();

    if let Some(name) = builder_provider.as_deref() {
        let p = cfg.providers.get(name).ok_or_else(|| {
            BellhopError::Config(format!("Unknown builder provider '{name}' in config.toml."))
        })?;
        let fam = canonical_model_family(p.kind, &p.model).to_string();
        if !excluded_families.iter().any(|f| f == &fam) {
            excluded_families.push(fam);
        }
    }
    let excluded_refs: Vec<&str> = excluded_families.iter().map(String::as_str).collect();

    if dry_run {
        let bundle = build_blind_review_bundle(&repo, &base, spec.as_deref(), &VerifyOptions::default())?;
        if json {
            println!("{}", serde_json::to_string_pretty(&bundle).unwrap());
        } else {
            anstream::println!(
                "MARCH Blind Review Bundle (spec sha256: {})",
                bundle.spec_sha256
            );
            anstream::println!("  verify status: {:?}", bundle.host_verify_status);
            anstream::println!("  risk surfaces: {:?}", bundle.touched_risk_surfaces);
            crate::print_human_review_focus(&bundle.human_review_focus);
            anstream::println!("\n{}", bundle.prompt);
        }
        return Ok(ExitCode::SUCCESS);
    }

    let res = run_blind_review_for_families(
        &repo,
        &cfg,
        &base,
        &excluded_refs,
        spec.as_deref(),
        &VerifyOptions::default(),
        timeout,
    )?;

    let mut ev = HistoryEvent::now(HistoryEventKind::Review);
    ev.provider = Some(res.reviewer_name.clone());
    ev.model_requested = cfg
        .providers
        .get(&res.reviewer_name)
        .and_then(|p| (!p.model.trim().is_empty()).then(|| p.model.trim().to_string()));
    ev.effort_requested = cfg
        .providers
        .get(&res.reviewer_name)
        .and_then(|p| (!p.effort.trim().is_empty()).then(|| p.effort.trim().to_string()));
    ev.march_verdict = Some(match res.verdict {
        BlindVerdict::Clean => "clean".into(),
        BlindVerdict::BugFound => "bug_found".into(),
        BlindVerdict::FlagSpecContradiction => "flag_spec_contradiction".into(),
        BlindVerdict::ReviewerError => "reviewer_error".into(),
    });
    let _ = append_history_event(None, &ev);

    if json {
        println!("{}", serde_json::to_string_pretty(&res).unwrap());
    } else {
        anstream::println!(
            "Blind Review ({}, {:?}, cross_family={}): {:?}",
            res.reviewer_name,
            res.reviewer_kind,
            res.cross_family_verified,
            res.verdict
        );
        if !res.raw_output.trim().is_empty() {
            anstream::println!("\n{}", res.raw_output.trim());
        }
        crate::print_human_review_focus(&res.bundle.human_review_focus);
        crate::ring_tty_chime(json);
    }

    Ok(match res.verdict {
        BlindVerdict::Clean => ExitCode::SUCCESS,
        BlindVerdict::BugFound | BlindVerdict::FlagSpecContradiction | BlindVerdict::ReviewerError => {
            ExitCode::from(2)
        }
    })
}

pub fn cmd_land(
    task_id: String,
    target: Option<String>,
    delete_branch: bool,
    repo: PathBuf,
    json: bool,
) -> Result<ExitCode> {
    let mgr = WorktreeManager::discover(&repo)?;
    let (landed, vrep) = mgr.land(
        &task_id,
        target.as_deref(),
        delete_branch,
        &VerifyOptions::default(),
    )?;

    let mut ev = HistoryEvent::now(HistoryEventKind::Land);
    ev.tier1_verdict = Some(match vrep.status {
        VerifyStatus::Passed => "passed".into(),
        VerifyStatus::Blocked => "blocked".into(),
        VerifyStatus::Unverified => "unverified".into(),
    });
    ev.tier1_rule_ids = vrep.hard_blocks.iter().map(|f| f.rule_id.clone()).collect();
    ev.tier2_rule_ids = vrep.advisories.iter().map(|f| f.rule_id.clone()).collect();
    let _ = append_history_event(None, &ev);

    if json {
        let payload = serde_json::json!({
            "land": landed,
            "verify": vrep,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
    } else {
        anstream::println!(
            "Landed {} onto {} ({} -> {}, backup: {})",
            landed.task_id,
            landed.target_branch,
            &landed.old_target_sha[..landed.old_target_sha.len().min(7)],
            &landed.landed_sha[..landed.landed_sha.len().min(7)],
            landed.backup_ref
        );
        anstream::println!("  post-rebase verify: {}", vrep.headline);
    }

    Ok(ExitCode::SUCCESS)
}

pub fn cmd_advise(
    repo: PathBuf,
    question: String,
    provider: Option<String>,
    dry_run: bool,
    timeout: u64,
    json: bool,
) -> Result<ExitCode> {
    let rep = run_advise(
        &repo,
        &question,
        provider.as_deref(),
        None,
        dry_run,
        timeout,
    )?;
    if !rep.dry_run {
        let mut ev = HistoryEvent::now(HistoryEventKind::Advise);
        ev.provider = Some(rep.provider.clone());
        if let Some(ref res) = rep.result {
            ev.model_observed = (!res.model.trim().is_empty()).then(|| res.model.trim().to_string());
            ev.effort_observed =
                (!res.effort.trim().is_empty()).then(|| res.effort.trim().to_string());
            ev.cooldown_hit = res.signal.starts_with("usage_limit_exceeded");
        }
        let _ = append_history_event(None, &ev);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&rep).unwrap());
    } else {
        anstream::println!(
            "bellhop-ai advise{} -> {} (packet: {} / {} bytes)",
            if rep.dry_run { " (dry-run)" } else { "" },
            rep.provider,
            rep.packet_bytes,
            bellhop_core::advise::ADVISE_MAX_BYTES
        );
        if let Some(warn) = &rep.warning {
            anstream::println!("  warning: {warn}");
        }
        if rep.dry_run {
            anstream::println!("{}", rep.packet_json);
        } else if let Some(resp) = &rep.response {
            anstream::println!("\n{resp}");
        }
    }
    Ok(ExitCode::SUCCESS)
}
