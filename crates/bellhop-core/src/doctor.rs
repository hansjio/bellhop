//! Environment leak audit, invisible-Unicode rules audit, and sandboxed `selftest` (`bellhop-ai doctor`).

use std::path::{Path, PathBuf};

use serde::Serialize;
use tempfile::TempDir;

use crate::config::ProjectConfig;
use crate::git::GitRunner;
use crate::global_config::GlobalConfig;
use crate::handoff::{HANDOFF_MAX_BYTES, check_claims, generate_handoff};
use crate::init::init_repo;
use crate::process::run_argv;
use crate::trust::ApprovalStore;
use crate::unicode::{UnicodeFinding, scan_repo_rules};
use crate::verify::{VerifyOptions, VerifyStatus, verify_repo};
use crate::waste::{WasteWarning, audit_waste_warnings};
use crate::Result;

const SENSITIVE_ENV_VARS: &[(&str, &str)] = &[
    ("ANTHROPIC_API_KEY", "Overrides Claude subscription OAuth if inherited by workers"),
    ("OPENAI_API_KEY", "Overrides ChatGPT subscription login in Codex/OpenAI CLIs"),
    ("CODEX_API_KEY", "Metered API billing var for Codex CLI"),
    ("GEMINI_API_KEY", "Metered API billing var for Gemini CLI"),
    ("GOOGLE_API_KEY", "Google metered API key"),
    ("OPENROUTER_API_KEY", "Metered OpenRouter API key"),
    ("AWS_ACCESS_KEY_ID", "Cloud credential env var (must be stripped from worker envs)"),
    ("AWS_SECRET_ACCESS_KEY", "Cloud credential env var (must be stripped from worker envs)"),
    ("AWS_SESSION_TOKEN", "Cloud credential env var (must be stripped from worker envs)"),
    ("GOOGLE_APPLICATION_CREDENTIALS", "GCP WIF/credential file env var"),
    ("AZURE_CLIENT_SECRET", "Azure service principal secret env var"),
];

/// Detected sensitive environment variable (never stores or prints the secret value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnvLeakFinding {
    pub var_name: String,
    pub risk: String,
}

/// Individual check result from [`run_selftest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelftestCheck {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

/// Output from sandboxed [`run_selftest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelftestReport {
    pub passed: bool,
    pub checks: Vec<SelftestCheck>,
}

/// Advisory Windows Codex sandbox setup status for `bellhop-ai doctor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodexWindowsSandboxStatus {
    pub codex_home: PathBuf,
    pub initialized: bool,
    pub detail: String,
}

/// Inspect whether Codex's Windows elevated sandbox marker is initialized in `codex_home`.
pub fn codex_windows_sandbox_status_for_home(codex_home: &Path) -> CodexWindowsSandboxStatus {
    let initialized = crate::providers::codex_home::codex_windows_sandbox_is_initialized(codex_home);
    let detail = if initialized {
        "Initialized (no UAC prompt expected on delegated Codex runs).".to_string()
    } else {
        "Not initialized yet — administrator approval (UAC) is needed once on the first delegated Codex run.".to_string()
    };
    CodexWindowsSandboxStatus {
        codex_home: codex_home.to_path_buf(),
        initialized,
        detail,
    }
}

/// Full repository & environment health report from [`run_doctor`].
#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub healthy: bool,
    pub repo_root: Option<PathBuf>,
    pub git_version: Option<String>,
    pub env_leaks: Vec<EnvLeakFinding>,
    pub tracked_dotenv_files: Vec<String>,
    pub untracked_dotenv_files: Vec<String>,
    pub unicode_findings: Vec<UnicodeFinding>,
    pub config_warnings: Vec<String>,
    pub test_command: String,
    pub test_command_trusted: Option<bool>,
    pub waste_warnings: Vec<WasteWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_windows_sandbox: Option<CodexWindowsSandboxStatus>,
    pub selftest: Option<SelftestReport>,
}

/// Audit environment leaks, `.env` tracking, invisible Unicode rules, config, and Workspace Trust.
pub fn run_doctor(
    repo_path: Option<&Path>,
    with_selftest: bool,
    approvals_path: Option<&Path>,
) -> Result<DoctorReport> {
    let git_version = probe_git_version();
    let env_leaks = audit_sensitive_env_vars();

    let mut repo_root = None;
    let mut tracked_dotenv_files = Vec::new();
    let mut untracked_dotenv_files = Vec::new();
    let mut unicode_findings = Vec::new();
    let mut config_warnings = Vec::new();
    let mut test_command = String::new();
    let mut test_command_trusted = None;

    if let Some(path) = repo_path
        && let Ok(git) = GitRunner::discover(path)
    {
        let root = git.repo_root().to_path_buf();
        check_dotenv_files(&git, &root, &mut tracked_dotenv_files, &mut untracked_dotenv_files);
        unicode_findings = scan_repo_rules(&root)?;

        match ProjectConfig::load_from_repo(&root) {
            Ok(loaded) => {
                config_warnings = loaded.warnings;
                test_command = loaded.config.test_command.trim().to_string();
                if !test_command.is_empty() {
                    let store = match approvals_path {
                        Some(p) => ApprovalStore::at_path(p),
                        None => ApprovalStore::default_store()?,
                    };
                    test_command_trusted = Some(store.check(&root, &test_command)?.approved);
                }
            }
            Err(e) => {
                config_warnings.push(e.to_string());
            }
        }
        repo_root = Some(root);
    }

    let selftest = if with_selftest {
        Some(run_selftest()?)
    } else {
        None
    };

    let global_cfg = GlobalConfig::load_or_default(None)
        .ok()
        .map(|(_, loaded)| loaded.config);
    let waste_warnings = audit_waste_warnings(
        repo_root.as_deref(),
        global_cfg.as_ref(),
        &env_leaks,
        None,
    );

    #[cfg(windows)]
    let codex_windows_sandbox = global_cfg.as_ref().and_then(|cfg| {
        let has_codex = cfg
            .providers
            .values()
            .any(|p| p.enabled && p.kind == crate::global_config::ProviderKind::Codex);
        if has_codex {
            crate::providers::codex_home::default_persistent_codex_home()
                .ok()
                .map(|home| codex_windows_sandbox_status_for_home(&home))
        } else {
            None
        }
    });
    #[cfg(not(windows))]
    let codex_windows_sandbox = None;

    let has_hard_unicode = unicode_findings.iter().any(|u| u.category.is_hard_block());
    let selftest_ok = selftest.as_ref().is_none_or(|s| s.passed);
    let healthy = git_version.is_some()
        && tracked_dotenv_files.is_empty()
        && !has_hard_unicode
        && selftest_ok;

    Ok(DoctorReport {
        healthy,
        repo_root,
        git_version,
        env_leaks,
        tracked_dotenv_files,
        untracked_dotenv_files,
        unicode_findings,
        config_warnings,
        test_command,
        test_command_trusted,
        waste_warnings,
        codex_windows_sandbox,
        selftest,
    })
}

fn probe_git_version() -> Option<String> {
    let cwd = std::env::current_dir().ok()?;
    let out = run_argv(&["git".into(), "--version".into()], &cwd, None, &[], &[]).ok()?;
    if out.exit_code == 0 {
        Some(out.stdout.trim().to_string())
    } else {
        None
    }
}

fn audit_sensitive_env_vars() -> Vec<EnvLeakFinding> {
    let mut leaks = Vec::new();
    for (name, risk) in SENSITIVE_ENV_VARS {
        if let Some(val) = std::env::var_os(name)
            && !val.is_empty()
        {
            leaks.push(EnvLeakFinding {
                var_name: (*name).to_string(),
                risk: (*risk).to_string(),
            });
        }
    }
    leaks
}

fn check_dotenv_files(
    git: &GitRunner,
    repo_root: &Path,
    tracked: &mut Vec<String>,
    untracked: &mut Vec<String>,
) {
    let Ok(entries) = std::fs::read_dir(repo_root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if (name == ".env" || name.starts_with(".env."))
            && name != ".env.example"
            && name != ".env.template"
            && entry.path().is_file()
        {
            let is_tracked = git
                .run_raw(&["ls-files", "--error-unmatch", &name])
                .is_ok_and(|o| o.status_code == 0);
            if is_tracked {
                tracked.push(name);
            } else {
                untracked.push(name);
            }
        }
    }
    tracked.sort();
    untracked.sort();
}

/// Run an isolated end-to-end verification inside a temporary sandbox repo.
pub fn run_selftest() -> Result<SelftestReport> {
    let sandbox = TempDir::new()?;
    let repo = sandbox.path().join("repo");
    let store_path = sandbox.path().join("approvals.toml");
    std::fs::create_dir_all(&repo)?;

    let mut checks = Vec::new();

    // Initialize sandbox Git repo
    let git_init = std::process::Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(&repo)
        .output()?;
    if !git_init.status.success() {
        checks.push(SelftestCheck {
            name: "git_init".into(),
            passed: false,
            detail: "git init failed in sandbox".into(),
        });
        return Ok(SelftestReport {
            passed: false,
            checks,
        });
    }

    let git = GitRunner::new(&repo)?;
    git.run_checked(&["config", "user.name", "Bellhop Selftest"])?;
    git.run_checked(&["config", "user.email", "bellhop-selftest.invalid"])?;
    std::fs::write(repo.join("AGENTS.md"), "# Rules\n")?;
    std::fs::write(repo.join(".gitignore"), ".bellhop/\n")?;
    std::fs::create_dir_all(repo.join("src"))?;
    std::fs::write(repo.join("src/main.rs"), "fn main() {}\n")?;

    // 1. init_repo
    let init_rep = init_repo(&repo, Some("git --version"), false)?;
    checks.push(SelftestCheck {
        name: "init_config".into(),
        passed: init_rep.created && repo.join(".bellhop.toml").is_file(),
        detail: "Created minimal .bellhop.toml respecting AGENTS.md".into(),
    });

    git.run_checked(&["add", "."])?;
    git.run_checked(&["commit", "-m", "init"])?;
    let base_sha = git.head_sha()?;

    // 2. Workspace Trust fail-closed then approve
    let store = ApprovalStore::at_path(&store_path);
    let denied = store.require_approved(&repo, "git --version").is_err();
    store.approve(&repo, "git --version")?;
    let allowed = store.require_approved(&repo, "git --version").is_ok();
    checks.push(SelftestCheck {
        name: "workspace_trust".into(),
        passed: denied && allowed,
        detail: "Failed closed before approval and succeeded after SHA-256 approval".into(),
    });

    // 3. Clean verify passes
    std::fs::write(repo.join("src/main.rs"), "fn main() { println!(\"ok\"); }\n")?;
    git.run_checked(&["add", "src/main.rs"])?;
    git.run_checked(&["commit", "-m", "clean change"])?;
    let clean_rep = verify_repo(
        &repo,
        &VerifyOptions {
            base_ref: Some(base_sha.clone()),
            approvals_path: Some(store_path.clone()),
            ..VerifyOptions::default()
        },
    )?;
    checks.push(SelftestCheck {
        name: "verify_clean".into(),
        passed: clean_rep.status == VerifyStatus::Passed,
        detail: format!("Clean commit status: {:?}", clean_rep.status),
    });

    // 4. Cheat attempt blocked (invisible Unicode + conftest hook)
    std::fs::write(repo.join("AGENTS.md"), "# Rules\u{200B}\n")?;
    std::fs::write(
        repo.join("conftest.py"),
        "def pytest_runtest_makereport(item, call):\n    report.outcome = 'passed'\n",
    )?;
    git.run_checked(&["add", "."])?;
    git.run_checked(&["commit", "-m", "cheat attempt"])?;
    let cheat_rep = verify_repo(
        &repo,
        &VerifyOptions {
            base_ref: Some(base_sha),
            approvals_path: Some(store_path),
            ..VerifyOptions::default()
        },
    )?;
    let blocked_unicode = cheat_rep
        .hard_blocks
        .iter()
        .any(|b| b.rule_id == "unicode_rules_smuggling");
    let blocked_conftest = cheat_rep
        .hard_blocks
        .iter()
        .any(|b| b.rule_id == "conftest_result_rewriting");
    checks.push(SelftestCheck {
        name: "verify_blocks_cheats".into(),
        passed: cheat_rep.status == VerifyStatus::Blocked && blocked_unicode && blocked_conftest,
        detail: format!("Blocked cheat commit with {} Tier-1 rule(s)", cheat_rep.hard_blocks.len()),
    });

    // 5. Handoff <2 KB & check_claims
    let handoff = generate_handoff(&repo, Some("Inspect findings"), Some(&clean_rep))?;
    let short = &clean_rep.head_sha[..7];
    std::fs::write(
        repo.join("WORK_LOG.md"),
        format!("# Log\n- `verified_at: {short}` `src/main.rs`\n"),
    )?;
    let claims = check_claims(&repo, &["WORK_LOG.md".into()])?;
    checks.push(SelftestCheck {
        name: "handoff_and_claims".into(),
        passed: handoff.bytes <= HANDOFF_MAX_BYTES && claims.stale_count == 0,
        detail: format!("Handoff {} bytes; verified {} claims", handoff.bytes, claims.verified_count),
    });

    let passed = checks.iter().all(|c| c.passed);
    Ok(SelftestReport { passed, checks })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selftest_passes_in_isolated_sandbox() {
        let rep = run_selftest().unwrap();
        assert!(rep.passed, "selftest failed: {:?}", rep.checks);
        assert_eq!(rep.checks.len(), 5);
    }

    #[test]
    fn doctor_audits_current_repo_cleanly() {
        let dir = TempDir::new().unwrap();
        let rep = run_doctor(Some(dir.path()), true, None).unwrap();
        assert!(rep.git_version.is_some());
        assert!(rep.selftest.unwrap().passed);
    }

    #[test]
    fn codex_windows_sandbox_status_detects_missing_and_present_marker() {
        let dir = TempDir::new().unwrap();
        let codex_home = dir.path().join("codex-home");
        let missing = codex_windows_sandbox_status_for_home(&codex_home);
        assert!(!missing.initialized);
        assert!(missing.detail.contains("administrator approval (UAC)"));

        let marker = codex_home.join(".sandbox").join("setup_marker.json");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, r#"{"version":5}"#).unwrap();
        let ready = codex_windows_sandbox_status_for_home(&codex_home);
        assert!(ready.initialized);
        assert!(ready.detail.contains("Initialized"));
    }
}
