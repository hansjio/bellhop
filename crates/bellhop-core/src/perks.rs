//! Dated offline Subscription Perks & Harness Capabilities Advisor (`perks.toml`).
//!
//! Distinguishes `local-execution` vs `cloud-execution`, stamps every entry with a
//! `verified_date` (flagging `[stale >90d]` using zero-dep civil date math), and
//! classifies each perk as `documented | detected | entitled | available-now`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::discover_repo_instructions;
use crate::global_config::{GlobalConfig, ProviderKind};
use crate::providers::resolve_executable;
use crate::{BellhopError, Result};

/// Current `perks.toml` schema version.
pub const PERKS_SCHEMA_VERSION: u32 = 1;
/// Entries older than 90 days since `verified_date` are flagged `[stale >90d]`.
pub const PERKS_STALE_DAYS: i64 = 90;

/// Whether a capability runs locally on the user's machine or in a vendor cloud sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionPlane {
    LocalExecution,
    CloudExecution,
}

/// Availability classification combining user-declared entitlement and local detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PerkStatus {
    Documented,
    Detected,
    Entitled,
    AvailableNow,
}

/// Single dated perk or harness capability entry in `perks.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerkDefinition {
    pub id: String,
    pub provider: String,
    pub title: String,
    pub plan_hint: String,
    pub execution_plane: ExecutionPlane,
    pub when_to_use: String,
    pub doc_url: String,
    pub verified_date: String,
    #[serde(default)]
    pub entitled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detect_cli: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detect_global_provider: Option<String>,
}

/// Offline catalog stored at `~/.config/bellhop-ai/perks.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerksCatalog {
    pub schema_version: u32,
    #[serde(default)]
    pub perks: Vec<PerkDefinition>,
}

/// Evaluated perk entry surfaced by `bellhop-ai perks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EvaluatedPerk {
    pub id: String,
    pub provider: String,
    pub title: String,
    pub plan_hint: String,
    pub execution_plane: ExecutionPlane,
    pub status: PerkStatus,
    pub when_to_use: String,
    pub doc_url: String,
    pub verified_date: String,
    pub age_days: Option<i64>,
    pub stale: bool,
}

/// Aggregate report emitted by [`evaluate_perks`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PerksReport {
    pub catalog_path: Option<PathBuf>,
    pub evaluated_date: String,
    pub perks: Vec<EvaluatedPerk>,
    pub installed_repo_skills: Vec<String>,
    pub installed_repo_mcps: Vec<String>,
}

/// Resolve `~/.config/bellhop-ai/perks.toml` (or `BELLHOP_PERKS_PATH` when set).
pub fn default_perks_path() -> Result<PathBuf> {
    if let Some(explicit) = std::env::var_os("BELLHOP_PERKS_PATH")
        && !explicit.is_empty()
    {
        return Ok(PathBuf::from(explicit));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg).join("bellhop-ai").join("perks.toml"));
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
        .join("perks.toml"))
}

/// Built-in dated offline catalog (stamped `verified_date = "2026-12-10"`).
pub fn default_perks_catalog() -> PerksCatalog {
    PerksCatalog {
        schema_version: PERKS_SCHEMA_VERSION,
        perks: vec![
            PerkDefinition {
                id: "claude-code-local".into(),
                provider: "Anthropic".into(),
                title: "Claude Code CLI (local execution)".into(),
                plan_hint: "Claude Pro / Max".into(),
                execution_plane: ExecutionPlane::LocalExecution,
                when_to_use: "Interactive architecture, `/plan`, `/compact`, or blind cross-family review.".into(),
                doc_url: "https://docs.anthropic.com/en/docs/claude-code/overview".into(),
                verified_date: "2026-12-10".into(),
                entitled: false,
                detect_cli: Some("claude".into()),
                detect_global_provider: Some("claude".into()),
            },
            PerkDefinition {
                id: "codex-cli-local".into(),
                provider: "OpenAI".into(),
                title: "Codex CLI (local execution)".into(),
                plan_hint: "ChatGPT Plus / Pro".into(),
                execution_plane: ExecutionPlane::LocalExecution,
                when_to_use: "Local isolated worktree builds and independent cross-family code reviews.".into(),
                doc_url: "https://developers.openai.com/codex/cli".into(),
                verified_date: "2026-12-10".into(),
                entitled: false,
                detect_cli: Some("codex".into()),
                detect_global_provider: Some("codex".into()),
            },
            PerkDefinition {
                id: "codex-cloud".into(),
                provider: "OpenAI".into(),
                title: "Codex Cloud (isolated GitHub containers)".into(),
                plan_hint: "ChatGPT Plus / Pro".into(),
                execution_plane: ExecutionPlane::CloudExecution,
                when_to_use: "Background GitHub tasks with zero access to local `.env` or workstation files.".into(),
                doc_url: "https://openai.com/index/introducing-codex/".into(),
                verified_date: "2026-12-10".into(),
                entitled: false,
                detect_cli: None,
                detect_global_provider: None,
            },
            PerkDefinition {
                id: "agy-orchestrator".into(),
                provider: "Google".into(),
                title: "Antigravity CLI & Orchestrator (`agy`)".into(),
                plan_hint: "Google AI Pro / Ultra".into(),
                execution_plane: ExecutionPlane::LocalExecution,
                when_to_use: "Local parallel workspaces, `/plan`, `/schedule`, and Gemini-family worker runs.".into(),
                doc_url: "https://antigravity.google/".into(),
                verified_date: "2026-12-10".into(),
                entitled: false,
                detect_cli: Some("agy".into()),
                detect_global_provider: Some("agy".into()),
            },
            PerkDefinition {
                id: "gemini-deep-research".into(),
                provider: "Google".into(),
                title: "Gemini Web Deep Research".into(),
                plan_hint: "Google AI Pro / Ultra".into(),
                execution_plane: ExecutionPlane::CloudExecution,
                when_to_use: "Multi-source library, security, or architecture research before writing code.".into(),
                doc_url: "https://gemini.google.com/".into(),
                verified_date: "2026-12-10".into(),
                entitled: false,
                detect_cli: None,
                detect_global_provider: None,
            },
            PerkDefinition {
                id: "chatgpt-deep-research".into(),
                provider: "OpenAI".into(),
                title: "ChatGPT Web Deep Research".into(),
                plan_hint: "ChatGPT Plus / Pro".into(),
                execution_plane: ExecutionPlane::CloudExecution,
                when_to_use: "Second-opinion web research and spec trade-off comparisons at zero local CLI quota.".into(),
                doc_url: "https://chatgpt.com/".into(),
                verified_date: "2026-12-10".into(),
                entitled: false,
                detect_cli: None,
                detect_global_provider: None,
            },
            PerkDefinition {
                id: "local-loopback-llm".into(),
                provider: "Local".into(),
                title: "Local Loopback LLM (`oMLX` / `Ollama` / `LM Studio`)".into(),
                plan_hint: "Local hardware (zero subscription quota)".into(),
                execution_plane: ExecutionPlane::LocalExecution,
                when_to_use: "Privacy-first `fast_helper` runs and offline drafting at zero cloud cost.".into(),
                doc_url: "https://ollama.com/".into(),
                verified_date: "2026-12-10".into(),
                entitled: false,
                detect_cli: Some("ollama".into()),
                detect_global_provider: Some("local".into()),
            },
        ],
    }
}

/// Write a starter `perks.toml` so users can set `entitled = true` on their active plans.
pub fn init_perks_file(perks_path: Option<&Path>, force: bool) -> Result<(PathBuf, bool)> {
    let path = match perks_path {
        Some(p) => p.to_path_buf(),
        None => default_perks_path()?,
    };
    if path.is_file() && !force {
        return Ok((path, false));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let catalog = default_perks_catalog();
    let body = toml::to_string_pretty(&catalog)
        .map_err(|e| BellhopError::Config(format!("Failed to serialize perks.toml: {e}")))?;
    std::fs::write(&path, body)?;
    Ok((path, true))
}

/// Evaluate offline perks, staleness (`>90d`), local tool detection, and installed repo skills/MCPs.
pub fn evaluate_perks(
    repo_path: Option<&Path>,
    perks_path: Option<&Path>,
    global_cfg: Option<&GlobalConfig>,
    today_override: Option<&str>,
) -> Result<PerksReport> {
    let resolved_path = match perks_path {
        Some(p) => Some(p.to_path_buf()),
        None => default_perks_path().ok(),
    };

    let (catalog, catalog_path) = match resolved_path {
        Some(ref p) if p.is_file() => {
            let text = std::fs::read_to_string(p)?;
            let parsed: PerksCatalog = toml::from_str(&text)
                .map_err(|e| BellhopError::Config(format!("Invalid perks.toml: {e}")))?;
            if parsed.schema_version != PERKS_SCHEMA_VERSION {
                return Err(BellhopError::Config(format!(
                    "Unsupported perks.toml schema_version={} (supported: {PERKS_SCHEMA_VERSION}).",
                    parsed.schema_version
                )));
            }
            (parsed, Some(p.clone()))
        }
        _ => (default_perks_catalog(), None),
    };

    let evaluated_date = today_override
        .map(str::to_string)
        .unwrap_or_else(today_utc_ymd);

    let mut perks = Vec::with_capacity(catalog.perks.len());
    for entry in catalog.perks {
        let detected = is_perk_detected(&entry, global_cfg);
        let status = match (entry.entitled, detected) {
            (true, true) => PerkStatus::AvailableNow,
            (true, false) => PerkStatus::Entitled,
            (false, true) => PerkStatus::Detected,
            (false, false) => PerkStatus::Documented,
        };
        let age_days = days_since_ymd(&entry.verified_date, &evaluated_date);
        let stale = age_days.is_some_and(|d| d > PERKS_STALE_DAYS);

        perks.push(EvaluatedPerk {
            id: entry.id,
            provider: entry.provider,
            title: entry.title,
            plan_hint: entry.plan_hint,
            execution_plane: entry.execution_plane,
            status,
            when_to_use: entry.when_to_use,
            doc_url: entry.doc_url,
            verified_date: entry.verified_date,
            age_days,
            stale,
        });
    }

    let (installed_repo_skills, installed_repo_mcps) = match repo_path {
        Some(root) if root.exists() => (
            discover_repo_instructions(root).skill_md,
            discover_repo_mcps(root),
        ),
        _ => (Vec::new(), Vec::new()),
    };

    Ok(PerksReport {
        catalog_path,
        evaluated_date,
        perks,
        installed_repo_skills,
        installed_repo_mcps,
    })
}

fn is_perk_detected(entry: &PerkDefinition, global_cfg: Option<&GlobalConfig>) -> bool {
    if let Some(cli) = entry.detect_cli.as_deref()
        && resolve_executable(cli).is_some()
    {
        return true;
    }
    if let Some(prov) = entry.detect_global_provider.as_deref()
        && let Some(cfg) = global_cfg
    {
        if prov == "local" {
            return cfg
                .providers
                .values()
                .any(|p| p.enabled && p.kind == ProviderKind::OpenaiCompatible);
        }
        if cfg.providers.get(prov).is_some_and(|p| p.enabled) {
            return true;
        }
    }
    false
}

fn discover_repo_mcps(repo_root: &Path) -> Vec<String> {
    let mut names = BTreeSet::new();
    for rel in [
        ".mcp.json",
        ".claude/settings.json",
        ".claude/settings.local.json",
    ] {
        let Ok(text) = std::fs::read_to_string(repo_root.join(rel)) else {
            continue;
        };
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(servers) = val.get("mcpServers").and_then(|v| v.as_object())
        {
            for k in servers.keys() {
                names.insert(k.clone());
            }
        }
    }
    if let Ok(text) = std::fs::read_to_string(repo_root.join(".codex/config.toml"))
        && let Ok(val) = toml::from_str::<toml::Value>(&text)
        && let Some(servers) = val.get("mcp_servers").and_then(|v| v.as_table())
    {
        for k in servers.keys() {
            names.insert(k.clone());
        }
    }
    names.into_iter().collect()
}

/// Return current UTC date as `YYYY-MM-DD` without external date crates.
pub fn today_utc_ymd() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Compute `(today_ymd - verified_date)` in whole days for `YYYY-MM-DD` strings.
pub fn days_since_ymd(verified_date: &str, today_ymd: &str) -> Option<i64> {
    let v = parse_ymd_days(verified_date)?;
    let t = parse_ymd_days(today_ymd)?;
    Some(t - v)
}

fn parse_ymd_days(s: &str) -> Option<i64> {
    let mut parts = s.trim().split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::global_config::{AuthRoute, BillingMode, OveragePolicy, ProviderEntry, WorkerScope};
    use tempfile::TempDir;

    #[test]
    fn civil_date_math_handles_leap_years_and_90_day_staleness() {
        assert_eq!(days_since_ymd("2024-02-28", "2024-03-01"), Some(2));
        assert_eq!(days_since_ymd("2025-02-28", "2025-03-01"), Some(1));
        assert_eq!(days_since_ymd("2026-12-10", "2027-03-11"), Some(91));
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 10)), (2026, 12, 10));
    }

    #[test]
    fn evaluates_perks_planes_entitlements_and_staleness() {
        let dir = TempDir::new().unwrap();
        let perks_file = dir.path().join("perks.toml");
        let (written, created) = init_perks_file(Some(&perks_file), false).unwrap();
        assert!(created);
        assert!(written.is_file());

        // Mark `claude-code-local` as entitled in perks.toml.
        let text = std::fs::read_to_string(&perks_file).unwrap();
        let updated = text.replacen("entitled = false", "entitled = true", 1);
        std::fs::write(&perks_file, updated).unwrap();

        let mut gcfg = GlobalConfig::default();
        gcfg.providers.insert(
            "claude".into(),
            ProviderEntry {
                kind: ProviderKind::Claude,
                auth_route: AuthRoute::Subscription,
                billing_mode: BillingMode::IncludedOnly,
                overage_policy: OveragePolicy::ForbidOverage,
                command: "claude".into(),
                base_url: String::new(),
                api_key_env: String::new(),
                model: String::new(),
                effort: String::new(),
                scopes: vec![WorkerScope::ReadOnly],
                quota_remaining: "unknown".into(),
                enabled: true,
                extra_args: Vec::new(),
                allow_repo_selection: None,
            },
        );

        let repo = TempDir::new().unwrap();
        std::fs::write(
            repo.path().join(".mcp.json"),
            r#"{"mcpServers":{"context7":{"command":"npx"}}}"#,
        )
        .unwrap();

        let fresh = evaluate_perks(Some(repo.path()), Some(&perks_file), Some(&gcfg), Some("2026-12-10")).unwrap();
        assert_eq!(fresh.installed_repo_mcps, vec!["context7"]);
        let claude = fresh.perks.iter().find(|p| p.id == "claude-code-local").unwrap();
        assert_eq!(claude.execution_plane, ExecutionPlane::LocalExecution);
        assert_eq!(claude.status, PerkStatus::AvailableNow);
        assert!(!claude.stale);

        let codex_cloud = fresh.perks.iter().find(|p| p.id == "codex-cloud").unwrap();
        assert_eq!(codex_cloud.execution_plane, ExecutionPlane::CloudExecution);
        assert_eq!(codex_cloud.status, PerkStatus::Documented);

        let stale = evaluate_perks(None, Some(&perks_file), Some(&gcfg), Some("2027-04-01")).unwrap();
        assert!(stale.perks.iter().all(|p| p.stale));
    }
}
