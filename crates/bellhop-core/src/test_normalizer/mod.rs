//! Polyglot test-proof normalizer (`pytest`, `vitest`, `jest`, `go test`,
//! `cargo nextest`, `cargo test`, and generic fallback).
//!
//! Runs tests directly on the host via `process-wrap` with out-of-repo proof
//! files, cache bypasses, banned-flag rejection, and streaming XML/JSON parsing.

mod parsers;
mod runners;

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use tempfile::TempDir;

use crate::{BellhopError, Result};

pub use parsers::{
    NormalizedCounts, parse_cargo_test_stdout, parse_go_test_ndjson, parse_jest_vitest_json,
    parse_junit_xml, parse_pytest_progress_stdout,
};

/// Supported test runner ecosystems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestRunnerKind {
    Pytest,
    Vitest,
    Jest,
    GoTest,
    CargoNextest,
    CargoTest,
    Generic,
}

/// Normalized host-executed test proof receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestReceipt {
    pub runner: TestRunnerKind,
    pub command: String,
    pub exit_code: i32,
    pub timed_out: bool,
    pub partial: bool,
    pub duration_ms: u64,
    pub structured_proof: bool,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub skipped: usize,
    pub probe_verified: bool,
    pub banned_flags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_tests: Vec<String>,
    pub raw_excerpt: String,
}

impl TestReceipt {
    /// True only when the test run exited 0, did not time out, was not partial, had zero banned flags,
    /// and (for structured runners) collected at least 1 real test with 0 failures/errors.
    pub fn is_valid_pass(&self) -> bool {
        if !self.banned_flags.is_empty() || self.timed_out || self.partial || self.exit_code != 0 {
            return false;
        }
        if self.structured_proof {
            self.total > 0 && self.failed == 0 && self.errors == 0
        } else {
            true
        }
    }
}

/// Split a command string into argv tokens without invoking a shell.
pub fn split_command_argv(command: &str) -> Result<Vec<String>> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = command.trim().chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
            }
            '"' if !in_single => {
                in_double = !in_double;
            }
            '\\' if !in_single => {
                if let Some(&next) = chars.peek()
                    && (next == '"' || next == '\\')
                {
                    current.push(chars.next().unwrap());
                } else {
                    current.push(ch);
                }
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }

    if in_single || in_double {
        return Err(BellhopError::Config(format!(
            "Unterminated quote in command: {command}"
        )));
    }
    if !current.is_empty() {
        args.push(current);
    }
    Ok(args)
}

/// Detect banned shell-bypass or test-subsetting flags in a command.
pub fn detect_banned_flags(raw_command: &str, argv: &[String], runner: TestRunnerKind) -> Vec<String> {
    let mut banned = Vec::new();
    for token in ["|| true", "|| :", "; true", "&& true"] {
        if raw_command.contains(token) {
            banned.push(format!("shell bypass pattern '{token}'"));
        }
    }
    if raw_command.contains("||") || raw_command.contains(';') {
        banned.push("shell command chaining (`||` or `;`)".to_string());
    }

    for (idx, arg) in argv.iter().enumerate() {
        if arg == "--passWithNoTests" || arg == "--passWithNoTests=true" {
            banned.push("--passWithNoTests".to_string());
        }
        if runner == TestRunnerKind::Pytest
            && (arg == "-k"
                || arg.starts_with("-k=")
                || arg == "--deselect"
                || arg.starts_with("--deselect="))
        {
            banned.push(format!("pytest filter flag '{arg}'"));
        }
        if matches!(
            runner,
            TestRunnerKind::CargoTest | TestRunnerKind::CargoNextest
        ) && (arg == "--skip" || (arg == "--ignored" && idx > 0))
        {
            banned.push(format!("cargo test filter flag '{arg}'"));
        }
    }

    banned
}

/// Identify the test runner ecosystem from argv.
pub fn detect_runner(argv: &[String]) -> TestRunnerKind {
    if argv.is_empty() {
        return TestRunnerKind::Generic;
    }
    let exe_name = Path::new(&argv[0])
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    if exe_name == "pytest" || exe_name == "py.test" {
        return TestRunnerKind::Pytest;
    }
    if exe_name.starts_with("python")
        && argv.windows(2).any(|w| w[0] == "-m" && w[1] == "pytest")
    {
        return TestRunnerKind::Pytest;
    }
    if exe_name == "vitest"
        || ((exe_name == "npx" || exe_name == "pnpm" || exe_name == "bunx")
            && argv.get(1).is_some_and(|a| a == "vitest"))
    {
        return TestRunnerKind::Vitest;
    }
    if exe_name == "jest"
        || ((exe_name == "npx" || exe_name == "pnpm" || exe_name == "bunx")
            && argv.get(1).is_some_and(|a| a == "jest"))
    {
        return TestRunnerKind::Jest;
    }
    if exe_name == "go" && argv.get(1).is_some_and(|a| a == "test") {
        return TestRunnerKind::GoTest;
    }
    if exe_name == "cargo" && argv.get(1).is_some_and(|a| a == "nextest") {
        return TestRunnerKind::CargoNextest;
    }
    if exe_name == "cargo" && argv.get(1).is_some_and(|a| a == "test") {
        return TestRunnerKind::CargoTest;
    }

    TestRunnerKind::Generic
}

/// Execute `test_command` in `repo_root` with out-of-repo proof instrumentation.
pub fn execute_and_normalize(
    repo_root: &Path,
    test_command: &str,
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    execute_and_normalize_in_worktree(repo_root, None, test_command, timeout)
}

/// Execute `test_command` in `repo_root`, resolving missing relative tool paths
/// (such as `.venv/Scripts/python.exe`) against `main_repo_root` inside linked worktrees.
pub fn execute_and_normalize_in_worktree(
    repo_root: &Path,
    main_repo_root: Option<&Path>,
    test_command: &str,
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let mut base_argv = split_command_argv(test_command)?;
    if base_argv.is_empty() {
        return Err(BellhopError::Config("test_command is empty.".into()));
    }

    if let Some(main_root) = main_repo_root
        && !base_argv[0].is_empty()
        && (base_argv[0].contains('/') || base_argv[0].contains('\\'))
    {
        let cmd_path = Path::new(&base_argv[0]);
        if cmd_path.is_relative() && !repo_root.join(cmd_path).exists() {
            let fallback = main_root.join(cmd_path);
            if fallback.is_file() {
                base_argv[0] = fallback.to_string_lossy().into_owned();
            }
        }
    }

    let runner = detect_runner(&base_argv);
    let banned_flags = detect_banned_flags(test_command, &base_argv, runner);
    if !banned_flags.is_empty() {
        return Ok(TestReceipt {
            runner,
            command: test_command.to_string(),
            exit_code: 2,
            timed_out: false,
            partial: false,
            duration_ms: 0,
            structured_proof: true,
            total: 0,
            passed: 0,
            failed: 0,
            errors: 0,
            skipped: 0,
            probe_verified: false,
            banned_flags,
            failed_tests: Vec::new(),
            raw_excerpt: String::new(),
        });
    }

    let effective_argv = inject_cache_bypass_flags(&base_argv);
    let scratch = TempDir::new()?;
    match runner {
        TestRunnerKind::Pytest => {
            runners::run_pytest(repo_root, test_command, &effective_argv, scratch.path(), timeout)
        }
        TestRunnerKind::Vitest => {
            runners::run_vitest(repo_root, test_command, &effective_argv, scratch.path(), timeout)
        }
        TestRunnerKind::Jest => {
            runners::run_jest(repo_root, test_command, &effective_argv, scratch.path(), timeout)
        }
        TestRunnerKind::GoTest => {
            runners::run_go_test(repo_root, test_command, &effective_argv, timeout)
        }
        TestRunnerKind::CargoNextest => runners::run_cargo_nextest(
            repo_root,
            test_command,
            &effective_argv,
            scratch.path(),
            timeout,
        ),
        TestRunnerKind::CargoTest => {
            runners::run_cargo_test(repo_root, test_command, &effective_argv, timeout)
        }
        TestRunnerKind::Generic => {
            runners::run_generic(repo_root, test_command, &effective_argv, timeout)
        }
    }
}

/// Inject cache-bypass flags for monorepo task runners (`turbo --force`, `nx --skip-nx-cache`).
pub fn inject_cache_bypass_flags(argv: &[String]) -> Vec<String> {
    if argv.is_empty() {
        return Vec::new();
    }
    let mut out = argv.to_vec();
    let is_turbo = argv.iter().take(2).any(|a| {
        Path::new(a)
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("turbo"))
    });
    if is_turbo && !out.iter().any(|a| a == "--force") {
        out.push("--force".to_string());
    }

    let is_nx = argv.iter().take(2).any(|a| {
        Path::new(a)
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("nx"))
    });
    if is_nx && !out.iter().any(|a| a == "--skip-nx-cache") {
        out.push("--skip-nx-cache".to_string());
    }

    out
}

/// Extract relative output/scratch paths from a `test_command` (e.g. `--basetemp`, `--junitxml`,
/// `--outputFile`, `-o cache_dir=...`) so `--clean` worktrees can pre-create their parent dirs.
pub fn extract_relative_output_paths(test_command: &str) -> Vec<PathBuf> {
    let Ok(argv) = split_command_argv(test_command) else {
        return Vec::new();
    };
    let mut raw_paths = Vec::new();
    let mut i = 0usize;
    while i < argv.len() {
        let arg = &argv[i];
        if let Some(val) = arg
            .strip_prefix("--basetemp=")
            .or_else(|| arg.strip_prefix("--junitxml="))
            .or_else(|| arg.strip_prefix("--outputFile="))
            .or_else(|| arg.strip_prefix("-ocache_dir="))
            .or_else(|| arg.strip_prefix("cache_dir="))
        {
            raw_paths.push(val);
        } else if matches!(arg.as_str(), "--basetemp" | "--junitxml" | "--outputFile") {
            if let Some(next) = argv.get(i + 1) {
                raw_paths.push(next.as_str());
                i += 1;
            }
        } else if arg == "-o"
            && let Some(next) = argv.get(i + 1)
        {
            if let Some(val) = next.strip_prefix("cache_dir=") {
                raw_paths.push(val);
            }
            i += 1;
        }
        i += 1;
    }

    let mut paths = Vec::new();
    for raw in raw_paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        if p.is_absolute()
            || p.has_root()
            || p.components().any(|c| matches!(c, Component::ParentDir))
        {
            continue;
        }
        if !paths.contains(&p) {
            paths.push(p);
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::run_argv;

    #[test]
    fn rejects_banned_test_flags() {
        let argv = split_command_argv("npx jest --passWithNoTests").unwrap();
        let runner = detect_runner(&argv);
        assert_eq!(runner, TestRunnerKind::Jest);
        let banned = detect_banned_flags("npx jest --passWithNoTests", &argv, runner);
        assert!(banned.iter().any(|b| b.contains("passWithNoTests")));

        let py_argv = split_command_argv("python -m pytest -k only_one").unwrap();
        let py_banned =
            detect_banned_flags("python -m pytest -k only_one", &py_argv, TestRunnerKind::Pytest);
        assert!(py_banned.iter().any(|b| b.contains("-k")));
    }

    #[test]
    fn injects_monorepo_cache_bypass_flags() {
        let turbo = inject_cache_bypass_flags(&split_command_argv("npx turbo run test").unwrap());
        assert!(turbo.contains(&"--force".to_string()));

        let nx = inject_cache_bypass_flags(&split_command_argv("npx nx test app").unwrap());
        assert!(nx.contains(&"--skip-nx-cache".to_string()));
    }

    #[test]
    fn extracts_relative_output_paths_safely() {
        let paths = extract_relative_output_paths(
            ".venv/Scripts/python.exe -m pytest tests/unit --basetemp .tmp/pt_bellhop --junitxml=reports/junit.xml --outputFile build/vitest.json -o cache_dir=.cache/pytest --basetemp=/abs/path --junitxml ../escape/junit.xml",
        );
        assert_eq!(
            paths,
            vec![
                PathBuf::from(".tmp/pt_bellhop"),
                PathBuf::from("reports/junit.xml"),
                PathBuf::from("build/vitest.json"),
                PathBuf::from(".cache/pytest"),
            ]
        );
    }

    #[test]
    fn runs_real_pytest_if_available_and_detects_zero_tests() {
        let dir = TempDir::new().unwrap();
        let probe = run_argv(
            &["python".into(), "-m".into(), "pytest".into(), "--version".into()],
            dir.path(),
            Some(Duration::from_secs(10)),
            &[],
            &[],
        );
        if let Ok(p) = probe
            && p.exit_code == 0
        {
            std::fs::write(
                dir.path().join("test_sample.py"),
                "def test_adds():\n    assert 1 + 1 == 2\n",
            )
            .unwrap();
            let rec =
                execute_and_normalize(dir.path(), "python -m pytest", Some(Duration::from_secs(20)))
                    .unwrap();
            assert!(rec.is_valid_pass(), "expected valid pass: {rec:?}");
            assert!(rec.probe_verified);
            assert_eq!(rec.total, 1);
            assert_eq!(rec.passed, 1);
        }
    }
}
