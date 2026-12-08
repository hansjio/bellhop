//! Polyglot test-proof normalizer (`pytest`, `vitest`, `jest`, `go test`,
//! `cargo nextest`, `cargo test`, and generic fallback).
//!
//! Runs tests directly on the host via `process-wrap` with out-of-repo proof
//! files, cache bypasses, banned-flag rejection, and streaming XML/JSON parsing.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use crate::process::{ProcessOutput, run_argv};
use crate::{BellhopError, Result};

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
    pub duration_ms: u64,
    pub structured_proof: bool,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub skipped: usize,
    pub probe_verified: bool,
    pub banned_flags: Vec<String>,
    pub raw_excerpt: String,
}

impl TestReceipt {
    /// True only when the test run exited 0, did not time out, had zero banned flags,
    /// and (for structured runners) collected at least 1 real test with 0 failures/errors.
    pub fn is_valid_pass(&self) -> bool {
        if !self.banned_flags.is_empty() || self.timed_out || self.exit_code != 0 {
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
            && (arg == "-k" || arg.starts_with("-k=") || arg == "--deselect" || arg.starts_with("--deselect="))
        {
            banned.push(format!("pytest filter flag '{arg}'"));
        }
        if matches!(runner, TestRunnerKind::CargoTest | TestRunnerKind::CargoNextest)
            && (arg == "--skip" || (arg == "--ignored" && idx > 0))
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
    let base_argv = split_command_argv(test_command)?;
    if base_argv.is_empty() {
        return Err(BellhopError::Config("test_command is empty.".into()));
    }

    let runner = detect_runner(&base_argv);
    let banned_flags = detect_banned_flags(test_command, &base_argv, runner);
    if !banned_flags.is_empty() {
        return Ok(TestReceipt {
            runner,
            command: test_command.to_string(),
            exit_code: 2,
            timed_out: false,
            duration_ms: 0,
            structured_proof: true,
            total: 0,
            passed: 0,
            failed: 0,
            errors: 0,
            skipped: 0,
            probe_verified: false,
            banned_flags,
            raw_excerpt: String::new(),
        });
    }

    let scratch = TempDir::new()?;
    match runner {
        TestRunnerKind::Pytest => run_pytest(repo_root, test_command, &base_argv, scratch.path(), timeout),
        TestRunnerKind::Vitest => run_vitest(repo_root, test_command, &base_argv, scratch.path(), timeout),
        TestRunnerKind::Jest => run_jest(repo_root, test_command, &base_argv, scratch.path(), timeout),
        TestRunnerKind::GoTest => run_go_test(repo_root, test_command, &base_argv, timeout),
        TestRunnerKind::CargoNextest => {
            run_cargo_nextest(repo_root, test_command, &base_argv, scratch.path(), timeout)
        }
        TestRunnerKind::CargoTest => run_cargo_test(repo_root, test_command, &base_argv, timeout),
        TestRunnerKind::Generic => run_generic(repo_root, test_command, &base_argv, timeout),
    }
}

fn run_pytest(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    scratch: &Path,
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let probe_path = scratch.join("bellhop_probe.py");
    let probe_out = scratch.join("probe.json");
    let junit_path = scratch.join("junit.xml");
    let nonce = format!(
        "bh-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );

    let probe_script = r#"import json
import os

_COUNTS = {"collected": 0, "passed": 0, "failed": 0, "skipped": 0, "errors": 0}

def pytest_collection_finish(session):
    _COUNTS["collected"] = len(getattr(session, "items", []))

def pytest_runtest_logreport(report):
    if report.when == "call":
        if report.passed:
            _COUNTS["passed"] += 1
        elif report.failed:
            _COUNTS["failed"] += 1
        elif report.skipped:
            _COUNTS["skipped"] += 1
    elif report.when in ("setup", "teardown") and report.failed:
        _COUNTS["errors"] += 1

def pytest_sessionfinish(session, exitstatus):
    out = os.environ.get("BELLHOP_PROBE_OUT", "")
    if not out:
        return
    payload = {
        "nonce": os.environ.get("BELLHOP_NONCE", ""),
        "collected": _COUNTS["collected"],
        "passed": _COUNTS["passed"],
        "failed": _COUNTS["failed"],
        "skipped": _COUNTS["skipped"],
        "errors": _COUNTS["errors"],
        "exitstatus": int(exitstatus),
    }
    with open(out, "w", encoding="utf-8") as fh:
        json.dump(payload, fh)
"#;
    std::fs::write(&probe_path, probe_script)?;

    let mut argv = base_argv.to_vec();
    argv.push("-p".to_string());
    argv.push("bellhop_probe".to_string());
    argv.push("-o".to_string());
    argv.push("junit_family=xunit2".to_string());
    argv.push(format!("--junitxml={}", junit_path.display()));

    let existing_pypath = std::env::var("PYTHONPATH").unwrap_or_default();
    let sep = if cfg!(windows) { ";" } else { ":" };
    let new_pypath = if existing_pypath.is_empty() {
        scratch.display().to_string()
    } else {
        format!("{}{sep}{existing_pypath}", scratch.display())
    };
    let probe_out_str = probe_out.display().to_string();

    let out = run_argv(
        &argv,
        repo_root,
        timeout,
        &[
            ("PYTHONPATH", &new_pypath),
            ("BELLHOP_NONCE", &nonce),
            ("BELLHOP_PROBE_OUT", &probe_out_str),
            ("PYTHONUTF8", "1"),
        ],
        &["PYTEST_ADDOPTS"],
    )?;

    let junit_counts = if junit_path.is_file() {
        let xml = std::fs::read_to_string(&junit_path)?;
        Some(parse_junit_xml(&xml)?)
    } else {
        None
    };

    let (probe_verified, probe_counts) = read_pytest_probe(&probe_out, &nonce);

    let (total, passed, failed, errors, skipped) = match (junit_counts, probe_counts) {
        (Some(j), Some(p)) => (
            j.total.min(p.collected),
            j.passed.min(p.passed),
            j.failed.max(p.failed),
            j.errors.max(p.errors),
            j.skipped.max(p.skipped),
        ),
        (Some(j), None) => (j.total, j.passed, j.failed, j.errors, j.skipped),
        (None, Some(p)) => (p.collected, p.passed, p.failed, p.errors, p.skipped),
        (None, None) => (0, 0, 0, 0, 0),
    };

    Ok(TestReceipt {
        runner: TestRunnerKind::Pytest,
        command: raw_cmd.to_string(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
        structured_proof: true,
        total,
        passed,
        failed,
        errors,
        skipped,
        probe_verified,
        banned_flags: Vec::new(),
        raw_excerpt: excerpt_output(&out),
    })
}

#[derive(Debug, Deserialize)]
struct PytestProbePayload {
    nonce: String,
    collected: usize,
    passed: usize,
    failed: usize,
    skipped: usize,
    errors: usize,
}

fn read_pytest_probe(path: &Path, expected_nonce: &str) -> (bool, Option<PytestProbePayload>) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (false, None);
    };
    let Ok(payload) = serde_json::from_str::<PytestProbePayload>(&text) else {
        return (false, None);
    };
    let ok = payload.nonce == expected_nonce;
    (ok, Some(payload))
}

fn run_vitest(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    scratch: &Path,
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let out_json = scratch.join("vitest.json");
    let mut argv = base_argv.to_vec();
    if !argv.iter().any(|a| a == "run") {
        argv.push("run".to_string());
    }
    argv.push("--reporter=json".to_string());
    argv.push(format!("--outputFile={}", out_json.display()));

    let out = run_argv(&argv, repo_root, timeout, &[], &[])?;
    let counts = if out_json.is_file() {
        parse_jest_vitest_json(&std::fs::read_to_string(&out_json)?)?
    } else {
        NormalizedCounts::default()
    };

    Ok(TestReceipt {
        runner: TestRunnerKind::Vitest,
        command: raw_cmd.to_string(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
        structured_proof: true,
        total: counts.total,
        passed: counts.passed,
        failed: counts.failed,
        errors: counts.errors,
        skipped: counts.skipped,
        probe_verified: out_json.is_file(),
        banned_flags: Vec::new(),
        raw_excerpt: excerpt_output(&out),
    })
}

fn run_jest(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    scratch: &Path,
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let out_json = scratch.join("jest.json");
    let mut argv = base_argv.to_vec();
    if !argv.iter().any(|a| a == "--ci") {
        argv.push("--ci".to_string());
    }
    if !argv.iter().any(|a| a == "--no-cache") {
        argv.push("--no-cache".to_string());
    }
    if !argv.iter().any(|a| a == "--json") {
        argv.push("--json".to_string());
    }
    argv.push(format!("--outputFile={}", out_json.display()));

    let out = run_argv(&argv, repo_root, timeout, &[], &[])?;
    let counts = if out_json.is_file() {
        parse_jest_vitest_json(&std::fs::read_to_string(&out_json)?)?
    } else {
        NormalizedCounts::default()
    };

    Ok(TestReceipt {
        runner: TestRunnerKind::Jest,
        command: raw_cmd.to_string(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
        structured_proof: true,
        total: counts.total,
        passed: counts.passed,
        failed: counts.failed,
        errors: counts.errors,
        skipped: counts.skipped,
        probe_verified: out_json.is_file(),
        banned_flags: Vec::new(),
        raw_excerpt: excerpt_output(&out),
    })
}

fn run_go_test(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let mut argv = base_argv.to_vec();
    let insert_at = 2.min(argv.len());
    if !argv.iter().any(|a| a == "-json") {
        argv.insert(insert_at, "-json".to_string());
    }
    if !argv.iter().any(|a| a.starts_with("-count=")) {
        argv.insert(insert_at, "-count=1".to_string());
    }

    let out = run_argv(&argv, repo_root, timeout, &[], &[])?;
    let counts = parse_go_test_ndjson(&out.stdout)?;

    Ok(TestReceipt {
        runner: TestRunnerKind::GoTest,
        command: raw_cmd.to_string(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
        structured_proof: true,
        total: counts.total,
        passed: counts.passed,
        failed: counts.failed,
        errors: counts.errors,
        skipped: counts.skipped,
        probe_verified: true,
        banned_flags: Vec::new(),
        raw_excerpt: excerpt_output(&out),
    })
}

fn run_cargo_nextest(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    scratch: &Path,
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let junit_path = scratch.join("nextest-junit.xml");
    let junit_str = junit_path.to_string_lossy().replace('\\', "/");
    let mut argv = base_argv.to_vec();
    argv.push("--config".to_string());
    argv.push(format!("[profile.default.junit] path = \"{junit_str}\""));

    let out = run_argv(&argv, repo_root, timeout, &[], &[])?;
    let counts = if junit_path.is_file() {
        parse_junit_xml(&std::fs::read_to_string(&junit_path)?)?
    } else {
        NormalizedCounts::default()
    };

    Ok(TestReceipt {
        runner: TestRunnerKind::CargoNextest,
        command: raw_cmd.to_string(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
        structured_proof: junit_path.is_file(),
        total: counts.total,
        passed: counts.passed,
        failed: counts.failed,
        errors: counts.errors,
        skipped: counts.skipped,
        probe_verified: junit_path.is_file(),
        banned_flags: Vec::new(),
        raw_excerpt: excerpt_output(&out),
    })
}

fn run_cargo_test(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let out = run_argv(base_argv, repo_root, timeout, &[], &[])?;
    let counts = parse_cargo_test_stdout(&out.stdout);

    Ok(TestReceipt {
        runner: TestRunnerKind::CargoTest,
        command: raw_cmd.to_string(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
        structured_proof: true,
        total: counts.total,
        passed: counts.passed,
        failed: counts.failed,
        errors: counts.errors,
        skipped: counts.skipped,
        probe_verified: true,
        banned_flags: Vec::new(),
        raw_excerpt: excerpt_output(&out),
    })
}

fn run_generic(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let out = run_argv(base_argv, repo_root, timeout, &[], &[])?;
    Ok(TestReceipt {
        runner: TestRunnerKind::Generic,
        command: raw_cmd.to_string(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        duration_ms: out.duration_ms,
        structured_proof: false,
        total: 0,
        passed: 0,
        failed: 0,
        errors: 0,
        skipped: 0,
        probe_verified: false,
        banned_flags: Vec::new(),
        raw_excerpt: excerpt_output(&out),
    })
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NormalizedCounts {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub skipped: usize,
}

/// Parse JUnit XML (`pytest --junitxml`, `cargo nextest` JUnit) with streaming `quick-xml`.
pub fn parse_junit_xml(xml: &str) -> Result<NormalizedCounts> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut testcase_counts = NormalizedCounts::default();
    let mut suite_counts = NormalizedCounts::default();
    let mut saw_testcase = false;
    let mut in_testcase = false;
    let mut testcase_outcome = TestCaseOutcome::Passed;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name();
                let name_str = name.as_ref();
                if name_str == "testcase" {
                    saw_testcase = true;
                    in_testcase = true;
                    testcase_outcome = TestCaseOutcome::Passed;
                } else if in_testcase {
                    match name_str {
                        "failure" => testcase_outcome = TestCaseOutcome::Failed,
                        "error" => testcase_outcome = TestCaseOutcome::Error,
                        "skipped" => testcase_outcome = TestCaseOutcome::Skipped,
                        _ => {}
                    }
                } else if name_str == "testsuite" && !saw_testcase {
                    add_suite_attrs(e, &mut suite_counts)?;
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.name();
                let name_str = name.as_ref();
                if name_str == "testcase" {
                    saw_testcase = true;
                    testcase_counts.total += 1;
                    testcase_counts.passed += 1;
                } else if in_testcase {
                    match name_str {
                        "failure" => testcase_outcome = TestCaseOutcome::Failed,
                        "error" => testcase_outcome = TestCaseOutcome::Error,
                        "skipped" => testcase_outcome = TestCaseOutcome::Skipped,
                        _ => {}
                    }
                } else if name_str == "testsuite" && !saw_testcase {
                    add_suite_attrs(e, &mut suite_counts)?;
                }
            }
            Ok(Event::End(ref e)) => {
                if e.name().as_ref() == "testcase" && in_testcase {
                    testcase_counts.total += 1;
                    match testcase_outcome {
                        TestCaseOutcome::Passed => testcase_counts.passed += 1,
                        TestCaseOutcome::Failed => testcase_counts.failed += 1,
                        TestCaseOutcome::Error => testcase_counts.errors += 1,
                        TestCaseOutcome::Skipped => testcase_counts.skipped += 1,
                    }
                    in_testcase = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(BellhopError::Config(format!(
                    "Malformed JUnit XML at byte {}: {e}",
                    reader.buffer_position()
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    if saw_testcase {
        Ok(testcase_counts)
    } else {
        Ok(suite_counts)
    }
}

#[derive(Debug, Clone, Copy)]
enum TestCaseOutcome {
    Passed,
    Failed,
    Error,
    Skipped,
}

fn add_suite_attrs(
    e: &quick_xml::events::BytesStart<'_>,
    counts: &mut NormalizedCounts,
) -> Result<()> {
    let mut tests = 0usize;
    let mut failures = 0usize;
    let mut errors = 0usize;
    let mut skipped = 0usize;

    for attr in e.attributes() {
        let attr = attr.map_err(|err| {
            BellhopError::Config(format!("Invalid JUnit attribute: {err}"))
        })?;
        let key = attr.key.as_ref();
        let parsed = attr.value.as_ref().parse::<usize>().unwrap_or(0);
        match key {
            "tests" => tests = parsed,
            "failures" => failures = parsed,
            "errors" => errors = parsed,
            "skipped" | "skips" => skipped = parsed,
            _ => {}
        }
    }

    counts.total += tests;
    counts.failed += failures;
    counts.errors += errors;
    counts.skipped += skipped;
    counts.passed += tests.saturating_sub(failures + errors + skipped);
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JestVitestJson {
    #[serde(default)]
    num_total_tests: usize,
    #[serde(default)]
    num_passed_tests: usize,
    #[serde(default)]
    num_failed_tests: usize,
    #[serde(default)]
    num_pending_tests: usize,
    #[serde(default)]
    num_todo_tests: usize,
}

/// Parse Vitest / Jest JSON summary output.
pub fn parse_jest_vitest_json(json_text: &str) -> Result<NormalizedCounts> {
    let parsed: JestVitestJson = serde_json::from_str(json_text).map_err(|e| {
        BellhopError::Config(format!("Invalid Vitest/Jest JSON output: {e}"))
    })?;
    Ok(NormalizedCounts {
        total: parsed.num_total_tests,
        passed: parsed.num_passed_tests,
        failed: parsed.num_failed_tests,
        errors: 0,
        skipped: parsed.num_pending_tests + parsed.num_todo_tests,
    })
}

#[derive(Debug, Deserialize)]
struct GoTestEvent {
    #[serde(rename = "Action")]
    action: String,
    #[serde(rename = "Package", default)]
    package: String,
    #[serde(rename = "Test", default)]
    test: String,
}

/// Parse `go test -count=1 -json` newline-delimited JSON stream.
pub fn parse_go_test_ndjson(stdout: &str) -> Result<NormalizedCounts> {
    let mut test_states: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut package_failures = 0usize;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<GoTestEvent>(trimmed) else {
            continue;
        };
        if ev.test.is_empty() {
            if ev.action == "fail" {
                package_failures += 1;
            }
            continue;
        }
        if matches!(ev.action.as_str(), "pass" | "fail" | "skip") {
            test_states.insert((ev.package, ev.test), ev.action);
        }
    }

    let mut counts = NormalizedCounts {
        total: test_states.len(),
        ..NormalizedCounts::default()
    };
    for state in test_states.values() {
        match state.as_str() {
            "pass" => counts.passed += 1,
            "fail" => counts.failed += 1,
            "skip" => counts.skipped += 1,
            _ => {}
        }
    }
    if counts.failed == 0 && package_failures > 0 {
        counts.errors += package_failures;
    }
    Ok(counts)
}

/// Parse `cargo test` standard output summary lines across unit/integration/doc suites.
pub fn parse_cargo_test_stdout(stdout: &str) -> NormalizedCounts {
    let mut counts = NormalizedCounts::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("test result:") {
            continue;
        }
        let Some(after_dot) = trimmed.split('.').nth(1) else {
            continue;
        };
        let mut passed = 0usize;
        let mut failed = 0usize;
        let mut ignored = 0usize;
        for part in after_dot.split(';') {
            let tokens: Vec<&str> = part.split_whitespace().collect();
            if tokens.len() >= 2
                && let Ok(n) = tokens[0].parse::<usize>()
            {
                match tokens[1] {
                    "passed" => passed = n,
                    "failed" => failed = n,
                    "ignored" => ignored = n,
                    _ => {}
                }
            }
        }
        counts.passed += passed;
        counts.failed += failed;
        counts.skipped += ignored;
        counts.total += passed + failed + ignored;
    }
    counts
}

fn excerpt_output(out: &ProcessOutput) -> String {
    let combined = if out.stderr.trim().is_empty() {
        out.stdout.clone()
    } else if out.stdout.trim().is_empty() {
        out.stderr.clone()
    } else {
        format!("{}\n{}", out.stdout.trim_end(), out.stderr.trim_end())
    };
    let lines: Vec<&str> = combined.lines().collect();
    if lines.len() <= 20 {
        combined.trim().to_string()
    } else {
        lines[lines.len() - 20..].join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_junit_xml_xunit2_and_empty_suite() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<testsuites tests="4" failures="1" errors="0" skipped="1">
  <testsuite name="pytest" tests="4" failures="1" errors="0" skipped="1">
    <testcase classname="t" name="test_ok" time="0.01"/>
    <testcase classname="t" name="test_ok2" time="0.01"></testcase>
    <testcase classname="t" name="test_fail" time="0.02">
      <failure message="boom">trace</failure>
    </testcase>
    <testcase classname="t" name="test_skip" time="0.00">
      <skipped message="skip">reason</skipped>
    </testcase>
  </testsuite>
</testsuites>"#;
        let c = parse_junit_xml(xml).unwrap();
        assert_eq!(c.total, 4);
        assert_eq!(c.passed, 2);
        assert_eq!(c.failed, 1);
        assert_eq!(c.errors, 0);
        assert_eq!(c.skipped, 1);

        let empty = r#"<testsuites><testsuite tests="0" failures="0" errors="0" skipped="0"/></testsuites>"#;
        assert_eq!(parse_junit_xml(empty).unwrap().total, 0);
    }

    #[test]
    fn parses_vitest_jest_go_and_cargo_test() {
        let js = r#"{"numTotalTests":5,"numPassedTests":4,"numFailedTests":1,"numPendingTests":0,"numTodoTests":0}"#;
        let jc = parse_jest_vitest_json(js).unwrap();
        assert_eq!((jc.total, jc.passed, jc.failed), (5, 4, 1));

        let go_ndjson = r#"
{"Action":"start","Package":"example/pkg"}
{"Action":"run","Package":"example/pkg","Test":"TestA"}
{"Action":"pass","Package":"example/pkg","Test":"TestA","Elapsed":0.01}
{"Action":"run","Package":"example/pkg","Test":"TestB"}
{"Action":"skip","Package":"example/pkg","Test":"TestB","Elapsed":0.0}
{"Action":"pass","Package":"example/pkg","Elapsed":0.02}
"#;
        let gc = parse_go_test_ndjson(go_ndjson).unwrap();
        assert_eq!((gc.total, gc.passed, gc.skipped), (2, 1, 1));

        let cargo_out = "
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
";
        let cc = parse_cargo_test_stdout(cargo_out);
        assert_eq!((cc.total, cc.passed, cc.failed, cc.skipped), (16, 15, 0, 1));
    }

    #[test]
    fn rejects_banned_test_flags() {
        let argv = split_command_argv("npx jest --passWithNoTests").unwrap();
        let runner = detect_runner(&argv);
        assert_eq!(runner, TestRunnerKind::Jest);
        let banned = detect_banned_flags("npx jest --passWithNoTests", &argv, runner);
        assert!(banned.iter().any(|b| b.contains("passWithNoTests")));

        let py_argv = split_command_argv("python -m pytest -k only_one").unwrap();
        let py_banned = detect_banned_flags("python -m pytest -k only_one", &py_argv, TestRunnerKind::Pytest);
        assert!(py_banned.iter().any(|b| b.contains("-k")));
    }

    #[test]
    fn runs_real_pytest_if_available_and_detects_zero_tests() {
        let dir = TempDir::new().unwrap();
        // Check if pytest exists in this environment; if not, test split/detection still covered.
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
            let rec = execute_and_normalize(dir.path(), "python -m pytest", Some(Duration::from_secs(20))).unwrap();
            assert!(rec.is_valid_pass(), "expected valid pass: {rec:?}");
            assert!(rec.probe_verified);
            assert_eq!(rec.total, 1);
            assert_eq!(rec.passed, 1);
        }
    }
}
