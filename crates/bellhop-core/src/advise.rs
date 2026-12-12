//! Compact `<= 2 KB` AI Meta-Advisor (`bellhop-ai advise`).
//!
//! Deterministic commands (`verify`, `handoff`, `doctor`) remain 0-token.
//! Optional `advise` sends a strictly capped `<= 2048`-byte structured JSON packet
//! to the user's designated flagship advisor (`lead` or `rescue` role).

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;

use crate::config::ProjectConfig;
use crate::git::GitRunner;
use crate::global_config::{GlobalConfig, ProviderEntry, RoleKind, WorkerScope};
use crate::providers::{ProviderRequest, ProviderResult, canonical_model_family, run_provider};
use crate::verify::VerifyReport;
use crate::{BellhopError, Result};

/// Maximum serialized byte size of the structured packet sent by `bellhop-ai advise`.
pub const ADVISE_MAX_BYTES: usize = 2048;

/// Structured repository snapshot capped at `<= 2048` bytes.
#[derive(Debug, Clone, Serialize)]
pub struct AdvisePacket {
    pub branch: String,
    pub head_sha: String,
    pub base_ref: Option<String>,
    pub ahead_behind: Option<String>,
    pub dirty_count: usize,
    pub changed_files: Vec<String>,
    pub diff_stat: String,
    pub roles_summary: String,
    pub verify_blocks: Vec<String>,
    pub question: String,
}

/// Result of running [`run_advise`].
#[derive(Debug, Clone, Serialize)]
pub struct AdviseReport {
    pub dry_run: bool,
    pub provider: String,
    pub warning: Option<String>,
    pub packet_bytes: usize,
    pub packet_json: String,
    pub response: Option<String>,
    pub result: Option<ProviderResult>,
}

/// Build a strictly `<= 2048`-byte JSON packet summarizing repo state and `question`.
pub fn build_advise_packet(
    repo_path: &Path,
    question: &str,
    verify_report: Option<&VerifyReport>,
    global_cfg: &GlobalConfig,
) -> Result<(AdvisePacket, String)> {
    let git = GitRunner::discover(repo_path)?;
    let branch = git
        .current_branch()?
        .unwrap_or_else(|| "detached".to_string());
    let full_sha = git.head_sha()?;
    let head_sha = full_sha[..full_sha.len().min(7)].to_string();

    let base_ref = git.infer_default_base_ref();
    let mut ahead_behind = None;
    let mut changed_set = BTreeSet::new();
    let mut diff_stat = String::new();

    if let Some(ref base) = base_ref
        && let Ok(base_sha) = git.resolve_ref(base)
    {
        let merge_base = git
            .run_checked(&["merge-base", &base_sha, &full_sha])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| base_sha.clone());

        if let Ok(counts) = git.run_checked(&[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{base_sha}...{full_sha}"),
        ]) {
            let parts: Vec<&str> = counts.split_whitespace().collect();
            if parts.len() == 2 {
                ahead_behind = Some(format!("+{}/-{}", parts[1], parts[0]));
            }
        }

        if let Ok(branch_files) = git.diff_names_z(&merge_base, &full_sha) {
            for f in branch_files {
                if !is_scratch_file(&f) {
                    changed_set.insert(f);
                }
            }
        }

        if merge_base != full_sha
            && let Ok(stat) = git.diff_stat(&merge_base, &full_sha)
        {
            diff_stat = truncate_utf8(stat.trim(), 400);
        }
    }

    let dirty_entries: Vec<_> = git
        .status_porcelain_v2_z()?
        .into_iter()
        .filter(|e| !is_scratch_file(&e.path))
        .collect();
    let dirty_count = dirty_entries.len();
    for e in dirty_entries {
        changed_set.insert(e.path);
    }

    let mut changed_files: Vec<String> = changed_set
        .into_iter()
        .take(12)
        .map(|p| truncate_utf8(&p, 64))
        .collect();

    let mut verify_blocks: Vec<String> = verify_report
        .map(|r| {
            r.hard_blocks
                .iter()
                .take(6)
                .map(|b| format!("{}: {}", b.rule_id, truncate_utf8(&b.message, 80)))
                .collect()
        })
        .unwrap_or_default();

    let roles_summary = format!(
        "lead={},builder={},reviewer={}",
        global_cfg
            .roles
            .lead
            .first()
            .map(String::as_str)
            .unwrap_or("-"),
        global_cfg
            .roles
            .builder
            .first()
            .map(String::as_str)
            .unwrap_or("-"),
        global_cfg
            .roles
            .blind_reviewer
            .first()
            .map(String::as_str)
            .unwrap_or("-")
    );

    let mut q = truncate_utf8(question.trim(), 700);
    let mut packet = AdvisePacket {
        branch,
        head_sha,
        base_ref,
        ahead_behind,
        dirty_count,
        changed_files: changed_files.clone(),
        diff_stat: diff_stat.clone(),
        roles_summary: roles_summary.clone(),
        verify_blocks: verify_blocks.clone(),
        question: q.clone(),
    };

    let mut json = serde_json::to_string(&packet)
        .map_err(|e| BellhopError::Config(format!("Failed to serialize advise packet: {e}")))?;

    // Shrink diff_stat, changed_files, verify_blocks, then question until strictly <= ADVISE_MAX_BYTES.
    while json.len() > ADVISE_MAX_BYTES && !diff_stat.is_empty() {
        let next_len = (diff_stat.len() / 2).min(diff_stat.len().saturating_sub(32));
        diff_stat = if next_len < 32 {
            String::new()
        } else {
            truncate_utf8(&diff_stat, next_len)
        };
        packet.diff_stat = diff_stat.clone();
        json = serde_json::to_string(&packet).unwrap();
    }
    while json.len() > ADVISE_MAX_BYTES && !changed_files.is_empty() {
        changed_files.pop();
        packet.changed_files = changed_files.clone();
        json = serde_json::to_string(&packet).unwrap();
    }
    while json.len() > ADVISE_MAX_BYTES && !verify_blocks.is_empty() {
        verify_blocks.pop();
        packet.verify_blocks = verify_blocks.clone();
        json = serde_json::to_string(&packet).unwrap();
    }
    while json.len() > ADVISE_MAX_BYTES && !q.is_empty() {
        let next_len = (q.len() * 3 / 4).min(q.len().saturating_sub(16));
        q = truncate_utf8(&q, next_len);
        packet.question = q.clone();
        json = serde_json::to_string(&packet).unwrap();
    }

    if json.len() > ADVISE_MAX_BYTES {
        packet.roles_summary = String::new();
        packet.branch = truncate_utf8(&packet.branch, 24);
        json = serde_json::to_string(&packet).unwrap();
    }

    Ok((packet, json))
}

fn is_scratch_file(rel: &str) -> bool {
    let norm = rel.replace('\\', "/");
    norm == ".bellhop" || norm.starts_with(".bellhop/") || norm == ".tmp" || norm.starts_with(".tmp/")
}

/// Select the advisor provider, preferring a different model family from `lead`.
pub fn select_advisor_provider<'a>(
    cfg: &'a GlobalConfig,
    provider_override: Option<&str>,
) -> Result<Option<(String, &'a ProviderEntry, Option<String>)>> {
    if let Some(explicit) = provider_override {
        let p = cfg.providers.get(explicit).ok_or_else(|| {
            BellhopError::Config(format!("Unknown provider '{explicit}' in config.toml."))
        })?;
        return Ok(Some((explicit.to_string(), p, None)));
    }

    let lead_family = cfg
        .providers_for_role(RoleKind::Lead)
        .into_iter()
        .next()
        .map(|(_, p)| canonical_model_family(p.kind, &p.model));

    let mut candidates: Vec<(&str, &ProviderEntry)> = Vec::new();
    for role in [
        RoleKind::BlindReviewer,
        RoleKind::Rescue,
        RoleKind::Builder,
        RoleKind::Lead,
    ] {
        for (name, entry) in cfg.providers_for_role(role) {
            if !candidates.iter().any(|(n, _)| *n == name) {
                candidates.push((name, entry));
            }
        }
    }

    if candidates.is_empty() {
        return Ok(None);
    }

    if let Some(lf) = lead_family
        && let Some((name, entry)) = candidates
            .iter()
            .copied()
            .find(|(_, entry)| canonical_model_family(entry.kind, &entry.model) != lf)
    {
        return Ok(Some((name.to_string(), entry, None)));
    }

    let (fallback_name, fallback_entry) = cfg
        .providers_for_role(RoleKind::Rescue)
        .into_iter()
        .chain(cfg.providers_for_role(RoleKind::BlindReviewer))
        .chain(cfg.providers_for_role(RoleKind::Lead))
        .next()
        .unwrap_or(candidates[0]);
    let warn = lead_family.map(|_| {
        format!(
            "Advisor '{fallback_name}' shares model family with `lead` — configure a cross-family provider for independent advice."
        )
    });
    Ok(Some((fallback_name.to_string(), fallback_entry, warn)))
}

/// Run the read-only Meta-Advisor (`dry_run = true` spends 0 tokens and prints the packet).
pub fn run_advise(
    repo_path: &Path,
    question: &str,
    provider_override: Option<&str>,
    verify_report: Option<&VerifyReport>,
    dry_run: bool,
    timeout_secs: u64,
) -> Result<AdviseReport> {
    let (_, loaded) = GlobalConfig::load_or_default(None)?;
    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();
    let proj = ProjectConfig::load_from_repo(&repo_root)?;
    let cfg = loaded.config.effective_with_project_roles(&proj.config.roles)?;

    let (_, packet_json) = build_advise_packet(&repo_root, question, verify_report, &cfg)?;
    let packet_bytes = packet_json.len();

    let Some((prov_name, entry, warning)) = select_advisor_provider(&cfg, provider_override)? else {
        if dry_run {
            return Ok(AdviseReport {
                dry_run: true,
                provider: "<unconfigured>".to_string(),
                warning: None,
                packet_bytes,
                packet_json,
                response: None,
                result: None,
            });
        }
        return Err(BellhopError::Config(
            "No enabled provider configured for `blind_reviewer`, `rescue`, or `lead`. Run `bellhop-ai setup`."
                .into(),
        ));
    };

    if dry_run {
        return Ok(AdviseReport {
            dry_run: true,
            provider: prov_name,
            warning,
            packet_bytes,
            packet_json,
            response: None,
            result: None,
        });
    }

    let prompt = format!(
        "You are Bellhop's read-only Meta-Advisor. Given this <=2 KB repo snapshot JSON, give concise, concrete next-step advice:\n```json\n{packet_json}\n```\n"
    );
    let req = ProviderRequest {
        prompt,
        scope: WorkerScope::ReadOnly,
        model_override: None,
        effort_override: None,
        timeout_secs,
        extra_dirs: Vec::new(),
    };
    let res = run_provider(&prov_name, entry, &req, &repo_root)?;
    let response = if res.output.trim().is_empty() {
        None
    } else {
        Some(res.output.trim().to_string())
    };

    Ok(AdviseReport {
        dry_run: false,
        provider: prov_name,
        warning,
        packet_bytes,
        packet_json,
        response,
        result: Some(res),
    })
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    #[test]
    fn advise_packet_never_exceeds_2kb() {
        let dir = TempDir::new().unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-b", "main"])
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success()
        );
        let git = GitRunner::new(dir.path()).unwrap();
        git.run_checked(&["config", "user.name", "Bellhop Advise"])
            .unwrap();
        git.run_checked(&["config", "user.email", "bellhop-advise.invalid"])
            .unwrap();
        for i in 0..25 {
            std::fs::write(
                dir.path().join(format!("very_long_module_name_number_{i:02}.rs")),
                "pub fn x() {}\n",
            )
            .unwrap();
        }
        git.run_checked(&["add", "very_long_module_name_number_00.rs"])
            .unwrap();
        git.run_checked(&["commit", "-m", "init"]).unwrap();

        let huge_question = "why did this fail? ".repeat(200);
        let cfg = GlobalConfig::default();
        let (_, json) = build_advise_packet(dir.path(), &huge_question, None, &cfg).unwrap();
        assert!(
            json.len() <= ADVISE_MAX_BYTES,
            "packet exceeded 2048 bytes: {}",
            json.len()
        );
    }

    #[test]
    fn advise_packet_includes_committed_branch_diff_and_ahead_behind() {
        let dir = TempDir::new().unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-b", "main"])
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success()
        );
        let git = GitRunner::new(dir.path()).unwrap();
        git.run_checked(&["config", "user.name", "Bellhop Advise"])
            .unwrap();
        git.run_checked(&["config", "user.email", "bellhop-advise.invalid"])
            .unwrap();
        std::fs::write(dir.path().join("base.rs"), "pub fn base() {}\n").unwrap();
        git.run_checked(&["add", "base.rs"]).unwrap();
        git.run_checked(&["commit", "-m", "base"]).unwrap();
        let base_sha = git.head_sha().unwrap();
        git.run_checked(&["update-ref", "refs/remotes/origin/main", &base_sha])
            .unwrap();
        git.run_checked(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ])
        .unwrap();

        git.run_checked(&["checkout", "-b", "feat/branch-diff"]).unwrap();
        std::fs::write(dir.path().join("feature.rs"), "pub fn feat() {}\n").unwrap();
        git.run_checked(&["add", "feature.rs"]).unwrap();
        git.run_checked(&["commit", "-m", "add feature"]).unwrap();

        let cfg = GlobalConfig::default();
        let (packet, json) =
            build_advise_packet(dir.path(), "Riskiest gap in diff?", None, &cfg).unwrap();
        assert!(json.len() <= ADVISE_MAX_BYTES);
        assert_eq!(packet.dirty_count, 0);
        assert_eq!(packet.base_ref.as_deref(), Some("origin/main"));
        assert_eq!(packet.ahead_behind.as_deref(), Some("+1/-0"));
        assert_eq!(packet.changed_files, vec!["feature.rs".to_string()]);
        assert!(packet.diff_stat.contains("feature.rs"));
    }

    #[test]
    fn advise_routes_cross_family_and_warns_when_only_same_family_available() {
        use crate::global_config::{AuthRoute, BillingMode, OveragePolicy, ProviderKind};

        let mk = |kind: ProviderKind, model: &str| ProviderEntry {
            kind,
            auth_route: AuthRoute::Subscription,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: "echo".into(),
            base_url: String::new(),
            api_key_env: String::new(),
            model: model.into(),
            effort: "medium".into(),
            scopes: vec![WorkerScope::ReadOnly],
            quota_remaining: "unknown".into(),
            enabled: true,
            extra_args: Vec::new(),
            allow_repo_selection: None,
        };

        let mut cfg = GlobalConfig::default();
        cfg.providers
            .insert("claude".into(), mk(ProviderKind::Claude, "sonnet-4.6"));
        cfg.providers
            .insert("codex".into(), mk(ProviderKind::Codex, "gpt-5.4"));
        cfg.roles.lead = vec!["claude".into()];
        cfg.roles.rescue = vec!["claude".into()];
        cfg.roles.blind_reviewer = vec!["codex".into()];

        let (picked, _, warn) = select_advisor_provider(&cfg, None).unwrap().unwrap();
        assert_eq!(picked, "codex");
        assert!(warn.is_none());

        // Same-family only triggers a clear warning.
        cfg.providers.remove("codex");
        cfg.roles.blind_reviewer = vec!["claude".into()];
        let (fallback, _, warn2) = select_advisor_provider(&cfg, None).unwrap().unwrap();
        assert_eq!(fallback, "claude");
        assert!(warn2.is_some());
    }
}
