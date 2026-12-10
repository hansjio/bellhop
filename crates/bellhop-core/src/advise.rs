//! Compact `<= 2 KB` AI Meta-Advisor (`bellhop-ai advise`).
//!
//! Deterministic commands (`verify`, `handoff`, `doctor`) remain 0-token.
//! Optional `advise` sends a strictly capped `<= 2048`-byte structured JSON packet
//! to the user's designated flagship advisor (`lead` or `rescue` role).

use std::path::Path;

use serde::Serialize;

use crate::git::GitRunner;
use crate::global_config::{GlobalConfig, RoleKind, WorkerScope};
use crate::providers::{ProviderRequest, ProviderResult, run_provider};
use crate::verify::VerifyReport;
use crate::{BellhopError, Result};

/// Maximum serialized byte size of the structured packet sent by `bellhop-ai advise`.
pub const ADVISE_MAX_BYTES: usize = 2048;

/// Structured repository snapshot capped at `<= 2048` bytes.
#[derive(Debug, Clone, Serialize)]
pub struct AdvisePacket {
    pub branch: String,
    pub head_sha: String,
    pub dirty_count: usize,
    pub changed_files: Vec<String>,
    pub roles_summary: String,
    pub verify_blocks: Vec<String>,
    pub question: String,
}

/// Result of running [`run_advise`].
#[derive(Debug, Clone, Serialize)]
pub struct AdviseReport {
    pub dry_run: bool,
    pub provider: String,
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

    let dirty_entries = git.status_porcelain_v2_z()?;
    let dirty_count = dirty_entries.len();
    let mut changed_files: Vec<String> = dirty_entries
        .into_iter()
        .map(|e| truncate_utf8(&e.path, 64))
        .take(12)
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
        dirty_count,
        changed_files: changed_files.clone(),
        roles_summary: roles_summary.clone(),
        verify_blocks: verify_blocks.clone(),
        question: q.clone(),
    };

    let mut json = serde_json::to_string(&packet)
        .map_err(|e| BellhopError::Config(format!("Failed to serialize advise packet: {e}")))?;

    // Shrink changed_files, verify_blocks, then question until strictly <= ADVISE_MAX_BYTES.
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
    let cfg = loaded.config;
    let git = GitRunner::discover(repo_path)?;
    let repo_root = git.repo_root().to_path_buf();

    let (_, packet_json) = build_advise_packet(&repo_root, question, verify_report, &cfg)?;
    let packet_bytes = packet_json.len();

    let (prov_name, entry) = if let Some(explicit) = provider_override {
        let p = cfg.providers.get(explicit).ok_or_else(|| {
            BellhopError::Config(format!("Unknown provider '{explicit}' in config.toml."))
        })?;
        (explicit.to_string(), p)
    } else if let Some((n, p)) = cfg
        .providers_for_role(RoleKind::Rescue)
        .into_iter()
        .chain(cfg.providers_for_role(RoleKind::Lead))
        .next()
    {
        (n.to_string(), p)
    } else if dry_run {
        return Ok(AdviseReport {
            dry_run: true,
            provider: "<unconfigured>".to_string(),
            packet_bytes,
            packet_json,
            response: None,
            result: None,
        });
    } else {
        return Err(BellhopError::Config(
            "No enabled provider configured for `rescue` or `lead`. Run `bellhop-ai setup`."
                .into(),
        ));
    };

    if dry_run {
        return Ok(AdviseReport {
            dry_run: true,
            provider: prov_name,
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
}
