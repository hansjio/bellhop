//! Local allowlist-only `history.jsonl` scoreboard and scrubbed feedback builder.
//!
//! All telemetry stays strictly OFF by default. Records contain only numeric
//! counts, rule IDs, and `(provider, model, effort, harness_version)` tuples —
//! never source code, diffs, prompts, repo paths, or secrets.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::{BellhopError, Result};

/// Event category logged to local `history.jsonl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryEventKind {
    Verify,
    Delegate,
    Review,
    Handoff,
    Land,
    Advise,
    FpOverride,
}

/// Allowlist-only local scoreboard record (never stores code, prompts, paths, or secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEvent {
    pub timestamp_epoch_secs: u64,
    pub event_kind: HistoryEventKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_requested: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_observed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_requested: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_observed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier1_verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tier1_rule_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tier2_rule_ids: Vec<String>,
    #[serde(default)]
    pub user_fp_override: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub march_verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_bytes: Option<usize>,
    #[serde(default)]
    pub cooldown_hit: bool,
}

impl HistoryEvent {
    /// Construct a new event stamped with the current UTC epoch seconds.
    pub fn now(event_kind: HistoryEventKind) -> Self {
        Self {
            timestamp_epoch_secs: current_epoch_secs(),
            event_kind,
            provider: None,
            model_requested: None,
            model_observed: None,
            effort_requested: None,
            effort_observed: None,
            harness_version: None,
            tier1_verdict: None,
            tier1_rule_ids: Vec::new(),
            tier2_rule_ids: Vec::new(),
            user_fp_override: false,
            march_verdict: None,
            handoff_bytes: None,
            cooldown_hit: false,
        }
    }
}

/// Per-`(provider, model, effort, harness_version)` drift aggregation row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelDriftRow {
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub harness_version: String,
    pub runs: usize,
    pub blocks: usize,
    pub fp_overrides: usize,
    pub cooldowns: usize,
}

/// Aggregate local *"With vs. Without Bellhop"* scoreboard metrics.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScoreboardStats {
    pub total_events: usize,
    pub verify_runs: usize,
    pub tier1_blocks_caught: usize,
    pub tier2_advisories: usize,
    pub fp_overrides: usize,
    pub observed_override_rate: f64,
    pub delegated_turns: usize,
    pub cooldown_hits: usize,
    pub review_runs: usize,
    pub review_verdicts: BTreeMap<String, usize>,
    pub handoff_runs: usize,
    pub avg_handoff_bytes: usize,
    pub top_tier1_rules: BTreeMap<String, usize>,
    pub by_model: Vec<ModelDriftRow>,
}

/// Scrubbed, allowlist-only aggregate feedback packet (zero code, paths, prompts, or secrets).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FeedbackPacket {
    pub schema_version: u32,
    pub telemetry_default: &'static str,
    pub bellhop_version: String,
    pub os: String,
    pub arch: String,
    pub generated_epoch_secs: u64,
    pub stats: ScoreboardStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fp_rule_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scrubbed_note: Option<String>,
}

/// Return current Unix epoch seconds (`0` if system clock is before 1970).
pub fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Resolve `~/.config/bellhop-ai/history.jsonl` (overridable via `BELLHOP_HISTORY_PATH`).
pub fn default_history_path() -> Result<PathBuf> {
    if let Some(explicit) = std::env::var_os("BELLHOP_HISTORY_PATH")
        && !explicit.is_empty()
    {
        return Ok(PathBuf::from(explicit));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg).join("bellhop-ai").join("history.jsonl"));
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            BellhopError::Config("Cannot determine home directory (HOME/USERPROFILE unset)".into())
        })?;
    Ok(PathBuf::from(home)
        .join(".config")
        .join("bellhop-ai")
        .join("history.jsonl"))
}

/// Append one allowlist [`HistoryEvent`] line to `history.jsonl` (creating with `0600` on Unix).
pub fn append_history_event(path: Option<&Path>, event: &HistoryEvent) -> Result<()> {
    let resolved = match path {
        Some(p) => p.to_path_buf(),
        None => default_history_path()?,
    };
    if let Some(parent) = resolved.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(&resolved)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }

    let line = serde_json::to_string(event)
        .map_err(|e| BellhopError::Config(format!("Failed to serialize history event: {e}")))?;
    writeln!(file, "{line}")?;
    Ok(())
}

/// Load [`HistoryEvent`] records from `history.jsonl`, optionally filtered to `since_days`.
pub fn load_history_events(
    path: Option<&Path>,
    since_days: Option<u64>,
) -> Result<Vec<HistoryEvent>> {
    let resolved = match path {
        Some(p) => p.to_path_buf(),
        None => default_history_path()?,
    };
    if !resolved.is_file() {
        return Ok(Vec::new());
    }

    let cutoff = since_days.map(|days| {
        current_epoch_secs().saturating_sub(days.saturating_mul(86_400))
    });

    let file = File::open(&resolved)?;
    let reader = BufReader::new(file);
    let mut events = Vec::new();
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<HistoryEvent>(trimmed) else {
            continue;
        };
        if cutoff.is_some_and(|c| ev.timestamp_epoch_secs < c) {
            continue;
        }
        events.push(ev);
    }
    Ok(events)
}

/// Aggregate local scoreboard counters and per-model/harness drift rows.
pub fn compute_stats(events: &[HistoryEvent]) -> ScoreboardStats {
    let mut verify_runs = 0usize;
    let mut tier1_blocks_caught = 0usize;
    let mut tier2_advisories = 0usize;
    let mut fp_overrides = 0usize;
    let mut delegated_turns = 0usize;
    let mut cooldown_hits = 0usize;
    let mut review_runs = 0usize;
    let mut review_verdicts: BTreeMap<String, usize> = BTreeMap::new();
    let mut handoff_runs = 0usize;
    let mut total_handoff_bytes = 0usize;
    let mut handoff_bytes_count = 0usize;
    let mut top_tier1_rules: BTreeMap<String, usize> = BTreeMap::new();
    type ModelDriftKey = (String, String, String, String);
    type ModelDriftCounts = (usize, usize, usize, usize);
    let mut model_map: BTreeMap<ModelDriftKey, ModelDriftCounts> = BTreeMap::new();

    for ev in events {
        match ev.event_kind {
            HistoryEventKind::Verify => verify_runs += 1,
            HistoryEventKind::Delegate => delegated_turns += 1,
            HistoryEventKind::Review => {
                review_runs += 1;
                if let Some(v) = &ev.march_verdict {
                    *review_verdicts.entry(v.clone()).or_insert(0) += 1;
                }
            }
            HistoryEventKind::Handoff => {
                handoff_runs += 1;
                if let Some(bytes) = ev.handoff_bytes {
                    total_handoff_bytes += bytes;
                    handoff_bytes_count += 1;
                }
            }
            HistoryEventKind::Land | HistoryEventKind::Advise | HistoryEventKind::FpOverride => {}
        }

        let is_tier1_block = ev.tier1_verdict.as_deref() == Some("blocked");
        if is_tier1_block {
            tier1_blocks_caught += 1;
        }
        tier2_advisories += ev.tier2_rule_ids.len();
        if ev.user_fp_override || ev.event_kind == HistoryEventKind::FpOverride {
            fp_overrides += 1;
        }
        if ev.cooldown_hit {
            cooldown_hits += 1;
        }
        for rule in &ev.tier1_rule_ids {
            *top_tier1_rules.entry(rule.clone()).or_insert(0) += 1;
        }

        if let Some(provider) = ev.provider.as_deref().filter(|s| !s.is_empty()) {
            let model = ev
                .model_observed
                .as_deref()
                .or(ev.model_requested.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or("<cli-default>")
                .to_string();
            let effort = ev
                .effort_observed
                .as_deref()
                .or(ev.effort_requested.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or("<cli-default>")
                .to_string();
            let harness = ev
                .harness_version
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown")
                .to_string();
            let entry = model_map
                .entry((provider.to_string(), model, effort, harness))
                .or_insert((0, 0, 0, 0));
            entry.0 += 1;
            if is_tier1_block {
                entry.1 += 1;
            }
            if ev.user_fp_override || ev.event_kind == HistoryEventKind::FpOverride {
                entry.2 += 1;
            }
            if ev.cooldown_hit {
                entry.3 += 1;
            }
        }
    }

    let observed_override_rate = if verify_runs > 0 {
        fp_overrides as f64 / verify_runs as f64
    } else {
        0.0
    };
    let avg_handoff_bytes = total_handoff_bytes
        .checked_div(handoff_bytes_count)
        .unwrap_or(0);

    let by_model = model_map
        .into_iter()
        .map(
            |((provider, model, effort, harness_version), (runs, blocks, fp, cooldowns))| {
                ModelDriftRow {
                    provider,
                    model,
                    effort,
                    harness_version,
                    runs,
                    blocks,
                    fp_overrides: fp,
                    cooldowns,
                }
            },
        )
        .collect();

    ScoreboardStats {
        total_events: events.len(),
        verify_runs,
        tier1_blocks_caught,
        tier2_advisories,
        fp_overrides,
        observed_override_rate,
        delegated_turns,
        cooldown_hits,
        review_runs,
        review_verdicts,
        handoff_runs,
        avg_handoff_bytes,
        top_tier1_rules,
        by_model,
    }
}

/// Scrub local Windows/Unix paths, emails, `.env` key=value pairs, and common secret tokens.
pub fn scrub_text(input: &str) -> String {
    let win_path = Regex::new(r#"[A-Za-z]:\\[^\s"'`]+"#).unwrap();
    let unix_home = Regex::new(r#"/(?:Users|home)/[^\s"'`]+"#).unwrap();
    let email = Regex::new(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b").unwrap();
    let bearer = Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._\-+/=]{8,}").unwrap();
    let tokens = Regex::new(
        r"\b(?:sk-[A-Za-z0-9_\-]{12,}|gh[pou]_[A-Za-z0-9]{12,}|AIza[0-9A-Za-z_\-]{16,}|xox[baprs]-[0-9A-Za-z\-]{10,})\b",
    )
    .unwrap();
    let env_assign = Regex::new(r"\b[A-Z][A-Z0-9_]{2,}=\S+").unwrap();

    let s = win_path.replace_all(input, "<REDACTED_PATH>");
    let s = unix_home.replace_all(&s, "<REDACTED_PATH>");
    let s = email.replace_all(&s, "<REDACTED_EMAIL>");
    let s = bearer.replace_all(&s, "Bearer <REDACTED_TOKEN>");
    let s = tokens.replace_all(&s, "<REDACTED_TOKEN>");
    env_assign.replace_all(&s, "<REDACTED_ENV>").into_owned()
}

/// Build an allowlist-only scrubbed feedback packet ready for local inspection or voluntary sharing.
pub fn build_feedback_packet(
    events: &[HistoryEvent],
    bellhop_version: &str,
    note: Option<&str>,
    fp_rule_id: Option<&str>,
) -> FeedbackPacket {
    FeedbackPacket {
        schema_version: 1,
        telemetry_default: "off",
        bellhop_version: bellhop_version.to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        generated_epoch_secs: current_epoch_secs(),
        stats: compute_stats(events),
        fp_rule_id: fp_rule_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(scrub_text),
        scrubbed_note: note
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(scrub_text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn append_load_and_compute_stats_roundtrip() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.jsonl");

        let mut verify_block = HistoryEvent::now(HistoryEventKind::Verify);
        verify_block.tier1_verdict = Some("blocked".into());
        verify_block.tier1_rule_ids = vec!["test_forced_exit_zero".into()];
        verify_block.tier2_rule_ids = vec!["broad_except_added".into()];
        append_history_event(Some(&path), &verify_block).unwrap();

        let mut del = HistoryEvent::now(HistoryEventKind::Delegate);
        del.provider = Some("codex".into());
        del.model_requested = Some("gpt-6.2-sol".into());
        del.model_observed = Some("gpt-6.2-sol".into());
        del.effort_requested = Some("medium".into());
        del.effort_observed = Some("medium".into());
        del.harness_version = Some("codex-0.1.0".into());
        del.cooldown_hit = true;
        append_history_event(Some(&path), &del).unwrap();

        let mut fp = HistoryEvent::now(HistoryEventKind::FpOverride);
        fp.user_fp_override = true;
        fp.tier1_rule_ids = vec!["test_forced_exit_zero".into()];
        append_history_event(Some(&path), &fp).unwrap();

        let mut handoff = HistoryEvent::now(HistoryEventKind::Handoff);
        handoff.handoff_bytes = Some(1024);
        append_history_event(Some(&path), &handoff).unwrap();

        let events = load_history_events(Some(&path), None).unwrap();
        assert_eq!(events.len(), 4);

        let stats = compute_stats(&events);
        assert_eq!(stats.verify_runs, 1);
        assert_eq!(stats.tier1_blocks_caught, 1);
        assert_eq!(stats.tier2_advisories, 1);
        assert_eq!(stats.fp_overrides, 1);
        assert_eq!(stats.delegated_turns, 1);
        assert_eq!(stats.cooldown_hits, 1);
        assert_eq!(stats.handoff_runs, 1);
        assert_eq!(stats.avg_handoff_bytes, 1024);
        assert_eq!(stats.by_model.len(), 1);
        assert_eq!(stats.by_model[0].provider, "codex");
        assert_eq!(stats.by_model[0].cooldowns, 1);
    }

    #[test]
    fn scrub_text_redacts_paths_emails_env_and_secrets() {
        let email = concat!("alice", "@", "example.com");
        let raw = format!(
            "Error in C:\\Users\\Alice\\secret-repo\\src\\main.py and /home/alice/app/.env: \
             contact {email} with ANTHROPIC_API_KEY=sk-ant-1234567890abcdef \
             ghp_AbCdEf1234567890 and Bearer supersecret12345"
        );
        let scrubbed = scrub_text(&raw);
        assert!(!scrubbed.contains("Alice"));
        assert!(!scrubbed.contains(email));
        assert!(!scrubbed.contains("sk-ant-"));
        assert!(!scrubbed.contains("ghp_"));
        assert!(!scrubbed.contains("supersecret12345"));
        assert!(scrubbed.contains("<REDACTED_PATH>"));
        assert!(scrubbed.contains("<REDACTED_EMAIL>"));
        assert!(scrubbed.contains("<REDACTED_TOKEN>"));
    }
}
