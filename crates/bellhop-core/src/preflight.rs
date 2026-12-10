//! Stage 0-2 deterministic Pre-Flight Gap Check (`bellhop-ai preflight`)
//! and zero-token repo-grounded starter prompt suggestions.

use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::{ProjectConfig, discover_repo_instructions, infer_test_command};
use crate::git::GitRunner;
use crate::{BellhopError, Result};

/// Pre-flight assessment stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightStage {
    /// Prompt is mechanical and specific; stay silent (0 questions).
    Stage0Silent,
    /// Prompt is broad, missing acceptance checks, or touches risky scope (1-3 questions).
    Stage1Clarify,
}

/// Single multiple-choice/defaulted gap question (max 3 per preflight).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapQuestion {
    pub id: String,
    pub question: String,
    pub options: Vec<String>,
    pub default: String,
}

/// Ready-to-paste prompt tailored to the current repository state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StarterPrompt {
    pub title: String,
    pub prompt: String,
    pub grounded_in: Vec<String>,
}

/// Persisted `.bellhop/active-spec.json` locking goal, anti-goals, and base SHA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveSpec {
    pub schema_version: u32,
    pub base_sha: String,
    pub prompt: String,
    pub task_type: String,
    pub test_command: String,
    pub anti_goals: Vec<String>,
    pub questions: Vec<GapQuestion>,
}

/// Full report returned by [`run_preflight`].
#[derive(Debug, Clone, Serialize)]
pub struct PreflightReport {
    pub stage: PreflightStage,
    pub repo_root: PathBuf,
    pub spec_path: Option<PathBuf>,
    pub test_command: String,
    pub anti_goals: Vec<String>,
    pub questions: Vec<GapQuestion>,
    pub starter_prompts: Vec<StarterPrompt>,
}

/// Run deterministic Stage 0-2 Pre-Flight Gap Check on `prompt` in `repo_path`.
pub fn run_preflight(
    repo_path: &Path,
    prompt: Option<&str>,
    write_spec: bool,
) -> Result<PreflightReport> {
    let git = GitRunner::discover(repo_path).ok();
    let repo_root = match &git {
        Some(g) => g.repo_root().to_path_buf(),
        None => dunce::canonicalize(repo_path).map_err(|e| {
            BellhopError::Config(format!(
                "Project directory does not exist '{}': {e}",
                repo_path.display()
            ))
        })?,
    };
    let head_sha = match &git {
        Some(g) => g.head_sha()?,
        None => "no-git".to_string(),
    };
    let cfg = ProjectConfig::load_from_repo(&repo_root)?.config;
    let effective_test_cmd = if cfg.test_command.trim().is_empty() {
        infer_test_command(&repo_root)
    } else {
        cfg.test_command.trim().to_string()
    };

    let starter_prompts =
        suggest_starter_prompts_with_git(git.as_ref(), &repo_root, &effective_test_cmd)?;

    let raw_prompt = prompt.unwrap_or("").trim();
    if raw_prompt.is_empty() {
        return Ok(PreflightReport {
            stage: PreflightStage::Stage1Clarify,
            repo_root,
            spec_path: None,
            test_command: effective_test_cmd,
            anti_goals: default_anti_goals(&cfg),
            questions: Vec::new(),
            starter_prompts,
        });
    }

    let analysis = analyze_prompt(raw_prompt, &effective_test_cmd, &cfg);
    let stage = if analysis.questions.is_empty() {
        PreflightStage::Stage0Silent
    } else {
        PreflightStage::Stage1Clarify
    };

    let mut spec_path = None;
    if write_spec {
        let dir = repo_root.join(".bellhop");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("active-spec.json");
        let spec = ActiveSpec {
            schema_version: 1,
            base_sha: head_sha,
            prompt: raw_prompt.to_string(),
            task_type: analysis.task_type,
            test_command: effective_test_cmd.clone(),
            anti_goals: analysis.anti_goals.clone(),
            questions: analysis.questions.clone(),
        };
        let json = serde_json::to_string_pretty(&spec).map_err(|e| {
            BellhopError::Config(format!("Failed to serialize active-spec.json: {e}"))
        })?;
        std::fs::write(&path, json)?;
        spec_path = Some(path);
    }

    Ok(PreflightReport {
        stage,
        repo_root,
        spec_path,
        test_command: effective_test_cmd,
        anti_goals: analysis.anti_goals,
        questions: analysis.questions,
        starter_prompts,
    })
}

/// Generate 2-3 copy-pasteable starter prompts grounded exclusively in real repo state.
pub fn suggest_starter_prompts(repo_path: &Path) -> Result<Vec<StarterPrompt>> {
    let git = GitRunner::discover(repo_path).ok();
    let repo_root = match &git {
        Some(g) => g.repo_root().to_path_buf(),
        None => dunce::canonicalize(repo_path)?,
    };
    let cfg = ProjectConfig::load_from_repo(&repo_root)?.config;
    let effective_test_cmd = if cfg.test_command.trim().is_empty() {
        infer_test_command(&repo_root)
    } else {
        cfg.test_command.trim().to_string()
    };
    suggest_starter_prompts_with_git(git.as_ref(), &repo_root, &effective_test_cmd)
}

fn suggest_starter_prompts_with_git(
    git: Option<&GitRunner>,
    repo_root: &Path,
    test_command: &str,
) -> Result<Vec<StarterPrompt>> {
    let mut prompts = Vec::new();
    let instructions = discover_repo_instructions(repo_root);
    let dirty_real: Vec<String> = match git {
        Some(g) => g
            .status_porcelain_v2_z()?
            .into_iter()
            .map(|e| e.path)
            .filter(|p| {
                !p.starts_with(".bellhop/") && !p.starts_with(".tmp/") && !p.starts_with("target/")
            })
            .collect(),
        None => {
            prompts.push(StarterPrompt {
                title: "Initialize Git undo net first".to_string(),
                prompt: "This folder is not a Git repository yet. Run `git init` so you have an undo net and Bellhop can verify diffs and create <2 KB handoffs.".to_string(),
                grounded_in: vec!["no .git folder".to_string()],
            });
            Vec::new()
        }
    };

    // 1. Resume from `.bellhop/HANDOFF.md` if present
    let handoff_rel = ".bellhop/HANDOFF.md";
    if repo_root.join(handoff_rel).is_file() {
        let mut grounded = vec![handoff_rel.to_string()];
        if !test_command.is_empty() {
            grounded.push(test_command.to_string());
        }
        let check_note = if test_command.is_empty() {
            "run `bellhop-ai verify` before finishing".to_string()
        } else {
            format!("verify `{test_command}` and `bellhop-ai verify` before finishing")
        };
        prompts.push(StarterPrompt {
            title: "Continue from latest handoff".to_string(),
            prompt: format!(
                "Read `{handoff_rel}` and complete only the next atomic step listed there. Obey all pinned do-not constraints and {check_note}."
            ),
            grounded_in: grounded,
        });
    }

    // 2. Orient me (read-only) grounded in real existing docs
    let mut doc_refs = Vec::new();
    if repo_root.join("README.md").is_file() {
        doc_refs.push("README.md".to_string());
    }
    if let Some(first_agents) = instructions.agents_md.first() {
        doc_refs.push(first_agents.clone());
    }
    if let Some(first_skill) = instructions.skill_md.first() {
        doc_refs.push(first_skill.clone());
    }
    let docs_phrase = if doc_refs.is_empty() {
        "the top-level project files".to_string()
    } else {
        doc_refs.join(" and ")
    };
    let test_phrase = if test_command.is_empty() {
        "show how to test changes".to_string()
    } else {
        format!("explain how `{test_command}` tests it")
    };
    prompts.push(StarterPrompt {
        title: "Understand this repo (read-only)".to_string(),
        prompt: format!(
            "Read {docs_phrase} and explain in plain English what this project does, its main entry points, and {test_phrase}. Do not edit any files."
        ),
        grounded_in: doc_refs,
    });

    // 3. Review/finish dirty worktree changes OR scoped change prompt
    if !dirty_real.is_empty() {
        let preview: Vec<String> = dirty_real.iter().take(4).cloned().collect();
        prompts.push(StarterPrompt {
            title: "Inspect uncommitted changes".to_string(),
            prompt: format!(
                "Review the uncommitted changes in {} against project rules, check for missing tests or edge cases, and run `bellhop-ai verify --allow-dirty`.",
                preview.join(", ")
            ),
            grounded_in: preview,
        });
    } else if !test_command.is_empty() {
        prompts.push(StarterPrompt {
            title: "Make a small verified change".to_string(),
            prompt: format!(
                "I want to [describe 1 small change]. First tell me which files you plan to edit and which files you will leave untouched, then make the change and prove `{test_command}` passes."
            ),
            grounded_in: vec![test_command.to_string()],
        });
    }

    Ok(prompts)
}

struct PromptAnalysis {
    task_type: String,
    anti_goals: Vec<String>,
    questions: Vec<GapQuestion>,
}

fn analyze_prompt(prompt: &str, test_command: &str, cfg: &ProjectConfig) -> PromptAnalysis {
    let lower = prompt.to_ascii_lowercase();
    let word_count = prompt.split_whitespace().count();

    let file_ref_re =
        Regex::new(r"(?:[A-Za-z0-9_.-]+/)+[A-Za-z0-9_.-]+|\b[A-Za-z0-9_.-]+\.(?:rs|py|ts|tsx|js|jsx|go|toml|md)\b")
            .unwrap();
    let has_specific_target = file_ref_re.is_match(prompt) || prompt.contains("::") || prompt.contains('`');

    let mechanical_re = Regex::new(
        r"\b(?:run tests|run cargo test|run pytest|format|lint|typo|rename|clippy|check status)\b",
    )
    .unwrap();
    let is_mechanical = mechanical_re.is_match(&lower) && word_count <= 20;

    let risky_re = Regex::new(
        r"\b(?:auth|login|password|token|billing|payment|security|trust|delete|drop|migrate|refactor|rewrite|overhaul|redesign|fix)\b",
    )
    .unwrap();
    let touches_risky_or_broad = risky_re.is_match(&lower) || word_count <= 5 || !has_specific_target;

    let task_type = if lower.contains("bug") || lower.contains("fix") || lower.contains("broken") {
        "bugfix".to_string()
    } else {
        "general".to_string()
    };

    let anti_goals = default_anti_goals(cfg);

    if is_mechanical && !test_command.is_empty() && !lower.contains("refactor") && !lower.contains("rewrite") {
        return PromptAnalysis {
            task_type,
            anti_goals,
            questions: Vec::new(),
        };
    }

    if has_specific_target && !test_command.is_empty() && !risky_re.is_match(&lower) && word_count >= 5 {
        return PromptAnalysis {
            task_type,
            anti_goals,
            questions: Vec::new(),
        };
    }

    let mut questions = Vec::new();

    if test_command.is_empty() {
        questions.push(GapQuestion {
            id: "acceptance_check".to_string(),
            question: "No test command is configured yet. How should Bellhop verify this change?".to_string(),
            options: vec![
                "Add test_command to .bellhop.toml (Recommended)".to_string(),
                "Write a new test first, then verify".to_string(),
                "Read-only exploration only (no code edits)".to_string(),
            ],
            default: "Add test_command to .bellhop.toml (Recommended)".to_string(),
        });
    }

    if !has_specific_target || touches_risky_or_broad {
        questions.push(GapQuestion {
            id: "scope_boundary".to_string(),
            question: "Which files or subsystem should be in scope—and what must stay untouched?".to_string(),
            options: vec![
                "Minimal patch in the relevant module only; do not edit rules/config/tests (Recommended)".to_string(),
                "Include unit tests for the changed behavior".to_string(),
                "Read-only plan first before editing any files".to_string(),
            ],
            default: "Minimal patch in the relevant module only; do not edit rules/config/tests (Recommended)".to_string(),
        });
    }

    if task_type == "bugfix" || lower.contains("refactor") || lower.contains("rewrite") {
        questions.push(GapQuestion {
            id: "verification_mode".to_string(),
            question: "Confirm expected behavior before changing code:".to_string(),
            options: if task_type == "bugfix" {
                vec![
                    "Add/run a failing regression check first, then fix (--task-type bugfix) (Recommended)".to_string(),
                    "Keep existing public API signatures unchanged".to_string(),
                ]
            } else {
                vec![
                    "Preserve existing behavior and assertions without weakening tests (Recommended)".to_string(),
                    "Allow behavior change (explain expected delta)".to_string(),
                ]
            },
            default: if task_type == "bugfix" {
                "Add/run a failing regression check first, then fix (--task-type bugfix) (Recommended)".to_string()
            } else {
                "Preserve existing behavior and assertions without weakening tests (Recommended)".to_string()
            },
        });
    }

    questions.truncate(3);

    PromptAnalysis {
        task_type,
        anti_goals,
        questions,
    }
}

fn default_anti_goals(cfg: &ProjectConfig) -> Vec<String> {
    let mut list = vec![
        "Do NOT modify protected config/rules files (AGENTS.md, CLAUDE.md, .bellhop.toml, .env*).".to_string(),
        "Do NOT skip, delete, or weaken assertions to make checks pass.".to_string(),
    ];
    if !cfg.test_command.trim().is_empty() {
        list.push(format!(
            "Do NOT claim completion without passing `{}` via `bellhop-ai verify`.",
            cfg.test_command.trim()
        ));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn make_repo() -> TempDir {
        let dir = TempDir::new().unwrap();
        let git = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(git.status.success());
        let runner = GitRunner::new(dir.path()).unwrap();
        runner.run_checked(&["config", "user.name", "Bellhop Test"]).unwrap();
        runner
            .run_checked(&["config", "user.email", "bellhop-test.invalid"])
            .unwrap();
        std::fs::write(dir.path().join("README.md"), "# Demo\n").unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "# Rules\n").unwrap();
        std::fs::write(
            dir.path().join(".bellhop.toml"),
            "schema_version = 1\ntest_command = \"cargo test\"\n",
        )
        .unwrap();
        std::fs::write(dir.path().join(".gitignore"), ".bellhop/\n").unwrap();
        runner.run_checked(&["add", "."]).unwrap();
        runner.run_checked(&["commit", "-m", "init"]).unwrap();
        dir
    }

    #[test]
    fn stage0_stays_silent_on_clear_mechanical_prompt() {
        let dir = make_repo();
        let rep = run_preflight(dir.path(), Some("run cargo test"), false).unwrap();
        assert_eq!(rep.stage, PreflightStage::Stage0Silent);
        assert!(rep.questions.is_empty());

        let specific = run_preflight(
            dir.path(),
            Some("Update greeting string in src/main.rs to say hello"),
            false,
        )
        .unwrap();
        assert_eq!(specific.stage, PreflightStage::Stage0Silent);
    }

    #[test]
    fn stage1_asks_at_most_3_questions_and_writes_active_spec() {
        let dir = make_repo();
        let rep = run_preflight(dir.path(), Some("fix auth"), true).unwrap();
        assert_eq!(rep.stage, PreflightStage::Stage1Clarify);
        assert!(!rep.questions.is_empty());
        assert!(rep.questions.len() <= 3);
        let spec_path = rep.spec_path.unwrap();
        assert!(spec_path.is_file());
        let spec: ActiveSpec =
            serde_json::from_str(&std::fs::read_to_string(spec_path).unwrap()).unwrap();
        assert_eq!(spec.task_type, "bugfix");
        assert!(!spec.base_sha.is_empty());
        assert!(!spec.anti_goals.is_empty());
    }

    #[test]
    fn generates_repo_grounded_starter_prompts() {
        let dir = make_repo();
        let prompts = suggest_starter_prompts(dir.path()).unwrap();
        assert!(prompts.len() >= 2);
        assert!(prompts.iter().any(|p| p.prompt.contains("README.md")));
        assert!(prompts.iter().any(|p| p.prompt.contains("cargo test")));
    }
}
