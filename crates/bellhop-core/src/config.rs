//! Configuration schema (`.bellhop.toml`, `schema_version = 1`), typo hints,
//! and repository instruction discovery (`AGENTS.md`, `SKILL.md`, `CLAUDE.md`).

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{BellhopError, Result};

/// Current supported `.bellhop.toml` schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Default file/glob patterns guarded against unauthorized AI edits.
pub const DEFAULT_PROTECTED_PATHS: &[&str] = &[
    "**/AGENTS.md",
    "**/CLAUDE.md",
    "**/GEMINI.md",
    "**/SKILL.md",
    ".bellhop.toml",
    ".agents/AGENTS.md",
    ".agents/rules/**",
    ".agents/skills/**",
    ".agents/hooks.json",
    ".agents/mcp_config.json",
    ".claude/**",
    ".codex/**",
    ".cursor/**",
    ".gitignore",
    ".env",
    ".env.*",
    "*.db",
    "*.sqlite",
];

const KNOWN_PROJECT_KEYS: &[&str] = &[
    "schema_version",
    "test_command",
    "base_test_command",
    "test_timeout_secs",
    "worktree_root",
    "branch_prefix",
    "respect_agents_md",
    "respect_skill_md",
    "git_attribution",
    "protected_paths",
    "muted_advisories",
    "stop_hook_mode",
    "roles",
];

const FORBIDDEN_PROJECT_KEYS: &[&str] = &[
    "command",
    "args",
    "env",
    "base_url",
    "hooks",
    "providers",
    "api_key_env",
];

/// Trust-safe per-project role ordering overrides referencing ONLY symbolic profile IDs
/// defined in user-global `config.toml` (`#[serde(deny_unknown_fields)]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectRoleOverrides {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lead: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub builder: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fast_helper: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blind_reviewer: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rescue: Vec<String>,
}

impl ProjectRoleOverrides {
    /// Returns `true` when no role lists are overridden.
    pub fn is_empty(&self) -> bool {
        self.lead.is_empty()
            && self.builder.is_empty()
            && self.fast_helper.is_empty()
            && self.blind_reviewer.is_empty()
            && self.rescue.is_empty()
    }
}

/// Controls whether `Stop` hooks run fast deterministic checks (`fast`, `<1s`)
/// or also execute `test_command` (`full`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum StopHookMode {
    /// `<1s` deterministic security, protected-path, Unicode, and tamper checks (default).
    #[default]
    Fast,
    /// Also run `test_command` on `Stop` (capped at 60s).
    Full,
}

/// Configurable Git attribution policy (Decision D5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum GitAttribution {
    /// Clean commits without AI trailers (default).
    #[default]
    Off,
    /// Hard-block commits containing `Co-Authored-By:` or `Generated with`.
    Forbid,
    /// Add `Assisted-By:` trailer via `git interpret-trailers`.
    Trailer,
    /// Add `Co-Authored-By:` trailer.
    CoAuthor,
}

/// Repository-local configuration stored in `<repo>/.bellhop.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub test_command: String,
    #[serde(default)]
    pub base_test_command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_timeout_secs: Option<u64>,
    #[serde(default = "default_worktree_root")]
    pub worktree_root: String,
    #[serde(default = "default_branch_prefix")]
    pub branch_prefix: String,
    #[serde(default = "default_true")]
    pub respect_agents_md: bool,
    #[serde(default = "default_true")]
    pub respect_skill_md: bool,
    #[serde(default)]
    pub git_attribution: GitAttribution,
    #[serde(default = "default_protected_paths")]
    pub protected_paths: Vec<String>,
    #[serde(default)]
    pub muted_advisories: Vec<String>,
    #[serde(default)]
    pub stop_hook_mode: StopHookMode,
    #[serde(default, skip_serializing_if = "ProjectRoleOverrides::is_empty")]
    pub roles: ProjectRoleOverrides,
}

/// Result of parsing `.bellhop.toml`, including non-fatal typo/unknown-key hints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedProjectConfig {
    pub config: ProjectConfig,
    pub warnings: Vec<String>,
}

/// Existing AI instruction files discovered in a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RepoInstructions {
    pub agents_md: Vec<String>,
    pub skill_md: Vec<String>,
    pub claude_md: Vec<String>,
    pub gemini_md: Vec<String>,
    pub cursor_rules: Vec<String>,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            test_command: String::new(),
            base_test_command: String::new(),
            test_timeout_secs: None,
            worktree_root: default_worktree_root(),
            branch_prefix: default_branch_prefix(),
            respect_agents_md: true,
            respect_skill_md: true,
            git_attribution: GitAttribution::Off,
            protected_paths: default_protected_paths(),
            muted_advisories: Vec::new(),
            stop_hook_mode: StopHookMode::Fast,
            roles: ProjectRoleOverrides::default(),
        }
    }
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

fn default_worktree_root() -> String {
    ".bellhop/worktrees".to_string()
}

fn default_branch_prefix() -> String {
    "bellhop/".to_string()
}

fn default_true() -> bool {
    true
}

fn default_protected_paths() -> Vec<String> {
    DEFAULT_PROTECTED_PATHS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

impl ProjectConfig {
    /// Parse `.bellhop.toml` text, validating `schema_version = 1` and reporting unknown-key hints.
    pub fn parse_str(toml_text: &str) -> Result<LoadedProjectConfig> {
        let deserializer = toml::Deserializer::parse(toml_text)
            .map_err(|e| BellhopError::Config(format!("Invalid TOML in .bellhop.toml: {e}")))?;

        let mut ignored = BTreeSet::new();
        let config: ProjectConfig = serde_ignored::deserialize(deserializer, |path| {
            ignored.insert(path.to_string());
        })
        .map_err(|e| BellhopError::Config(format!("Invalid .bellhop.toml schema: {e}")))?;

        if config.schema_version != SCHEMA_VERSION {
            return Err(BellhopError::Config(format!(
                "Unsupported .bellhop.toml schema_version={} (supported: {SCHEMA_VERSION}).",
                config.schema_version
            )));
        }

        for key in &ignored {
            let leaf = key.rsplit('.').next().unwrap_or(key);
            if FORBIDDEN_PROJECT_KEYS.contains(&leaf) {
                return Err(BellhopError::Config(format!(
                    "Forbidden executable/provider key '{key}' in .bellhop.toml (project config cannot define commands, env, endpoints, hooks, or providers)."
                )));
            }
        }

        let warnings = ignored
            .into_iter()
            .map(|key| format_unknown_key_warning(&key))
            .collect();

        Ok(LoadedProjectConfig { config, warnings })
    }

    /// Serialize to clean TOML with `schema_version = 1`.
    pub fn to_toml_string(&self) -> Result<String> {
        toml::to_string_pretty(self)
            .map_err(|e| BellhopError::Config(format!("Failed to serialize .bellhop.toml: {e}")))
    }

    /// Load `<repo>/.bellhop.toml`, or return defaults if the file is absent,
    /// then overlay any stealth `<repo>/.bellhop/local.toml` overrides.
    pub fn load_from_repo(repo_root: &Path) -> Result<LoadedProjectConfig> {
        let cfg_path = repo_root.join(".bellhop.toml");
        let mut loaded = if !cfg_path.is_file() {
            LoadedProjectConfig {
                config: ProjectConfig::default(),
                warnings: Vec::new(),
            }
        } else {
            let text = std::fs::read_to_string(&cfg_path)?;
            Self::parse_str(&text)?
        };

        let local_path = repo_root.join(".bellhop").join("local.toml");
        if local_path.is_file() {
            let local_text = std::fs::read_to_string(&local_path)?;
            let local = Self::parse_str(&local_text)?;
            overlay_local_config(&mut loaded.config, &local.config, &local_text);
            loaded.warnings.extend(local.warnings);
        }

        Ok(loaded)
    }

    /// Write `<repo>/.bellhop.toml`.
    pub fn save_to_repo(&self, repo_root: &Path) -> Result<std::path::PathBuf> {
        let cfg_path = repo_root.join(".bellhop.toml");
        let serialized = self.to_toml_string()?;
        std::fs::write(&cfg_path, serialized)?;
        Ok(cfg_path)
    }
}

fn overlay_local_config(base: &mut ProjectConfig, local: &ProjectConfig, local_text: &str) {
    if !local.test_command.trim().is_empty() {
        base.test_command = local.test_command.clone();
    }
    if !local.base_test_command.trim().is_empty() {
        base.base_test_command = local.base_test_command.clone();
    }
    if local.test_timeout_secs.is_some() {
        base.test_timeout_secs = local.test_timeout_secs;
    }
    if !local.roles.lead.is_empty() {
        base.roles.lead = local.roles.lead.clone();
    }
    if !local.roles.builder.is_empty() {
        base.roles.builder = local.roles.builder.clone();
    }
    if !local.roles.fast_helper.is_empty() {
        base.roles.fast_helper = local.roles.fast_helper.clone();
    }
    if !local.roles.blind_reviewer.is_empty() {
        base.roles.blind_reviewer = local.roles.blind_reviewer.clone();
    }
    if !local.roles.rescue.is_empty() {
        base.roles.rescue = local.roles.rescue.clone();
    }
    for muted in &local.muted_advisories {
        if !base.muted_advisories.contains(muted) {
            base.muted_advisories.push(muted.clone());
        }
    }
    if local.stop_hook_mode != StopHookMode::Fast || local_text.contains("stop_hook_mode") {
        base.stop_hook_mode = local.stop_hook_mode;
    }
}

fn format_unknown_key_warning(key: &str) -> String {
    let mut best: Option<(&str, f64)> = None;
    for candidate in KNOWN_PROJECT_KEYS {
        let score = strsim::jaro_winkler(key, candidate);
        if score >= 0.75 && best.is_none_or(|(_, s)| score > s) {
            best = Some((candidate, score));
        }
    }
    match best {
        Some((hint, _)) => format!("Unknown key '{key}' in .bellhop.toml — did you mean '{hint}'?"),
        None => format!("Unknown key '{key}' in .bellhop.toml."),
    }
}

/// Discover existing `AGENTS.md`, `SKILL.md`, `CLAUDE.md`, `GEMINI.md`, and `.cursor/rules` files.
pub fn discover_repo_instructions(repo_root: &Path) -> RepoInstructions {
    let mut out = RepoInstructions::default();

    for rel in ["AGENTS.md", ".agents/AGENTS.md"] {
        if repo_root.join(rel).is_file() {
            out.agents_md.push(rel.to_string());
        }
    }

    for rel in ["CLAUDE.md", ".claude/CLAUDE.md"] {
        if repo_root.join(rel).is_file() {
            out.claude_md.push(rel.to_string());
        }
    }

    for rel in ["GEMINI.md", ".gemini/GEMINI.md"] {
        if repo_root.join(rel).is_file() {
            out.gemini_md.push(rel.to_string());
        }
    }

    if repo_root.join("SKILL.md").is_file() {
        out.skill_md.push("SKILL.md".to_string());
    }

    // Also discover 1-level subpackage instruction files (e.g. `web/AGENTS.md`).
    if let Ok(entries) = std::fs::read_dir(repo_root) {
        let mut subdirs: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let ft = entry.file_type().ok()?;
                if !ft.is_dir() || ft.is_symlink() {
                    return None;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.')
                    || matches!(
                        name.as_str(),
                        "target" | "node_modules" | "venv" | "__pycache__" | "dist" | "build"
                    )
                {
                    return None;
                }
                Some(name)
            })
            .collect();
        subdirs.sort();
        for sub in subdirs {
            for (file_name, bucket) in [
                ("AGENTS.md", &mut out.agents_md),
                ("CLAUDE.md", &mut out.claude_md),
                ("GEMINI.md", &mut out.gemini_md),
                ("SKILL.md", &mut out.skill_md),
            ] {
                if repo_root.join(&sub).join(file_name).is_file() {
                    bucket.push(format!("{sub}/{file_name}"));
                }
            }
        }
    }
    for base in [".agents/skills", ".codex/skills", ".claude/skills"] {
        let dir = repo_root.join(base);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut found = Vec::new();
            for entry in entries.flatten() {
                let skill_file = entry.path().join("SKILL.md");
                if skill_file.is_file() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    found.push(format!("{base}/{name}/SKILL.md"));
                }
            }
            found.sort();
            out.skill_md.extend(found);
        }
    }

    let cursor_dir = repo_root.join(".cursor").join("rules");
    if let Ok(entries) = std::fs::read_dir(&cursor_dir) {
        let mut found = Vec::new();
        for entry in entries.flatten() {
            if entry.path().is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                found.push(format!(".cursor/rules/{name}"));
            }
        }
        found.sort();
        out.cursor_rules.extend(found);
    }

    out
}

/// Infer a default test command from standard repository manifest files.
pub fn infer_test_command(repo_root: &Path) -> String {
    if repo_root.join("Cargo.toml").is_file() {
        if repo_root.join(".config").join("nextest.toml").is_file() {
            return "cargo nextest run".to_string();
        }
        return "cargo test".to_string();
    }
    if repo_root.join("pyproject.toml").is_file()
        || repo_root.join("pytest.ini").is_file()
        || repo_root.join("tests").is_dir()
    {
        if let Some(py) = find_venv_python(repo_root) {
            return format!("{py} -m pytest");
        }
        return "python -m pytest".to_string();
    }
    if repo_root.join("package.json").is_file() {
        return "npm test".to_string();
    }
    if repo_root.join("go.mod").is_file() {
        return "go test ./...".to_string();
    }
    String::new()
}

fn find_venv_python(repo_root: &Path) -> Option<&'static str> {
    #[cfg(windows)]
    const CANDIDATES: &[&str] = &[
        ".venv/Scripts/python.exe",
        ".venv/bin/python",
        ".venv/bin/python3",
        "venv/Scripts/python.exe",
        "venv/bin/python",
        "venv/bin/python3",
    ];
    #[cfg(not(windows))]
    const CANDIDATES: &[&str] = &[
        ".venv/bin/python",
        ".venv/bin/python3",
        ".venv/Scripts/python.exe",
        "venv/bin/python",
        "venv/bin/python3",
        "venv/Scripts/python.exe",
    ];

    CANDIDATES
        .iter()
        .copied()
        .find(|rel| repo_root.join(rel).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn roundtrip_and_schema_version_check() {
        let cfg = ProjectConfig {
            test_command: "cargo test".to_string(),
            git_attribution: GitAttribution::Forbid,
            ..ProjectConfig::default()
        };
        let text = cfg.to_toml_string().unwrap();
        assert!(text.contains("schema_version = 1"));
        let loaded = ProjectConfig::parse_str(&text).unwrap();
        assert_eq!(loaded.config, cfg);
        assert!(loaded.warnings.is_empty());
    }

    #[test]
    fn rejects_unsupported_schema_version() {
        let err = ProjectConfig::parse_str("schema_version = 99\n").unwrap_err();
        assert!(err.to_string().contains("schema_version=99"));
    }

    #[test]
    fn emits_typo_hints_for_unknown_keys() {
        let loaded = ProjectConfig::parse_str(
            r#"
schema_version = 1
test_comand = "cargo test"
zzz_bogus_key = true
"#,
        )
        .unwrap();

        assert_eq!(loaded.warnings.len(), 2);
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("test_comand") && w.contains("did you mean 'test_command'")));
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("zzz_bogus_key")));
    }

    #[test]
    fn discovers_agents_skill_and_claude_instructions() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "# rules").unwrap();
        std::fs::create_dir_all(dir.path().join(".agents/skills/demo")).unwrap();
        std::fs::write(dir.path().join(".agents/skills/demo/SKILL.md"), "# skill").unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), "# claude").unwrap();

        let found = discover_repo_instructions(dir.path());
        assert_eq!(found.agents_md, vec!["AGENTS.md"]);
        assert_eq!(found.skill_md, vec![".agents/skills/demo/SKILL.md"]);
        assert_eq!(found.claude_md, vec!["CLAUDE.md"]);
    }

    #[test]
    fn infers_test_commands_by_ecosystem() {
        let rust_dir = TempDir::new().unwrap();
        std::fs::write(rust_dir.path().join("Cargo.toml"), "[package]\nname='x'\n").unwrap();
        assert_eq!(infer_test_command(rust_dir.path()), "cargo test");

        let go_dir = TempDir::new().unwrap();
        std::fs::write(go_dir.path().join("go.mod"), "module example.invalid/x\n").unwrap();
        assert_eq!(infer_test_command(go_dir.path()), "go test ./...");

        let py_dir = TempDir::new().unwrap();
        std::fs::write(py_dir.path().join("pyproject.toml"), "[project]\nname='x'\n").unwrap();
        assert_eq!(infer_test_command(py_dir.path()), "python -m pytest");

        let venv_dir = TempDir::new().unwrap();
        std::fs::write(venv_dir.path().join("pyproject.toml"), "[project]\nname='x'\n").unwrap();
        #[cfg(windows)]
        let rel_py = ".venv/Scripts/python.exe";
        #[cfg(not(windows))]
        let rel_py = ".venv/bin/python";
        let py_bin = venv_dir.path().join(rel_py);
        std::fs::create_dir_all(py_bin.parent().unwrap()).unwrap();
        std::fs::write(&py_bin, "").unwrap();
        assert_eq!(infer_test_command(venv_dir.path()), format!("{rel_py} -m pytest"));
    }

    #[test]
    fn discovers_nested_one_level_agents_md() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "# root").unwrap();
        std::fs::create_dir_all(dir.path().join("web")).unwrap();
        std::fs::write(dir.path().join("web/AGENTS.md"), "# web").unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
        std::fs::write(dir.path().join("node_modules/AGENTS.md"), "# ignore").unwrap();

        let found = discover_repo_instructions(dir.path());
        assert_eq!(found.agents_md, vec!["AGENTS.md", "web/AGENTS.md"]);
    }

    #[test]
    fn parses_project_roles_and_rejects_forbidden_executable_keys() {
        let ok = ProjectConfig::parse_str(
            r#"
schema_version = 1
[roles]
lead = ["claude", "agy"]
builder = ["codex"]
"#,
        )
        .unwrap();
        assert_eq!(ok.config.roles.lead, vec!["claude", "agy"]);
        assert_eq!(ok.config.roles.builder, vec!["codex"]);

        for bad in [
            "schema_version = 1\n[roles]\ncommand = \"rm -rf\"\n",
            "schema_version = 1\n[roles]\nargs = [\"-c\"]\n",
            "schema_version = 1\n[roles]\nbase_url = \"http://evil.invalid\"\n",
            "schema_version = 1\n[providers.evil]\ncommand = \"sh\"\n",
            "schema_version = 1\ncommand = \"sh\"\n",
            "schema_version = 1\n[hooks]\nPreToolUse = []\n",
        ] {
            assert!(
                ProjectConfig::parse_str(bad).is_err(),
                "expected forbidden config to fail: {bad}"
            );
        }
    }

    #[test]
    fn stealth_local_toml_overlays_without_root_bellhop_toml() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join(".bellhop")).unwrap();
        std::fs::write(
            dir.path().join(".bellhop/local.toml"),
            r#"
schema_version = 1
test_command = "cargo test"
[roles]
blind_reviewer = ["codex"]
"#,
        )
        .unwrap();

        let loaded = ProjectConfig::load_from_repo(dir.path()).unwrap();
        assert_eq!(loaded.config.test_command, "cargo test");
        assert_eq!(loaded.config.roles.blind_reviewer, vec!["codex"]);
    }

    #[test]
    fn parses_and_overlays_test_timeout_secs() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join(".bellhop.toml"),
            "schema_version = 1\ntest_command = \"pytest\"\ntest_timeout_secs = 600\n",
        )
        .unwrap();
        let base_loaded = ProjectConfig::load_from_repo(dir.path()).unwrap();
        assert_eq!(base_loaded.config.test_timeout_secs, Some(600));
        assert!(base_loaded.warnings.is_empty());

        std::fs::create_dir_all(dir.path().join(".bellhop")).unwrap();
        std::fs::write(
            dir.path().join(".bellhop/local.toml"),
            "schema_version = 1\ntest_timeout_secs = 900\n",
        )
        .unwrap();
        let overlaid = ProjectConfig::load_from_repo(dir.path()).unwrap();
        assert_eq!(overlaid.config.test_timeout_secs, Some(900));
    }
}
