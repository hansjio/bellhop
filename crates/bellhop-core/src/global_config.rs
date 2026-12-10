//! Machine-level `bellhop-ai` configuration (`~/.config/bellhop-ai/config.toml`),
//! provider entries, billing/auth routes, and user-configurable role routing.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::{BellhopError, Result};

/// Current global configuration schema version.
pub const GLOBAL_SCHEMA_VERSION: u32 = 1;

const KNOWN_GLOBAL_KEYS: &[&str] = &["schema_version", "roles", "providers"];

/// Authentication route for a provider entry (Decision D4 / Research Section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthRoute {
    Subscription,
    Local,
    Api,
}

/// Billing mode separated from auth route so overage credits are never conflated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingMode {
    IncludedOnly,
    AccountCredits,
    MeteredApi,
}

/// Policy when an account has server-side overage credits enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OveragePolicy {
    #[default]
    ForbidOverage,
    Ask,
    Capped,
}

/// Execution scope granted to a worker invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkerScope {
    ReadOnly,
    WorktreeWrite,
}

/// Supported provider adapter kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    Claude,
    Codex,
    Agy,
    Gemini,
    OpenaiCompatible,
}

/// User-configurable orchestration roles (Decision D4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleKind {
    Lead,
    Builder,
    FastHelper,
    BlindReviewer,
    Rescue,
}

/// Single configured provider bucket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderEntry {
    pub kind: ProviderKind,
    pub auth_route: AuthRoute,
    pub billing_mode: BillingMode,
    #[serde(default)]
    pub overage_policy: OveragePolicy,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub api_key_env: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
    #[serde(default = "default_scopes")]
    pub scopes: Vec<WorkerScope>,
    #[serde(default = "default_unknown")]
    pub quota_remaining: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub extra_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_repo_selection: Option<bool>,
}

impl ProviderEntry {
    /// Whether repository `.bellhop.toml` `[roles]` may select this profile.
    /// Metered `api` profiles default to `false` unless explicitly opted in.
    pub fn allows_repo_selection(&self) -> bool {
        self.allow_repo_selection
            .unwrap_or(self.auth_route != AuthRoute::Api)
    }
}

fn default_scopes() -> Vec<WorkerScope> {
    vec![WorkerScope::ReadOnly, WorkerScope::WorktreeWrite]
}

fn default_unknown() -> String {
    "unknown".to_string()
}

fn default_true() -> bool {
    true
}

/// Ordered fallback provider lists per role.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleAssignments {
    #[serde(default)]
    pub lead: Vec<String>,
    #[serde(default)]
    pub builder: Vec<String>,
    #[serde(default)]
    pub fast_helper: Vec<String>,
    #[serde(default)]
    pub blind_reviewer: Vec<String>,
    #[serde(default)]
    pub rescue: Vec<String>,
}

/// Machine-level configuration stored in `~/.config/bellhop-ai/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalConfig {
    #[serde(default = "default_global_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub roles: RoleAssignments,
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderEntry>,
}

fn default_global_schema_version() -> u32 {
    GLOBAL_SCHEMA_VERSION
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            schema_version: GLOBAL_SCHEMA_VERSION,
            roles: RoleAssignments::default(),
            providers: BTreeMap::new(),
        }
    }
}

/// Loaded global configuration plus any non-fatal unknown-key typo warnings.
#[derive(Debug, Clone)]
pub struct LoadedGlobalConfig {
    pub config: GlobalConfig,
    pub warnings: Vec<String>,
}

impl GlobalConfig {
    /// Parse global `config.toml` validating `schema_version = 1` and flagging typos.
    pub fn parse_str(text: &str) -> Result<LoadedGlobalConfig> {
        if text.trim().is_empty() {
            return Ok(LoadedGlobalConfig {
                config: GlobalConfig::default(),
                warnings: Vec::new(),
            });
        }
        let deserializer = toml::Deserializer::parse(text)
            .map_err(|e| BellhopError::Config(format!("Invalid global config TOML: {e}")))?;
        let mut ignored = BTreeSet::new();
        let config: GlobalConfig = serde_ignored::deserialize(deserializer, |path| {
            ignored.insert(path.to_string());
        })
        .map_err(|e| BellhopError::Config(format!("Invalid global config schema: {e}")))?;

        if config.schema_version != GLOBAL_SCHEMA_VERSION {
            return Err(BellhopError::Config(format!(
                "Unsupported global config schema_version={} (supported: {GLOBAL_SCHEMA_VERSION}).",
                config.schema_version
            )));
        }

        let warnings = ignored
            .into_iter()
            .map(|k| format_unknown_global_key(&k))
            .collect();

        Ok(LoadedGlobalConfig { config, warnings })
    }

    /// Load from path or return default config if missing.
    pub fn load_or_default(path: Option<&Path>) -> Result<(PathBuf, LoadedGlobalConfig)> {
        let cfg_path = match path {
            Some(p) => p.to_path_buf(),
            None => default_global_config_path()?,
        };
        if !cfg_path.is_file() {
            return Ok((
                cfg_path,
                LoadedGlobalConfig {
                    config: GlobalConfig::default(),
                    warnings: Vec::new(),
                },
            ));
        }
        let text = std::fs::read_to_string(&cfg_path)?;
        Ok((cfg_path, Self::parse_str(&text)?))
    }

    /// Save global config atomically under an exclusive file lock.
    pub fn save(&self, path: Option<&Path>) -> Result<PathBuf> {
        let cfg_path = match path {
            Some(p) => p.to_path_buf(),
            None => default_global_config_path()?,
        };
        if let Some(parent) = cfg_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let lock_file = open_lock_file(&cfg_path)?;
        lock_file.lock()?;

        let serialized = toml::to_string_pretty(self)
            .map_err(|e| BellhopError::Config(format!("Failed to serialize global config: {e}")))?;
        let parent = cfg_path
            .parent()
            .ok_or_else(|| BellhopError::Config("Global config has no parent directory".into()))?;
        let mut tmp = NamedTempFile::new_in(parent)?;
        tmp.write_all(serialized.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(&cfg_path).map_err(|e| {
            BellhopError::Config(format!("Failed to persist '{}': {}", cfg_path.display(), e.error))
        })?;
        Ok(cfg_path)
    }

    /// Populate empty role lists with cross-bucket defaults (avoiding same-provider `claude -p`
    /// drain when other buckets exist, and preferring a distinct family for `blind_reviewer`).
    pub fn populate_default_roles(&mut self) {
        let pick = |prefs: &[&str]| -> Vec<String> {
            prefs
                .iter()
                .filter(|name| {
                    self.providers
                        .get(**name)
                        .is_some_and(|p| p.enabled)
                })
                .map(|s| (*s).to_string())
                .collect()
        };

        let all_enabled: Vec<String> = self
            .providers
            .iter()
            .filter(|(_, p)| p.enabled)
            .map(|(k, _)| k.clone())
            .collect();
        if all_enabled.is_empty() {
            return;
        }

        if self.roles.lead.is_empty() {
            let preferred = pick(&["claude", "agy", "codex", "gemini", "omlx", "ollama", "lmstudio"]);
            self.roles.lead = if preferred.is_empty() { all_enabled.clone() } else { preferred };
        }
        if self.roles.builder.is_empty() {
            // Avoid headless `claude -p` (~1.8x reported drain) when other buckets are available.
            let preferred = pick(&["agy", "codex", "gemini", "omlx", "ollama", "lmstudio", "claude"]);
            self.roles.builder = if preferred.is_empty() { all_enabled.clone() } else { preferred };
        }
        if self.roles.fast_helper.is_empty() {
            let preferred = pick(&["omlx", "ollama", "lmstudio", "agy", "codex", "gemini", "claude"]);
            self.roles.fast_helper = if preferred.is_empty() { all_enabled.clone() } else { preferred };
        }
        if self.roles.blind_reviewer.is_empty() {
            let builder_primary = self.roles.builder.first().cloned().unwrap_or_default();
            let mut reviewers = pick(&["codex", "claude", "agy", "gemini", "omlx", "ollama", "lmstudio"]);
            if reviewers.len() > 1 && !builder_primary.is_empty() {
                // Move distinct-family reviewers ahead of the primary builder's bucket.
                reviewers.sort_by_key(|name| usize::from(name == &builder_primary));
            }
            self.roles.blind_reviewer = if reviewers.is_empty() { all_enabled.clone() } else { reviewers };
        }
        if self.roles.rescue.is_empty() {
            self.roles.rescue = self.roles.lead.clone();
        }
    }

    /// Resolve ordered enabled providers assigned to `role`.
    pub fn providers_for_role(&self, role: RoleKind) -> Vec<(&str, &ProviderEntry)> {
        let list = match role {
            RoleKind::Lead => &self.roles.lead,
            RoleKind::Builder => &self.roles.builder,
            RoleKind::FastHelper => &self.roles.fast_helper,
            RoleKind::BlindReviewer => &self.roles.blind_reviewer,
            RoleKind::Rescue => &self.roles.rescue,
        };
        list.iter()
            .filter_map(|name| {
                self.providers
                    .get(name)
                    .filter(|p| p.enabled)
                    .map(|p| (name.as_str(), p))
            })
            .collect()
    }

    /// Return a copy of `self` with trust-safe per-project `[roles]` ordering applied.
    /// Rejects unknown/disabled IDs and metered `AuthRoute::Api` profiles unless
    /// `allow_repo_selection = true` is set in global `config.toml`.
    pub fn effective_with_project_roles(
        &self,
        overrides: &crate::config::ProjectRoleOverrides,
    ) -> Result<Self> {
        if overrides.is_empty() {
            return Ok(self.clone());
        }
        let mut effective = self.clone();
        let validate_list = |role_name: &str, ids: &[String]| -> Result<Vec<String>> {
            for id in ids {
                let entry = self.providers.get(id).ok_or_else(|| {
                    BellhopError::Trust(format!(
                        "Project .bellhop.toml [roles.{role_name}] references unknown profile '{id}' (must be defined in user-global config.toml)."
                    ))
                })?;
                if !entry.enabled {
                    return Err(BellhopError::Trust(format!(
                        "Project .bellhop.toml [roles.{role_name}] references disabled profile '{id}'."
                    )));
                }
                if !entry.allows_repo_selection() {
                    return Err(BellhopError::Trust(format!(
                        "Project .bellhop.toml [roles.{role_name}] cannot select metered API provider '{id}' unless `allow_repo_selection = true` is set in global config.toml."
                    )));
                }
            }
            Ok(ids.to_vec())
        };

        if !overrides.lead.is_empty() {
            effective.roles.lead = validate_list("lead", &overrides.lead)?;
        }
        if !overrides.builder.is_empty() {
            effective.roles.builder = validate_list("builder", &overrides.builder)?;
        }
        if !overrides.fast_helper.is_empty() {
            effective.roles.fast_helper = validate_list("fast_helper", &overrides.fast_helper)?;
        }
        if !overrides.blind_reviewer.is_empty() {
            effective.roles.blind_reviewer =
                validate_list("blind_reviewer", &overrides.blind_reviewer)?;
        }
        if !overrides.rescue.is_empty() {
            effective.roles.rescue = validate_list("rescue", &overrides.rescue)?;
        }

        Ok(effective)
    }
}

/// Resolve `~/.config/bellhop-ai/config.toml`.
pub fn default_global_config_path() -> Result<PathBuf> {
    if let Some(explicit) = std::env::var_os("BELLHOP_CONFIG_PATH")
        && !explicit.is_empty()
    {
        return Ok(PathBuf::from(explicit));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg).join("bellhop-ai").join("config.toml"));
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
        .join("config.toml"))
}

fn open_lock_file(path: &Path) -> Result<File> {
    let lock_path = path.with_extension("toml.lock");
    OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(lock_path)
        .map_err(BellhopError::from)
}

fn format_unknown_global_key(key: &str) -> String {
    let mut best: Option<(&str, f64)> = None;
    for candidate in KNOWN_GLOBAL_KEYS {
        let score = strsim::jaro_winkler(key, candidate);
        if score >= 0.75 && best.is_none_or(|(_, s)| score > s) {
            best = Some((candidate, score));
        }
    }
    match best {
        Some((hint, _)) => format!("Unknown key '{key}' in config.toml — did you mean '{hint}'?"),
        None => format!("Unknown key '{key}' in config.toml."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn default_roles_avoid_claude_builder_and_prefer_cross_family_review() {
        let mut cfg = GlobalConfig::default();
        for (name, kind) in [
            ("claude", ProviderKind::Claude),
            ("agy", ProviderKind::Agy),
            ("codex", ProviderKind::Codex),
        ] {
            cfg.providers.insert(
                name.into(),
                ProviderEntry {
                    kind,
                    auth_route: AuthRoute::Subscription,
                    billing_mode: BillingMode::IncludedOnly,
                    overage_policy: OveragePolicy::ForbidOverage,
                    command: name.into(),
                    base_url: String::new(),
                    api_key_env: String::new(),
                    model: String::new(),
                    effort: String::new(),
                    scopes: default_scopes(),
                    quota_remaining: "unknown".into(),
                    enabled: true,
                    extra_args: Vec::new(),
                    allow_repo_selection: None,
                },
            );
        }
        cfg.populate_default_roles();
        assert_eq!(cfg.roles.lead.first().map(String::as_str), Some("claude"));
        assert_eq!(cfg.roles.builder.first().map(String::as_str), Some("agy"));
        assert_ne!(
            cfg.roles.blind_reviewer.first(),
            cfg.roles.builder.first()
        );
    }

    #[test]
    fn roundtrip_save_and_typo_hints() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");
        let mut cfg = GlobalConfig::default();
        cfg.populate_default_roles();
        cfg.save(Some(&path)).unwrap();

        let (_, loaded) = GlobalConfig::load_or_default(Some(&path)).unwrap();
        assert_eq!(loaded.config.schema_version, 1);
        assert!(loaded.warnings.is_empty());

        let parsed = GlobalConfig::parse_str("schema_version = 1\nrols = {}\n").unwrap();
        assert!(parsed.warnings.iter().any(|w| w.contains("roles")));
    }

    #[test]
    fn effective_with_project_roles_enforces_profile_allowlist_and_metered_api_guard() {
        let mut cfg = GlobalConfig::default();
        cfg.providers.insert(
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
                scopes: default_scopes(),
                quota_remaining: "unknown".into(),
                enabled: true,
                extra_args: Vec::new(),
                allow_repo_selection: None,
            },
        );
        cfg.providers.insert(
            "metered_api".into(),
            ProviderEntry {
                kind: ProviderKind::OpenaiCompatible,
                auth_route: AuthRoute::Api,
                billing_mode: BillingMode::MeteredApi,
                overage_policy: OveragePolicy::Capped,
                command: String::new(),
                base_url: "https://api.example.invalid/v1".into(),
                api_key_env: "OPENAI_API_KEY".into(),
                model: "gpt".into(),
                effort: String::new(),
                scopes: default_scopes(),
                quota_remaining: "unknown".into(),
                enabled: true,
                extra_args: Vec::new(),
                allow_repo_selection: None,
            },
        );
        cfg.roles.lead = vec!["claude".into()];

        let ok = cfg
            .effective_with_project_roles(&crate::config::ProjectRoleOverrides {
                builder: vec!["claude".into()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(ok.roles.builder, vec!["claude"]);
        assert_eq!(ok.roles.lead, vec!["claude"]);

        let unknown_err = cfg
            .effective_with_project_roles(&crate::config::ProjectRoleOverrides {
                lead: vec!["evil_profile".into()],
                ..Default::default()
            })
            .unwrap_err();
        assert!(unknown_err.to_string().contains("unknown profile"));

        let api_err = cfg
            .effective_with_project_roles(&crate::config::ProjectRoleOverrides {
                builder: vec!["metered_api".into()],
                ..Default::default()
            })
            .unwrap_err();
        assert!(api_err.to_string().contains("allow_repo_selection = true"));

        cfg.providers.get_mut("metered_api").unwrap().allow_repo_selection = Some(true);
        let opted_in = cfg
            .effective_with_project_roles(&crate::config::ProjectRoleOverrides {
                builder: vec!["metered_api".into()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(opted_in.roles.builder, vec!["metered_api"]);
    }
}
