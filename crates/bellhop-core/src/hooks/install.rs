//! Idempotent native hook installer (`bellhop-ai install-hooks`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::git::GitRunner;
use crate::hooks::HookHarness;
use crate::{BellhopError, Result};

/// Target installation scope for harness hook configs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HookInstallScope {
    Project,
    User,
}

/// Options controlling [`install_hooks`].
#[derive(Debug, Clone)]
pub struct InstallHooksOptions {
    pub repo: Option<PathBuf>,
    pub harnesses: Vec<HookHarness>,
    pub scope: HookInstallScope,
    pub binary_override: Option<PathBuf>,
    pub dry_run: bool,
}

/// Result for one harness config file updated by [`install_hooks`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledHarnessConfig {
    pub harness: HookHarness,
    pub config_path: PathBuf,
    pub events: Vec<String>,
    pub changed: bool,
    pub note: Option<String>,
}

/// Aggregate installation report returned by [`install_hooks`].
#[derive(Debug, Clone, Serialize)]
pub struct InstallHooksReport {
    pub scope: HookInstallScope,
    pub binary_path: String,
    pub dry_run: bool,
    pub configs: Vec<InstalledHarnessConfig>,
}

/// Install or refresh Bellhop native hooks for the requested harnesses.
pub fn install_hooks(opts: &InstallHooksOptions) -> Result<InstallHooksReport> {
    let bin_path = resolve_binary_path(opts.binary_override.as_deref())?;
    let bin_str = format_command_binary(&bin_path);

    let repo_root = match opts.scope {
        HookInstallScope::Project => {
            let base = opts.repo.as_deref().unwrap_or_else(|| Path::new("."));
            Some(
                GitRunner::discover(base)
                    .map(|g| g.repo_root().to_path_buf())
                    .unwrap_or_else(|_| dunce::canonicalize(base).unwrap_or_else(|_| base.to_path_buf())),
            )
        }
        HookInstallScope::User => None,
    };

    let harnesses = if opts.harnesses.is_empty() {
        vec![HookHarness::Claude, HookHarness::Codex, HookHarness::Agy]
    } else {
        opts.harnesses.clone()
    };

    let mut configs = Vec::new();
    for harness in harnesses {
        if harness == HookHarness::Git {
            configs.push(install_git_pre_commit_hook(
                opts.scope,
                repo_root.as_deref(),
                &bin_path,
                opts.dry_run,
            )?);
            continue;
        }
        let cfg_path = target_config_path(harness, opts.scope, repo_root.as_deref())?;
        let harness_bin = match harness {
            HookHarness::Claude => format_claude_command_binary(&bin_path)?,
            _ => bin_str.clone(),
        };
        let desired = desired_hooks_for_harness(harness, &harness_bin);
        let events: Vec<String> = desired.iter().map(|(e, _)| (*e).to_string()).collect();

        let existing_raw = if cfg_path.is_file() {
            std::fs::read_to_string(&cfg_path)?
        } else {
            String::new()
        };

        let mut root_val: Value = if existing_raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&existing_raw).map_err(|e| {
                BellhopError::Config(format!(
                    "Existing hook config '{}' is not valid JSON: {e}",
                    cfg_path.display()
                ))
            })?
        };

        merge_harness_hooks(&mut root_val, desired)?;
        let rendered = format!("{}\n", serde_json::to_string_pretty(&root_val).unwrap());
        let changed = rendered != existing_raw;

        if changed && !opts.dry_run {
            if let Some(parent) = cfg_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&cfg_path, &rendered)?;
        }

        let note = build_post_install_note(harness, opts.scope, repo_root.as_deref());

        configs.push(InstalledHarnessConfig {
            harness,
            config_path: cfg_path,
            events,
            changed,
            note,
        });
    }

    Ok(InstallHooksReport {
        scope: opts.scope,
        binary_path: bin_str,
        dry_run: opts.dry_run,
        configs,
    })
}

fn build_post_install_note(
    harness: HookHarness,
    scope: HookInstallScope,
    repo_root: Option<&Path>,
) -> Option<String> {
    match harness {
        HookHarness::Claude => {
            let mut msg = "Start a new Claude Code session for newly installed hooks to take effect."
                .to_string();
            if scope == HookInstallScope::Project
                && let Some(root) = repo_root
                && is_git_repo_missing_ignore(root, ".claude/settings.local.json")
            {
                msg.push_str(
                    " Tip: add .claude/settings.local.json to .gitignore or .git/info/exclude so your machine-local binary path stays untracked.",
                );
            }
            Some(msg)
        }
        HookHarness::Codex => Some(
            "Run `/hooks` once inside Codex CLI to approve `trusted_hash` for Bellhop hooks."
                .to_string(),
        ),
        HookHarness::Agy | HookHarness::Git => None,
    }
}

fn is_git_repo_missing_ignore(repo_root: &Path, rel_path: &str) -> bool {
    let Ok(git) = GitRunner::discover(repo_root) else {
        return false;
    };
    git.run_raw(&["check-ignore", "-q", rel_path])
        .is_ok_and(|out| out.status_code != 0)
}

fn resolve_binary_path(override_path: Option<&Path>) -> Result<PathBuf> {
    let raw = match override_path {
        Some(p) => p.to_path_buf(),
        None => std::env::current_exe()?,
    };
    Ok(dunce::canonicalize(&raw).unwrap_or(raw))
}

fn format_command_binary(path: &Path) -> String {
    let s = path.to_string_lossy();
    if s.contains(' ') {
        format!("\"{s}\"")
    } else {
        s.into_owned()
    }
}

fn looks_like_windows_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    s.starts_with(r"\\")
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/'))
}

fn format_claude_command_binary(path: &Path) -> Result<String> {
    let raw = path.to_string_lossy();
    let normalized = if cfg!(windows) || looks_like_windows_path(&raw) {
        let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            format!("//{unc}")
        } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
            rest.to_string()
        } else {
            raw.into_owned()
        };
        stripped.replace('\\', "/")
    } else {
        raw.into_owned()
    };
    if normalized
        .chars()
        .any(|c| matches!(c, '$' | '`' | '"' | '\r' | '\n'))
    {
        return Err(BellhopError::Config(format!(
            "Claude hook binary path '{normalized}' contains shell-unsafe characters (`$`, `` ` ``, `\"`, or newline); install `bellhop-ai` to a safe path or pass `--binary`."
        )));
    }
    let needs_quoting = normalized.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '(' | ')'
                    | '\''
                    | '&'
                    | ';'
                    | '|'
                    | '<'
                    | '>'
                    | '!'
                    | '*'
                    | '?'
                    | '['
                    | ']'
                    | '{'
                    | '}'
            )
    });
    if needs_quoting {
        Ok(format!("\"{normalized}\""))
    } else {
        Ok(normalized)
    }
}

fn user_home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            BellhopError::Config("Cannot determine home directory (HOME/USERPROFILE unset)".into())
        })
}

fn target_config_path(
    harness: HookHarness,
    scope: HookInstallScope,
    repo_root: Option<&Path>,
) -> Result<PathBuf> {
    match scope {
        HookInstallScope::Project => {
            let root = repo_root.ok_or_else(|| {
                BellhopError::Config("Project scope requires a repository path.".into())
            })?;
            Ok(match harness {
                HookHarness::Claude => root.join(".claude").join("settings.local.json"),
                HookHarness::Codex => root.join(".codex").join("hooks.json"),
                HookHarness::Agy => root.join(".agents").join("hooks.json"),
                HookHarness::Git => {
                    return Err(BellhopError::Config(
                        "Git pre-commit hook uses git rev-parse --git-path.".into(),
                    ));
                }
            })
        }
        HookInstallScope::User => {
            let home = user_home_dir()?;
            Ok(match harness {
                HookHarness::Claude => home.join(".claude").join("settings.json"),
                HookHarness::Codex => home.join(".codex").join("hooks.json"),
                HookHarness::Agy => home.join(".gemini").join("config").join("hooks.json"),
                HookHarness::Git => {
                    return Err(BellhopError::Config(
                        "`--harness git` only supports `--scope project`.".into(),
                    ));
                }
            })
        }
    }
}

fn desired_hooks_for_harness(harness: HookHarness, bin: &str) -> Vec<(&'static str, Value)> {
    let h = harness.as_str();
    match harness {
        HookHarness::Claude => vec![
            (
                "PreToolUse",
                json!({
                    "matcher": "Edit|Write|MultiEdit|NotebookEdit|Read|Grep|Bash|PowerShell",
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} pre-tool-use") }]
                }),
            ),
            (
                "Stop",
                json!({
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} stop") }]
                }),
            ),
            (
                "PreCompact",
                json!({
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} pre-compact") }]
                }),
            ),
            (
                "SessionStart",
                json!({
                    "matcher": "compact",
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} session-start") }]
                }),
            ),
        ],
        HookHarness::Codex => vec![
            (
                "PreToolUse",
                json!({
                    "matcher": "Edit|Write|MultiEdit|Read|Bash|Shell",
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} pre-tool-use") }]
                }),
            ),
            (
                "Stop",
                json!({
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} stop") }]
                }),
            ),
        ],
        HookHarness::Agy => vec![
            (
                "PreToolUse",
                json!({
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} pre-tool-use") }]
                }),
            ),
            (
                "PostInvocation",
                json!({
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} post-invocation") }]
                }),
            ),
            (
                "Stop",
                json!({
                    "hooks": [{ "type": "command", "command": format!("{bin} hook {h} stop") }]
                }),
            ),
        ],
        HookHarness::Git => Vec::new(),
    }
}

const GIT_HOOK_BEGIN: &str = "# BEGIN BELLHOP PRE-COMMIT";
const GIT_HOOK_END: &str = "# END BELLHOP PRE-COMMIT";

fn format_git_hook_command(bin_path: &Path) -> String {
    let posix = bin_path.to_string_lossy().replace('\\', "/");
    let escaped = posix.replace('\'', "'\\''");
    format!("'{escaped}' verify --rules-only --staged || exit $?")
}

fn validate_git_hook_shebang(existing: &str) -> Result<()> {
    let trimmed = existing.trim_start();
    let Some(rest) = trimmed.strip_prefix("#!") else {
        return Ok(());
    };
    let line = rest.lines().next().unwrap_or("").trim();
    let mut parts = line.split_whitespace();
    let Some(interp) = parts.next() else {
        return Err(BellhopError::Config(
            "Existing `.git/hooks/pre-commit` has an empty `#!` shebang.".into(),
        ));
    };
    let interp_name = Path::new(interp)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let shell_name = if interp_name == "env" {
        parts
            .find(|p| !p.starts_with('-'))
            .and_then(|p| Path::new(p).file_name()?.to_str())
            .unwrap_or("")
    } else {
        interp_name
    };
    if matches!(shell_name, "sh" | "bash" | "dash" | "ash" | "zsh") {
        Ok(())
    } else {
        Err(BellhopError::Config(format!(
            "Existing `.git/hooks/pre-commit` uses non-shell interpreter `{shell_name}`; use `.pre-commit-hooks.yaml` or invoke `bellhop-ai verify --rules-only --staged` from that hook."
        )))
    }
}

fn strip_bellhop_pre_commit_block(existing: &str) -> String {
    if let (Some(start), Some(end)) = (existing.find(GIT_HOOK_BEGIN), existing.find(GIT_HOOK_END))
        && start <= end
    {
        let end_line = existing[end..]
            .find('\n')
            .map_or(existing.len(), |offset| end + offset + 1);
        let mut out = String::with_capacity(existing.len());
        out.push_str(existing[..start].trim_end_matches('\n'));
        let tail = existing[end_line..].trim_start_matches('\n');
        if !out.is_empty() && !tail.is_empty() {
            out.push('\n');
        }
        out.push_str(tail);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        return out;
    }
    existing.to_string()
}

fn upsert_git_pre_commit_block(existing: &str, block: &str) -> Result<String> {
    validate_git_hook_shebang(existing)?;
    let cleaned = strip_bellhop_pre_commit_block(existing);

    if cleaned.trim().is_empty() {
        return Ok(format!("#!/bin/sh\n{block}"));
    }

    // Prepend right after a leading `#!...` shebang so an existing `exit 0`, `exec`,
    // or a previously bottom-appended Bellhop block cannot remain unreachable.
    if cleaned.starts_with("#!")
        && let Some(nl) = cleaned.find('\n')
    {
        let (shebang, rest) = cleaned.split_at(nl + 1);
        let mut out = String::with_capacity(cleaned.len() + block.len() + 2);
        out.push_str(shebang);
        out.push_str(block);
        let rest_trimmed = rest.trim_start_matches('\n');
        if !rest_trimmed.is_empty() {
            out.push('\n');
            out.push_str(rest_trimmed);
        }
        return Ok(out);
    }

    let mut out = String::with_capacity(cleaned.len() + block.len() + 12);
    out.push_str("#!/bin/sh\n");
    out.push_str(block);
    out.push('\n');
    out.push_str(cleaned.trim_start_matches('\n'));
    Ok(out)
}

fn resolve_lexical_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    out
}

fn canonicalize_with_tail(path: &Path) -> PathBuf {
    let mut cur = resolve_lexical_path(path);
    let mut tail = Vec::new();
    while !cur.exists() {
        let Some(name) = cur.file_name() else {
            return resolve_lexical_path(path);
        };
        tail.push(name.to_os_string());
        if !cur.pop() {
            return resolve_lexical_path(path);
        }
    }
    let mut base = dunce::canonicalize(&cur).unwrap_or(cur);
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    base
}

fn install_git_pre_commit_hook(
    scope: HookInstallScope,
    repo_root: Option<&Path>,
    bin_path: &Path,
    dry_run: bool,
) -> Result<InstalledHarnessConfig> {
    if scope != HookInstallScope::Project {
        return Err(BellhopError::Config(
            "`--harness git` requires `--scope project` (inside a Git repository).".into(),
        ));
    }
    let root = repo_root.ok_or_else(|| {
        BellhopError::Config("`--harness git` requires a Git repository path.".into())
    })?;
    let git = GitRunner::discover(root)?;
    let hook_rel = git.run_checked(&["rev-parse", "--git-path", "hooks/pre-commit"])?;
    let raw_hook_path = PathBuf::from(hook_rel.trim());
    let joined_hook_path = if raw_hook_path.is_absolute() {
        raw_hook_path
    } else {
        git.repo_root().join(raw_hook_path)
    };
    let hook_path = canonicalize_with_tail(&joined_hook_path);
    let allowed_roots: Vec<PathBuf> = [
        Some(git.repo_root().to_path_buf()),
        git.common_repo_root(),
    ]
    .into_iter()
    .flatten()
    .map(|p| dunce::canonicalize(&p).unwrap_or(p))
    .collect();
    if !allowed_roots.iter().any(|r| hook_path.starts_with(r)) {
        return Err(BellhopError::Config(format!(
            "Resolved Git hook path '{}' is outside this repository (custom core.hooksPath); refusing to modify external/global hooks in `--scope project`.",
            hook_path.display()
        )));
    }

    if std::fs::symlink_metadata(&joined_hook_path).is_ok_and(|m| m.file_type().is_symlink())
        || std::fs::symlink_metadata(&hook_path).is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(BellhopError::Config(format!(
            "Refusing to modify symlinked Git hook '{}'.",
            hook_path.display()
        )));
    }

    let cmd = format_git_hook_command(bin_path);
    let block = format!("{GIT_HOOK_BEGIN}\n{cmd}\n{GIT_HOOK_END}\n");
    let existing_raw = if hook_path.is_file() {
        std::fs::read_to_string(&hook_path)?
    } else {
        String::new()
    };
    let rendered = upsert_git_pre_commit_block(&existing_raw, &block)?;
    let changed = rendered != existing_raw;

    if changed && !dry_run {
        if let Some(parent) = hook_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&hook_path, &rendered)?;
    }
    #[cfg(unix)]
    if !dry_run && hook_path.is_file() {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path)?.permissions();
        if perms.mode() & 0o111 == 0 {
            perms.set_mode(perms.mode() | 0o755);
            std::fs::set_permissions(&hook_path, perms)?;
        }
    }

    Ok(InstalledHarnessConfig {
        harness: HookHarness::Git,
        config_path: hook_path,
        events: vec!["pre-commit".to_string()],
        changed,
        note: Some(
            "Runs `bellhop-ai verify --rules-only --staged` before each commit; also supports `.pre-commit-hooks.yaml`."
                .to_string(),
        ),
    })
}

fn merge_harness_hooks(root_val: &mut Value, desired: Vec<(&'static str, Value)>) -> Result<()> {
    let root_obj = root_val
        .as_object_mut()
        .ok_or_else(|| BellhopError::Config("Hook config root must be a JSON object.".into()))?;

    let hooks_val = root_obj
        .entry("hooks".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let hooks_obj = hooks_val
        .as_object_mut()
        .ok_or_else(|| BellhopError::Config("Hook config `hooks` field must be a JSON object.".into()))?;

    for (event_name, entry) in desired {
        let arr_val = hooks_obj
            .entry(event_name.to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        let arr = arr_val.as_array_mut().ok_or_else(|| {
            BellhopError::Config(format!("Hook event '{event_name}' must be a JSON array."))
        })?;
        arr.retain(|item| !is_bellhop_hook_entry(item));
        arr.push(entry);
    }
    Ok(())
}

fn is_bellhop_hook_entry(entry: &Value) -> bool {
    entry
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|list| {
            list.iter().any(|h| {
                h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|cmd| cmd.contains("bellhop-ai") && cmd.contains(" hook "))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn install_hooks_is_idempotent_and_preserves_existing_hooks() {
        let repo = TempDir::new().unwrap();
        std::fs::create_dir_all(repo.path().join(".claude")).unwrap();
        std::fs::write(
            repo.path().join(".claude/settings.local.json"),
            serde_json::to_string_pretty(&json!({
                "permissions": { "allow": ["Bash(cargo test:*)"] },
                "hooks": {
                    "PreToolUse": [
                        { "matcher": "Bash", "hooks": [{ "type": "command", "command": "echo custom" }] }
                    ]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let opts = InstallHooksOptions {
            repo: Some(repo.path().to_path_buf()),
            harnesses: vec![HookHarness::Claude, HookHarness::Codex, HookHarness::Agy],
            scope: HookInstallScope::Project,
            binary_override: Some(PathBuf::from("/usr/local/bin/bellhop-ai")),
            dry_run: false,
        };

        let first = install_hooks(&opts).unwrap();
        assert!(first.configs.iter().all(|c| c.changed));

        // Existing custom hook & permissions must remain intact.
        let claude_raw = std::fs::read_to_string(repo.path().join(".claude/settings.local.json")).unwrap();
        let claude_json: Value = serde_json::from_str(&claude_raw).unwrap();
        assert_eq!(claude_json["permissions"]["allow"][0], "Bash(cargo test:*)");
        assert_eq!(claude_json["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
        let bellhop_matcher = claude_json["hooks"]["PreToolUse"][1]["matcher"]
            .as_str()
            .unwrap();
        assert!(bellhop_matcher.contains("Grep") && bellhop_matcher.contains("PowerShell"));
        assert!(first.configs[0]
            .note
            .as_deref()
            .unwrap()
            .contains("Start a new Claude Code session"));

        // Second run must be a no-op.
        let second = install_hooks(&opts).unwrap();
        assert!(second.configs.iter().all(|c| !c.changed));
    }

    #[test]
    fn install_hooks_dry_run_does_not_write_files() {
        let repo = TempDir::new().unwrap();
        let opts = InstallHooksOptions {
            repo: Some(repo.path().to_path_buf()),
            harnesses: vec![HookHarness::Codex],
            scope: HookInstallScope::Project,
            binary_override: Some(PathBuf::from("C:\\Program Files\\Bellhop\\bellhop-ai.exe")),
            dry_run: true,
        };
        let rep = install_hooks(&opts).unwrap();
        assert_eq!(rep.configs.len(), 1);
        assert!(rep.configs[0].changed);
        assert!(rep.configs[0].note.as_deref().unwrap().contains("/hooks"));
        assert!(!repo.path().join(".codex/hooks.json").exists());
    }

    #[test]
    fn git_pre_commit_rejects_non_shell_shebang_and_relocates_bottom_block() {
        let block = "# BEGIN BELLHOP PRE-COMMIT\n'/bin/bellhop-ai' verify --rules-only --staged || exit $?\n# END BELLHOP PRE-COMMIT\n";

        let err = upsert_git_pre_commit_block("#!/usr/bin/env python3\nprint('hi')\n", block)
            .unwrap_err();
        assert!(err.to_string().contains("non-shell interpreter"));

        let legacy_bottom = "#!/bin/sh\necho custom\nexit 0\n\n# BEGIN BELLHOP PRE-COMMIT\nold\n# END BELLHOP PRE-COMMIT\n";
        let relocated = upsert_git_pre_commit_block(legacy_bottom, block).unwrap();
        assert!(
            relocated.find("# BEGIN BELLHOP PRE-COMMIT").unwrap()
                < relocated.find("exit 0").unwrap()
        );
        assert_eq!(relocated.matches("# BEGIN BELLHOP PRE-COMMIT").count(), 1);
    }

    #[test]
    fn format_claude_command_binary_normalizes_windows_paths_and_rejects_unsafe_chars() {
        let cases = [
            (
                r"C:\Users\Alice\.cargo\bin\bellhop-ai.exe",
                "C:/Users/Alice/.cargo/bin/bellhop-ai.exe",
            ),
            (
                r"C:\Program Files\Bellhop\bellhop-ai.exe",
                "\"C:/Program Files/Bellhop/bellhop-ai.exe\"",
            ),
            (
                r"C:\Program Files (x86)\Bellhop\bellhop-ai.exe",
                "\"C:/Program Files (x86)/Bellhop/bellhop-ai.exe\"",
            ),
            (
                r"C:\Tools(1)\bellhop-ai.exe",
                "\"C:/Tools(1)/bellhop-ai.exe\"",
            ),
            (
                r"\\?\C:\Users\Alice\.cargo\bin\bellhop-ai.exe",
                "C:/Users/Alice/.cargo/bin/bellhop-ai.exe",
            ),
            (
                r"\\?\UNC\server\share\bellhop-ai.exe",
                "//server/share/bellhop-ai.exe",
            ),
            (
                r"\\server\share\bellhop-ai.exe",
                "//server/share/bellhop-ai.exe",
            ),
            (
                r"C:\Users\RUNNER~1\bellhop-ai.exe",
                "C:/Users/RUNNER~1/bellhop-ai.exe",
            ),
            ("/usr/local/bin/bellhop-ai", "/usr/local/bin/bellhop-ai"),
            (
                "/opt/my tools/bellhop-ai",
                "\"/opt/my tools/bellhop-ai\"",
            ),
        ];

        for (input, expected) in cases {
            assert_eq!(
                format_claude_command_binary(Path::new(input)).unwrap(),
                expected,
                "unexpected formatted command for {input}"
            );
        }

        #[cfg(not(windows))]
        assert_eq!(
            format_claude_command_binary(Path::new(r"/opt/we\ird/bellhop-ai")).unwrap(),
            r"/opt/we\ird/bellhop-ai"
        );

        for unsafe_path in [
            r"C:\Users\a$b\bellhop-ai.exe",
            r"C:\Users\a`b\bellhop-ai.exe",
            "/opt/bad\"path/bellhop-ai",
            "/opt/bad\npath/bellhop-ai",
        ] {
            assert!(
                format_claude_command_binary(Path::new(unsafe_path)).is_err(),
                "expected unsafe path error for {unsafe_path:?}"
            );
        }
    }

    #[test]
    fn install_hooks_claude_normalizes_windows_paths_for_all_events_and_upgrades_legacy() {
        let repo = TempDir::new().unwrap();
        let claude_path = repo.path().join(".claude/settings.local.json");
        std::fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
        std::fs::write(
            &claude_path,
            serde_json::to_string_pretty(&json!({
                "hooks": {
                    "PreToolUse": [
                        {
                            "matcher": "Bash",
                            "hooks": [{ "type": "command", "command": "echo custom" }]
                        },
                        {
                            "matcher": "Bash",
                            "hooks": [{ "type": "command", "command": r"C:\Users\Alice\.cargo\bin\bellhop-ai.exe hook claude pre-tool-use" }]
                        }
                    ]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let opts = InstallHooksOptions {
            repo: Some(repo.path().to_path_buf()),
            harnesses: vec![HookHarness::Claude],
            scope: HookInstallScope::Project,
            binary_override: Some(PathBuf::from(r"C:\Users\Alice\.cargo\bin\bellhop-ai.exe")),
            dry_run: false,
        };

        let first = install_hooks(&opts).unwrap();
        assert!(first.configs[0].changed);

        let claude_raw = std::fs::read_to_string(&claude_path).unwrap();
        assert_eq!(
            crate::waste::extract_bellhop_hook_binary(&claude_raw),
            Some("C:/Users/Alice/.cargo/bin/bellhop-ai.exe".to_string())
        );
        let claude_json: Value = serde_json::from_str(&claude_raw).unwrap();
        let pre_tool_use = claude_json["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre_tool_use.len(), 2);
        assert_eq!(pre_tool_use[0]["hooks"][0]["command"], "echo custom");

        let expected_events = [
            ("PreToolUse", "pre-tool-use"),
            ("Stop", "stop"),
            ("PreCompact", "pre-compact"),
            ("SessionStart", "session-start"),
        ];
        for (event_key, cli_event) in expected_events {
            let entries = claude_json["hooks"][event_key].as_array().unwrap();
            let bellhop_entry = entries.last().unwrap();
            let cmd = bellhop_entry["hooks"][0]["command"].as_str().unwrap();
            assert_eq!(
                cmd,
                format!("C:/Users/Alice/.cargo/bin/bellhop-ai.exe hook claude {cli_event}")
            );
            assert!(!cmd.contains('\\'), "unexpected backslash in {cmd}");
        }

        // Second run with identical options must be a no-op.
        let second = install_hooks(&opts).unwrap();
        assert!(!second.configs[0].changed);

        // Paths with spaces must be double-quoted and normalized across all Claude events.
        let spaced_opts = InstallHooksOptions {
            binary_override: Some(PathBuf::from(r"C:\Program Files\Bellhop\bellhop-ai.exe")),
            ..opts
        };
        let spaced = install_hooks(&spaced_opts).unwrap();
        assert!(spaced.configs[0].changed);

        let spaced_raw = std::fs::read_to_string(&claude_path).unwrap();
        assert_eq!(
            crate::waste::extract_bellhop_hook_binary(&spaced_raw),
            Some("C:/Program Files/Bellhop/bellhop-ai.exe".to_string())
        );
        let spaced_json: Value = serde_json::from_str(&spaced_raw).unwrap();
        for (event_key, cli_event) in expected_events {
            let entries = spaced_json["hooks"][event_key].as_array().unwrap();
            let bellhop_entry = entries.last().unwrap();
            let cmd = bellhop_entry["hooks"][0]["command"].as_str().unwrap();
            assert_eq!(
                cmd,
                format!("\"C:/Program Files/Bellhop/bellhop-ai.exe\" hook claude {cli_event}")
            );
            assert!(!cmd.contains('\\'), "unexpected backslash in {cmd}");
        }

        // Codex and Agy hook commands must remain unchanged (preserving Codex trusted_hash).
        let other_opts = InstallHooksOptions {
            repo: Some(repo.path().to_path_buf()),
            harnesses: vec![HookHarness::Codex, HookHarness::Agy],
            scope: HookInstallScope::Project,
            binary_override: Some(PathBuf::from(r"C:\Users\Alice\.cargo\bin\bellhop-ai.exe")),
            dry_run: false,
        };
        install_hooks(&other_opts).unwrap();
        let codex_json: Value = serde_json::from_str(
            &std::fs::read_to_string(repo.path().join(".codex/hooks.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            codex_json["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            r"C:\Users\Alice\.cargo\bin\bellhop-ai.exe hook codex pre-tool-use"
        );
        let agy_json: Value = serde_json::from_str(
            &std::fs::read_to_string(repo.path().join(".agents/hooks.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            agy_json["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            r"C:\Users\Alice\.cargo\bin\bellhop-ai.exe hook agy pre-tool-use"
        );
    }
}
