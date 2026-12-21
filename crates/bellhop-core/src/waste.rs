//! Deterministic Phase 3B waste & misconfiguration warnings (`W01`–`W07`)
//! surfaced by `bellhop-ai doctor`, with per-config-hash snoozing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::discover_repo_instructions;
use crate::doctor::EnvLeakFinding;
use crate::global_config::{AuthRoute, BillingMode, GlobalConfig, OveragePolicy, RoleKind};
use crate::providers::canonical_model_family;
use crate::{BellhopError, Result};

/// A single deterministic waste/optimization warning (`W01`–`W07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WasteWarning {
    pub id: String,
    pub severity: String,
    pub message: String,
    pub hint: String,
    pub snoozed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SnoozeStore {
    #[serde(default)]
    snoozed: BTreeMap<String, String>,
}

/// Audit repo & global configuration for the 7 deterministic waste patterns (`W01`–`W07`).
pub fn audit_waste_warnings(
    repo_root: Option<&Path>,
    global_cfg: Option<&GlobalConfig>,
    env_leaks: &[EnvLeakFinding],
    snooze_path: Option<&Path>,
) -> Vec<WasteWarning> {
    let mut raw = Vec::new();
    let cfg_hash = compute_config_hash(repo_root, global_cfg);

    if let Some(cfg) = global_cfg {
        check_w01_flagship_fast_helper(cfg, &mut raw);
        check_w02_same_family_reviewer(cfg, &mut raw);
    }

    if let Some(root) = repo_root {
        check_w03_instruction_bloat(root, &mut raw);
        check_w04_eager_mcp_bloat(root, &mut raw);
        check_w07_hook_trust_drift(root, &mut raw);
    }

    check_w05_billing_leak(global_cfg, env_leaks, &mut raw);
    check_w06_sticky_env_override(&mut raw);

    let snooze = load_snooze_store(repo_root, snooze_path);
    for w in &mut raw {
        if snooze.snoozed.get(&w.id).is_some_and(|h| h == &cfg_hash) {
            w.snoozed = true;
        }
    }
    raw
}

/// Snooze a warning ID against the current repo+global config hash.
pub fn snooze_waste_warning(
    warning_id: &str,
    repo_root: Option<&Path>,
    global_cfg: Option<&GlobalConfig>,
    snooze_path: Option<&Path>,
) -> Result<PathBuf> {
    let path = resolve_snooze_path(repo_root, snooze_path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut store = load_snooze_store(repo_root, Some(&path));
    let hash = compute_config_hash(repo_root, global_cfg);
    store.snoozed.insert(warning_id.trim().to_string(), hash);
    let body = serde_json::to_string_pretty(&store)
        .map_err(|e| BellhopError::Config(format!("Failed to serialize snooze store: {e}")))?;
    std::fs::write(&path, body)?;
    Ok(path)
}

fn check_w01_flagship_fast_helper(cfg: &GlobalConfig, out: &mut Vec<WasteWarning>) {
    let Some((name, entry)) = cfg.providers_for_role(RoleKind::FastHelper).into_iter().next()
    else {
        return;
    };
    let m = entry.model.trim().to_ascii_lowercase();
    let e = entry.effort.trim().to_ascii_lowercase();
    let is_flagship = ["opus", "astra", "neon", "o3-pro", "gpt-6.2"]
        .iter()
        .any(|slug| m.contains(slug));
    let is_high_effort = matches!(e.as_str(), "high" | "xhigh" | "max");
    if is_flagship || is_high_effort {
        out.push(WasteWarning {
            id: "W01_FLAGSHIP_FAST_HELPER".into(),
            severity: "advisory".into(),
            message: format!(
                "`fast_helper` primary '{name}' uses flagship/high-effort setting (model='{}', effort='{}').",
                entry.model, entry.effort
            ),
            hint: "Route `fast_helper` to a local LLM or lightweight tier (`low` effort) to save quota."
                .into(),
            snoozed: false,
        });
    }
}

fn check_w02_same_family_reviewer(cfg: &GlobalConfig, out: &mut Vec<WasteWarning>) {
    let Some((b_name, b_entry)) = cfg.providers_for_role(RoleKind::Builder).into_iter().next() else {
        return;
    };
    let Some((r_name, r_entry)) = cfg
        .providers_for_role(RoleKind::BlindReviewer)
        .into_iter()
        .next()
    else {
        return;
    };
    let b_fam = canonical_model_family(b_entry.kind, &b_entry.model);
    let r_fam = canonical_model_family(r_entry.kind, &r_entry.model);
    if b_fam == r_fam {
        out.push(WasteWarning {
            id: "W02_SAME_FAMILY_REVIEWER".into(),
            severity: "warning".into(),
            message: format!(
                "`blind_reviewer` primary '{r_name}' shares canonical family '{r_fam}' with `builder` primary '{b_name}'."
            ),
            hint: "Assign a distinct model family (anthropic vs openai vs google) to `blind_reviewer`."
                .into(),
            snoozed: false,
        });
    }
}

fn check_w03_instruction_bloat(repo_root: &Path, out: &mut Vec<WasteWarning>) {
    let inst = discover_repo_instructions(repo_root);
    let mut files = BTreeSet::new();
    for f in inst
        .agents_md
        .into_iter()
        .chain(inst.skill_md)
        .chain(inst.claude_md)
        .chain(inst.gemini_md)
        .chain(inst.cursor_rules)
    {
        files.insert(f);
    }
    for rel in files {
        let Ok(text) = std::fs::read_to_string(repo_root.join(&rel)) else {
            continue;
        };
        let lines = text.lines().count();
        let bytes = text.len();
        if lines > 200 || bytes > 8_000 {
            let est_tokens = bytes.div_ceil(4);
            let pct_200k = (est_tokens as f64 / 200_000.0) * 100.0;
            out.push(WasteWarning {
                id: "W03_INSTRUCTION_BLOAT".into(),
                severity: "advisory".into(),
                message: format!(
                    "Rule/skill file '{rel}' is large ({lines} lines, {bytes} bytes, ~{est_tokens} tokens, ~{pct_200k:.1}% of a 200k context window; threshold >200 lines or >8000 bytes)."
                ),
                hint: "Root rule files are loaded on every turn; move deep reference docs into linked files, or snooze with `bellhop-ai doctor --snooze W03_INSTRUCTION_BLOAT`.".into(),
                snoozed: false,
            });
        }
    }
}

fn check_w04_eager_mcp_bloat(repo_root: &Path, out: &mut Vec<WasteWarning>) {
    let mut total_servers = 0usize;
    let mut bellhop_in_cli_harness = false;

    for rel in [
        ".mcp.json",
        ".claude/settings.json",
        ".claude/settings.local.json",
    ] {
        let path = repo_root.join(rel);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(servers) = val.get("mcpServers").and_then(|v| v.as_object())
        {
            total_servers += servers.len();
            if rel != ".mcp.json" && servers.contains_key("bellhop-ai") {
                bellhop_in_cli_harness = true;
            }
        }
    }

    let codex_cfg = repo_root.join(".codex/config.toml");
    if let Ok(text) = std::fs::read_to_string(&codex_cfg)
        && let Ok(val) = toml::from_str::<toml::Value>(&text)
        && let Some(servers) = val.get("mcp_servers").and_then(|v| v.as_table())
    {
        total_servers += servers.len();
        if servers.contains_key("bellhop-ai") {
            bellhop_in_cli_harness = true;
        }
    }

    if total_servers > 6 || bellhop_in_cli_harness {
        let detail = if bellhop_in_cli_harness {
            format!(
                "CLI harness config registers `bellhop-ai` MCP (reserved for shell-less GUI hosts) alongside {total_servers} eager MCP server(s)."
            )
        } else {
            format!("{total_servers} eager MCP servers configured in project (>6 inflates tool schemas).")
        };
        out.push(WasteWarning {
            id: "W04_EAGER_MCP_BLOAT".into(),
            severity: "warning".into(),
            message: detail,
            hint: "Use `bellhop-ai` CLI + native hooks in CLI harnesses; reserve `bellhop-ai mcp` for shell-less GUI apps."
                .into(),
            snoozed: false,
        });
    }
}

fn check_w05_billing_leak(
    global_cfg: Option<&GlobalConfig>,
    env_leaks: &[EnvLeakFinding],
    out: &mut Vec<WasteWarning>,
) {
    let has_sub = global_cfg.is_some_and(|c| {
        c.providers
            .values()
            .any(|p| p.enabled && p.auth_route == AuthRoute::Subscription)
    });
    let has_api_env = env_leaks
        .iter()
        .any(|e| e.var_name.ends_with("_API_KEY"));
    if has_sub && has_api_env {
        out.push(WasteWarning {
            id: "W05_BILLING_LEAK".into(),
            severity: "warning".into(),
            message: "Metered `*_API_KEY` env var is set alongside enabled subscription providers (Bellhop strips it from workers, but interactive CLIs may bill API)."
                .into(),
            hint: "Unset interactive `*_API_KEY` env vars when intending subscription billing.".into(),
            snoozed: false,
        });
        return;
    }

    if let Some(cfg) = global_cfg
        && cfg.providers.values().any(|p| {
            p.enabled
                && p.auth_route == AuthRoute::Subscription
                && p.billing_mode == BillingMode::AccountCredits
                && p.overage_policy != OveragePolicy::ForbidOverage
        })
    {
        out.push(WasteWarning {
            id: "W05_BILLING_LEAK".into(),
            severity: "advisory".into(),
            message: "Subscription provider allows `account_credits` overage without `forbid_overage`."
                .into(),
            hint: "Set `overage_policy = \"forbid_overage\"` unless paid overages are intentional."
                .into(),
            snoozed: false,
        });
    }
}

fn check_w06_sticky_env_override(out: &mut Vec<WasteWarning>) {
    check_w06_with_lookup(
        |k| std::env::var_os(k).is_some_and(|v| !v.is_empty()),
        out,
    );
}

fn check_w06_with_lookup<F: Fn(&str) -> bool>(has_var: F, out: &mut Vec<WasteWarning>) {
    let in_claude_host = has_var("CLAUDECODE") || has_var("CLAUDE_CODE_ENTRYPOINT");
    let found: Vec<&str> = [
        "CLAUDE_CODE_EFFORT_LEVEL",
        "CLAUDE_EFFORT",
        "OPENAI_MODEL",
        "CODEX_MODEL",
    ]
    .into_iter()
    .filter(|k| {
        if in_claude_host && matches!(*k, "CLAUDE_EFFORT" | "CLAUDE_CODE_EFFORT_LEVEL") {
            return false;
        }
        has_var(k)
    })
    .collect();
    if !found.is_empty() {
        out.push(WasteWarning {
            id: "W06_STICKY_ENV_OVERRIDE".into(),
            severity: "advisory".into(),
            message: format!(
                "Sticky model/effort env override(s) active in parent shell: {}.",
                found.join(", ")
            ),
            hint: "Unset sticky env vars so interactive sessions follow explicit per-role settings."
                .into(),
            snoozed: false,
        });
    }
}

fn check_w07_hook_trust_drift(repo_root: &Path, out: &mut Vec<WasteWarning>) {
    for rel in [
        ".claude/settings.local.json",
        ".codex/hooks.json",
        ".agents/hooks.json",
    ] {
        let path = repo_root.join(rel);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(bin) = extract_bellhop_hook_binary(&text)
            && (bin.contains('/') || bin.contains('\\'))
            && !Path::new(&bin).is_file()
        {
            out.push(WasteWarning {
                id: "W07_HOOK_TRUST_DRIFT".into(),
                severity: "warning".into(),
                message: format!(
                    "Hook file '{rel}' points to missing `bellhop-ai` binary '{bin}'."
                ),
                hint: "Re-run `bellhop-ai install-hooks` to refresh the hook binary path (and `/hooks` in Codex)."
                    .into(),
                snoozed: false,
            });
        }
    }
}

pub(crate) fn extract_bellhop_hook_binary(text: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(text).ok()?;
    let hooks = val.get("hooks")?.as_object()?;
    for arr in hooks.values().filter_map(|v| v.as_array()) {
        for entry in arr {
            let nested = entry.get("hooks").and_then(|v| v.as_array());
            let candidates: Vec<&str> = match nested {
                Some(items) => items
                    .iter()
                    .filter_map(|i| i.get("command").and_then(|c| c.as_str()))
                    .collect(),
                None => entry
                    .get("command")
                    .and_then(|c| c.as_str())
                    .into_iter()
                    .collect(),
            };
            for cmd in candidates {
                if cmd.contains("bellhop-ai") && cmd.contains(" hook ") {
                    let first = cmd.trim();
                    let bin = if let Some(rest) = first.strip_prefix('"') {
                        rest.split('"').next().unwrap_or("")
                    } else {
                        first.split_whitespace().next().unwrap_or("")
                    };
                    if !bin.is_empty() {
                        return Some(bin.to_string());
                    }
                }
            }
        }
    }
    None
}

fn resolve_snooze_path(repo_root: Option<&Path>, explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p.to_path_buf());
    }
    if let Some(root) = repo_root {
        return Ok(root.join(".bellhop").join("waste-snooze.json"));
    }
    Err(BellhopError::Config(
        "Cannot resolve waste snooze path without a repository root.".into(),
    ))
}

fn load_snooze_store(repo_root: Option<&Path>, explicit: Option<&Path>) -> SnoozeStore {
    let Ok(path) = resolve_snooze_path(repo_root, explicit) else {
        return SnoozeStore::default();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return SnoozeStore::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn compute_config_hash(repo_root: Option<&Path>, global_cfg: Option<&GlobalConfig>) -> String {
    let mut hasher = Sha256::new();
    if let Some(cfg) = global_cfg
        && let Ok(s) = serde_json::to_string(cfg)
    {
        hasher.update(s.as_bytes());
    }
    if let Some(root) = repo_root {
        for rel in [
            ".bellhop.toml",
            ".mcp.json",
            ".claude/settings.local.json",
            ".codex/hooks.json",
            ".agents/hooks.json",
        ] {
            if let Ok(text) = std::fs::read_to_string(root.join(rel)) {
                hasher.update(rel.as_bytes());
                hasher.update(text.as_bytes());
            }
        }
    }
    let digest = hasher.finalize();
    format!("{:02x}{:02x}{:02x}{:02x}", digest[0], digest[1], digest[2], digest[3])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::global_config::{ProviderEntry, ProviderKind, WorkerScope};
    use tempfile::TempDir;

    fn mk_provider(kind: ProviderKind, model: &str, effort: &str) -> ProviderEntry {
        ProviderEntry {
            kind,
            auth_route: AuthRoute::Subscription,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: "echo".into(),
            base_url: String::new(),
            api_key_env: String::new(),
            model: model.into(),
            effort: effort.into(),
            scopes: vec![WorkerScope::ReadOnly],
            quota_remaining: "unknown".into(),
            enabled: true,
            extra_args: Vec::new(),
            allow_repo_selection: None,
        }
    }

    #[test]
    fn detects_w01_through_w07_and_supports_config_hash_snoozing() {
        let repo = TempDir::new().unwrap();
        // W03 instruction bloat (>200 lines)
        let bloated = "# rule\n".repeat(210);
        std::fs::write(repo.path().join("AGENTS.md"), bloated).unwrap();
        // W04 eager MCP bloat (bellhop-ai inside .claude/settings.local.json) + W07 missing binary
        std::fs::create_dir_all(repo.path().join(".claude")).unwrap();
        std::fs::write(
            repo.path().join(".claude/settings.local.json"),
            r#"{
              "mcpServers": { "bellhop-ai": {"command": "bellhop-ai"} },
              "hooks": {
                "PreToolUse": [{"matcher": "*", "hooks": [{"type": "command", "command": "\"/nonexistent/bin/bellhop-ai\" hook claude pre-tool-use"}]}]
              }
            }"#,
        )
        .unwrap();

        let mut gcfg = GlobalConfig::default();
        gcfg.providers
            .insert("claude".into(), mk_provider(ProviderKind::Claude, "opus-5.5", "high"));
        gcfg.providers
            .insert("agy_claude".into(), mk_provider(ProviderKind::Agy, "claude-sonnet-5.5", "medium"));
        gcfg.roles.fast_helper = vec!["claude".into()];
        gcfg.roles.builder = vec!["claude".into()];
        gcfg.roles.blind_reviewer = vec!["agy_claude".into()];

        let leaks = vec![EnvLeakFinding {
            var_name: "ANTHROPIC_API_KEY".into(),
            risk: "test".into(),
        }];

        let warnings = audit_waste_warnings(Some(repo.path()), Some(&gcfg), &leaks, None);
        let ids: Vec<&str> = warnings.iter().map(|w| w.id.as_str()).collect();
        assert!(ids.contains(&"W01_FLAGSHIP_FAST_HELPER"), "ids={ids:?}");
        assert!(ids.contains(&"W02_SAME_FAMILY_REVIEWER"), "ids={ids:?}");
        assert!(ids.contains(&"W03_INSTRUCTION_BLOAT"), "ids={ids:?}");
        assert!(ids.contains(&"W04_EAGER_MCP_BLOAT"), "ids={ids:?}");
        assert!(ids.contains(&"W05_BILLING_LEAK"), "ids={ids:?}");
        assert!(ids.contains(&"W07_HOOK_TRUST_DRIFT"), "ids={ids:?}");

        // Snoozing W01 marks it snoozed until config changes.
        snooze_waste_warning("W01_FLAGSHIP_FAST_HELPER", Some(repo.path()), Some(&gcfg), None)
            .unwrap();
        let after = audit_waste_warnings(Some(repo.path()), Some(&gcfg), &leaks, None);
        assert!(
            after
                .iter()
                .find(|w| w.id == "W01_FLAGSHIP_FAST_HELPER")
                .is_some_and(|w| w.snoozed)
        );
    }

    #[test]
    fn w06_skips_claude_effort_inside_claude_code_host_and_warns_outside() {
        let mut inside = Vec::new();
        check_w06_with_lookup(
            |k| matches!(k, "CLAUDECODE" | "CLAUDE_EFFORT"),
            &mut inside,
        );
        assert!(inside.is_empty(), "unexpected W06 inside Claude host: {inside:?}");

        let mut outside = Vec::new();
        check_w06_with_lookup(|k| k == "CLAUDE_EFFORT", &mut outside);
        assert_eq!(outside.len(), 1);
        assert_eq!(outside[0].id, "W06_STICKY_ENV_OVERRIDE");
        assert!(outside[0].message.contains("CLAUDE_EFFORT"));
    }
}
