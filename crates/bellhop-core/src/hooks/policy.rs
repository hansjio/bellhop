//! Path, secret-access, and shell-command policies for `PreToolUse` hooks.

use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde_json::Value;

use crate::{BellhopError, Result};

const SAFE_ENV_TEMPLATES: &[&str] = &[
    ".env.example",
    ".env.sample",
    ".env.template",
    ".env.dist",
    ".env.schema",
];

const SHELL_WRITE_VERBS: &[&str] = &[
    "tee",
    "mv",
    "cp",
    "rm",
    "del",
    "erase",
    "ren",
    "rename",
    "truncate",
    "set-content",
    "out-file",
    "add-content",
    "remove-item",
    "move-item",
    "copy-item",
];

/// Return `true` when `raw_path` refers to a secret file (`.env`, `.env.*`, keys/certs),
/// excluding safe template files like `.env.example`.
pub fn is_secret_path(raw_path: &str) -> bool {
    let norm = raw_path
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .replace('\\', "/");
    if norm.is_empty() {
        return false;
    }
    let trimmed = norm.trim_end_matches('/');
    let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let lower = base.to_ascii_lowercase();

    if SAFE_ENV_TEMPLATES.contains(&lower.as_str()) {
        return false;
    }
    if lower == ".env" || lower.starts_with(".env.") {
        return true;
    }
    if lower == "id_rsa"
        || lower.starts_with("id_rsa.")
        || lower == "id_ed25519"
        || lower.starts_with("id_ed25519.")
    {
        return true;
    }
    lower.ends_with(".pem") || lower.ends_with(".key")
}

/// Return `true` when a search/grep glob pattern targets secret files (e.g. `.env*`, `*.pem`)
/// without matching normal source/doc files.
pub fn is_secret_glob(raw_glob: &str) -> bool {
    let norm = raw_glob
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .replace('\\', "/");
    if norm.is_empty() {
        return false;
    }
    if is_secret_path(&norm) {
        return true;
    }

    let mut builder = GlobSetBuilder::new();
    let Ok(direct) = GlobBuilder::new(&norm).case_insensitive(true).build() else {
        return false;
    };
    builder.add(direct);
    if !norm.contains('/')
        && let Ok(nested) = GlobBuilder::new(&format!("**/{norm}"))
            .case_insensitive(true)
            .build()
    {
        builder.add(nested);
    }
    let Ok(globset) = builder.build() else {
        return false;
    };

    const SECRET_PROBES: &[&str] = &[
        ".env",
        ".env.local",
        ".env.production",
        "sub/.env",
        "sub/.env.local",
        "id_rsa",
        "id_ed25519",
        "secret.pem",
        "private.key",
    ];
    const BENIGN_PROBES: &[&str] = &["README.md", "src/main.rs"];

    let hits_secret = SECRET_PROBES.iter().any(|p| !globset.matches(p).is_empty());
    let hits_benign = BENIGN_PROBES.iter().any(|p| !globset.matches(p).is_empty());
    hits_secret && !hits_benign
}

/// Build a `GlobSet` for `protected_paths`, case-insensitive on Windows and macOS.
pub fn build_protected_globset(patterns: &[String]) -> Result<GlobSet> {
    let case_insensitive = cfg!(any(windows, target_os = "macos"));
    let mut builder = GlobSetBuilder::new();
    for pat in patterns {
        let glob = GlobBuilder::new(pat)
            .case_insensitive(case_insensitive)
            .build()
            .map_err(|e| BellhopError::Config(format!("Invalid protected_paths glob '{pat}': {e}")))?;
        builder.add(glob);
    }
    builder
        .build()
        .map_err(|e| BellhopError::Config(format!("Failed to build protected_paths globset: {e}")))
}

/// Normalize a raw file path relative to `repo_root` when possible.
pub fn normalize_repo_relative(repo_root: &Path, raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        let norm = trimmed.replace('\\', "/");
        let stripped = norm.trim_start_matches("./");
        return (!stripped.is_empty()).then(|| stripped.to_string());
    }

    let root_norm = dunce::canonicalize(repo_root)
        .unwrap_or_else(|_| repo_root.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/");
    let target_norm = dunce::canonicalize(path)
        .unwrap_or_else(|_| PathBuf::from(trimmed))
        .to_string_lossy()
        .replace('\\', "/");

    #[cfg(windows)]
    let rel = {
        let root_cmp = root_norm.trim_end_matches('/').to_ascii_lowercase();
        let target_cmp = target_norm.to_ascii_lowercase();
        if target_cmp == root_cmp {
            Some(String::new())
        } else if target_cmp.starts_with(&format!("{root_cmp}/")) {
            Some(target_norm[root_cmp.len() + 1..].to_string())
        } else {
            None
        }
    };
    #[cfg(not(windows))]
    let rel = {
        let root_cmp = root_norm.trim_end_matches('/');
        if target_norm == root_cmp {
            Some(String::new())
        } else {
            target_norm
                .strip_prefix(&format!("{root_cmp}/"))
                .map(str::to_string)
        }
    };

    rel.filter(|s| !s.is_empty())
}

/// Extract a shell command string from a hook payload (`Bash`, `Shell`, `run_command`).
pub fn extract_shell_command(payload: &Value) -> Option<String> {
    let sources = [payload.get("tool_input"), Some(payload)];
    for src in sources.into_iter().flatten() {
        for key in ["command", "cmd", "CommandLine", "script"] {
            if let Some(s) = src.get(key).and_then(Value::as_str) {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

/// Check a shell command string for secret file access (read or write) or writes to protected paths.
pub fn check_shell_command(
    command: &str,
    repo_root: &Path,
    protected: &GlobSet,
) -> Option<String> {
    let tokens = tokenize_shell(command);
    for tok in &tokens {
        let candidate = tok.rsplit('=').next().unwrap_or(tok);
        let after_colon = candidate.rsplit_once(':').map(|(_, after)| after);
        if is_secret_path(tok)
            || is_secret_path(candidate)
            || after_colon.is_some_and(is_secret_path)
        {
            return Some(format!(
                "Bellhop blocked shell access to secret file '{tok}'."
            ));
        }
    }

    if !has_shell_write_indicator(command, &tokens) {
        return None;
    }

    for tok in &tokens {
        let candidate = tok.rsplit('=').next().unwrap_or(tok);
        if let Some(rel) = normalize_repo_relative(repo_root, candidate)
            && !protected.matches(&rel).is_empty()
        {
            return Some(format!(
                "Bellhop blocked shell write to protected path '{rel}'."
            ));
        }
    }

    None
}

fn tokenize_shell(command: &str) -> Vec<&str> {
    command
        .split(|c: char| {
            c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '(' | ')' | '\'' | '"' | '`')
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn has_shell_write_indicator(command: &str, tokens: &[&str]) -> bool {
    if command.contains('>') {
        return true;
    }
    let mut saw_sed = false;
    for tok in tokens {
        let lower = tok.to_ascii_lowercase();
        let verb = lower.rsplit('/').next().unwrap_or(&lower);
        let verb = verb.rsplit('\\').next().unwrap_or(verb);
        if SHELL_WRITE_VERBS.contains(&verb) {
            return true;
        }
        if verb == "sed" {
            saw_sed = true;
        } else if saw_sed && (lower == "-i" || lower.starts_with("-i") || lower == "--in-place") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_PROTECTED_PATHS;

    fn default_globset() -> GlobSet {
        let patterns: Vec<String> = DEFAULT_PROTECTED_PATHS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        build_protected_globset(&patterns).unwrap()
    }

    #[test]
    fn secret_path_blocks_case_variants_and_allows_templates() {
        assert!(is_secret_path(".env"));
        assert!(is_secret_path(".ENV"));
        assert!(is_secret_path("E:\\repo\\.ENV"));
        assert!(is_secret_path(".env.local"));
        assert!(is_secret_path("deploy/.env.production"));
        assert!(is_secret_path("keys/prod.key"));
        assert!(is_secret_path("certs/server.PEM"));
        assert!(is_secret_path("~/.ssh/id_ed25519"));

        assert!(!is_secret_path(".env.example"));
        assert!(!is_secret_path(".ENV.SAMPLE"));
        assert!(!is_secret_path(".env.template"));
        assert!(!is_secret_path("AGENTS.md"));
        assert!(!is_secret_path("src/env_config.rs"));
    }

    #[test]
    fn shell_command_blocks_secret_reads_writes_and_protected_mutations() {
        let root = Path::new(".");
        let globset = default_globset();

        assert!(check_shell_command("cat .env", root, &globset).is_some());
        assert!(check_shell_command("Get-Content .\\.ENV", root, &globset).is_some());
        assert!(check_shell_command("echo X=1 >> .env", root, &globset).is_some());
        assert!(check_shell_command("echo X=1>>.env.local", root, &globset).is_some());
        assert!(check_shell_command("echo '# bad' >> AGENTS.md", root, &globset).is_some());
        assert!(check_shell_command("sed -i 's/a/b/' web/AGENTS.md", root, &globset).is_some());

        // Benign reads of non-secret protected docs & templates stay allowed.
        assert_eq!(check_shell_command("cat AGENTS.md", root, &globset), None);
        assert_eq!(check_shell_command("cat .env.example", root, &globset), None);
        assert_eq!(check_shell_command("git status -sb", root, &globset), None);

        // Git history reads of secrets must be blocked, while .env.example stays allowed.
        assert!(check_shell_command("git show HEAD:.env", root, &globset).is_some());
        assert!(check_shell_command("git show origin/main:web/.env.local", root, &globset).is_some());
        assert_eq!(check_shell_command("git show HEAD:.env.example", root, &globset), None);
    }

    #[test]
    fn secret_glob_blocks_env_patterns_and_allows_normal_globs() {
        assert!(is_secret_glob(".env*"));
        assert!(is_secret_glob("**/.env.*"));
        assert!(is_secret_glob("*.pem"));
        assert!(is_secret_glob("{.env,.env.*}"));

        assert!(!is_secret_glob("*.rs"));
        assert!(!is_secret_glob("*"));
        assert!(!is_secret_glob("**/*"));
        assert!(!is_secret_glob(".env.example"));
    }
}
