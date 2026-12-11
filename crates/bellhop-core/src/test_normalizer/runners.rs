//! Per-ecosystem host test runners and out-of-repo proof instrumentation.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

use crate::Result;
use crate::process::{ProcessOutput, run_argv};

use super::parsers::{
    NormalizedCounts, parse_cargo_test_stdout, parse_go_test_ndjson, parse_jest_vitest_json,
    parse_junit_xml, parse_pytest_progress_stdout,
};
use super::{TestReceipt, TestRunnerKind};

#[derive(Debug, Deserialize)]
struct PytestProbePayload {
    nonce: String,
    collected: usize,
    passed: usize,
    failed: usize,
    skipped: usize,
    errors: usize,
    #[serde(default)]
    completed: bool,
    #[serde(default)]
    failed_tests: Vec<String>,
}

pub(super) fn run_pytest(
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
_FAILED = []
_FAILED_CAP = 20
_SEEN = 0

def _record_failed(nodeid):
    if nodeid and nodeid not in _FAILED and len(_FAILED) < _FAILED_CAP:
        _FAILED.append(nodeid)

def _flush_probe(completed=False, exitstatus=None):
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
        "completed": bool(completed),
        "failed_tests": _FAILED,
    }
    if exitstatus is not None:
        payload["exitstatus"] = int(exitstatus)
    tmp = out + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(payload, fh)
    os.replace(tmp, out)

def pytest_collection_finish(session):
    _COUNTS["collected"] = len(getattr(session, "items", []))
    _flush_probe(completed=False)

def pytest_runtest_logreport(report):
    global _SEEN
    changed = False
    if report.when == "call":
        if report.passed:
            _COUNTS["passed"] += 1
            changed = True
        elif report.failed:
            _COUNTS["failed"] += 1
            _record_failed(getattr(report, "nodeid", ""))
            changed = True
        elif report.skipped:
            _COUNTS["skipped"] += 1
            changed = True
    elif report.when in ("setup", "teardown") and report.failed:
        _COUNTS["errors"] += 1
        _record_failed(getattr(report, "nodeid", ""))
        changed = True
    if changed:
        _SEEN += 1
        if _SEEN % 5 == 0 or _COUNTS["failed"] > 0 or _COUNTS["errors"] > 0:
            _flush_probe(completed=False)

def pytest_sessionfinish(session, exitstatus):
    _flush_probe(completed=True, exitstatus=int(exitstatus))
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
    let mut failed_tests = probe_counts
        .as_ref()
        .map(|p| p.failed_tests.clone())
        .unwrap_or_default();
    if failed_tests.is_empty() && (out.timed_out || out.exit_code != 0) {
        failed_tests = parse_pytest_failed_stdout(&out.stdout);
    }

    let (mut total, mut passed, mut failed, mut errors, mut skipped) =
        match (junit_counts, probe_counts) {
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

    // If the run was cut short before JUnit/probe flushed executed counts, parse stdout progress.
    if (out.timed_out || (out.exit_code != 0 && !probe_verified))
        && (passed + failed + errors + skipped == 0)
    {
        let fallback = parse_pytest_progress_stdout(&out.stdout);
        total = total.max(fallback.total);
        passed = passed.max(fallback.passed);
        failed = failed.max(fallback.failed);
        errors = errors.max(fallback.errors);
        skipped = skipped.max(fallback.skipped);
    }

    let partial = out.timed_out || (out.exit_code != 0 && !probe_verified);

    let mut receipt = build_receipt(
        TestRunnerKind::Pytest,
        raw_cmd,
        &out,
        true,
        NormalizedCounts {
            total,
            passed,
            failed,
            errors,
            skipped,
        },
        probe_verified,
        partial,
    );
    receipt.failed_tests = failed_tests;
    Ok(receipt)
}

fn parse_pytest_failed_stdout(stdout: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed
            .strip_prefix("FAILED ")
            .or_else(|| trimmed.strip_prefix("ERROR "))
        else {
            continue;
        };
        let nodeid = rest.split(" - ").next().unwrap_or(rest).trim();
        if !nodeid.is_empty() && !out.iter().any(|existing| existing == nodeid) {
            out.push(nodeid.to_string());
            if out.len() >= 20 {
                break;
            }
        }
    }
    out
}

fn read_pytest_probe(path: &Path, expected_nonce: &str) -> (bool, Option<PytestProbePayload>) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (false, None);
    };
    let Ok(payload) = serde_json::from_str::<PytestProbePayload>(&text) else {
        return (false, None);
    };
    if payload.nonce != expected_nonce {
        return (false, None);
    }
    (payload.completed, Some(payload))
}

pub(super) fn run_vitest(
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

    Ok(build_receipt(
        TestRunnerKind::Vitest,
        raw_cmd,
        &out,
        true,
        counts,
        out_json.is_file(),
        !out_json.is_file() && out.exit_code != 0,
    ))
}

pub(super) fn run_jest(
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

    Ok(build_receipt(
        TestRunnerKind::Jest,
        raw_cmd,
        &out,
        true,
        counts,
        out_json.is_file(),
        !out_json.is_file() && out.exit_code != 0,
    ))
}

pub(super) fn run_go_test(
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

    Ok(build_receipt(
        TestRunnerKind::GoTest,
        raw_cmd,
        &out,
        true,
        counts,
        true,
        out.timed_out,
    ))
}

pub(super) fn run_cargo_nextest(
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

    Ok(build_receipt(
        TestRunnerKind::CargoNextest,
        raw_cmd,
        &out,
        junit_path.is_file(),
        counts,
        junit_path.is_file(),
        !junit_path.is_file() && out.exit_code != 0,
    ))
}

pub(super) fn run_cargo_test(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let out = run_argv(base_argv, repo_root, timeout, &[], &[])?;
    let counts = parse_cargo_test_stdout(&out.stdout);
    let partial = out.timed_out || (out.exit_code != 0 && !out.stdout.contains("test result:"));

    Ok(build_receipt(
        TestRunnerKind::CargoTest,
        raw_cmd,
        &out,
        true,
        counts,
        true,
        partial,
    ))
}

pub(super) fn run_generic(
    repo_root: &Path,
    raw_cmd: &str,
    base_argv: &[String],
    timeout: Option<Duration>,
) -> Result<TestReceipt> {
    let out = run_argv(base_argv, repo_root, timeout, &[], &[])?;
    Ok(build_receipt(
        TestRunnerKind::Generic,
        raw_cmd,
        &out,
        false,
        NormalizedCounts::default(),
        false,
        out.timed_out,
    ))
}

fn build_receipt(
    runner: TestRunnerKind,
    raw_cmd: &str,
    out: &ProcessOutput,
    structured_proof: bool,
    counts: NormalizedCounts,
    probe_verified: bool,
    partial: bool,
) -> TestReceipt {
    TestReceipt {
        runner,
        command: raw_cmd.to_string(),
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        partial: partial || out.timed_out,
        duration_ms: out.duration_ms,
        structured_proof,
        total: counts.total,
        passed: counts.passed,
        failed: counts.failed,
        errors: counts.errors,
        skipped: counts.skipped,
        probe_verified,
        banned_flags: Vec::new(),
        failed_tests: Vec::new(),
        raw_excerpt: excerpt_output(out, &counts),
    }
}

fn excerpt_output(out: &ProcessOutput, counts: &NormalizedCounts) -> String {
    let combined = if out.stderr.trim().is_empty() {
        out.stdout.clone()
    } else if out.stdout.trim().is_empty() {
        out.stderr.clone()
    } else {
        format!("{}\n{}", out.stdout.trim_end(), out.stderr.trim_end())
    };
    let lines: Vec<&str> = combined.lines().collect();
    let is_setup_failure =
        out.exit_code != 0 && counts.errors > 0 && counts.passed == 0 && counts.failed == 0;
    if is_setup_failure {
        if let Some(idx) = lines.iter().position(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with("E   ")
                || trimmed.starts_with("Traceback (most recent call last):")
                || trimmed.contains("FileNotFoundError")
                || trimmed.contains("ModuleNotFoundError")
                || trimmed.contains("ImportError")
                || trimmed.contains("PermissionError")
                || trimmed.contains("OSError")
                || trimmed.contains("INTERNALERROR")
        }) {
            let start = idx.saturating_sub(6);
            let end = (idx + 14).min(lines.len());
            return lines[start..end].join("\n").trim().to_string();
        }
        if lines.len() > 20 {
            let mut head_tail = lines[..10].to_vec();
            head_tail.push("... (omitted) ...");
            head_tail.extend_from_slice(&lines[lines.len() - 10..]);
            return head_tail.join("\n").trim().to_string();
        }
    }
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
    fn setup_failure_excerpt_surfaces_first_traceback_over_error_tail() {
        let mut stdout = String::from(
            "=================================== ERRORS ====================================\n\
             _______________________ ERROR at setup of test_first __________________________\n\
             Traceback (most recent call last):\n\
             pathlib.py:1311: in mkdir\n\
             E   FileNotFoundError: [WinError 3] The system cannot find the path specified: '.tmp\\\\pt_bellhop'\n\
             =========================== short test summary info ===========================\n",
        );
        for i in 0..50 {
            stdout.push_str(&format!("ERROR tests/test_unit.py::test_case_{i}\n"));
        }
        let out = ProcessOutput {
            argv: vec!["pytest".into()],
            exit_code: 1,
            stdout,
            stderr: String::new(),
            timed_out: false,
            duration_ms: 100,
        };
        let counts = NormalizedCounts {
            total: 50,
            passed: 0,
            failed: 0,
            errors: 50,
            skipped: 0,
        };
        let excerpt = excerpt_output(&out, &counts);
        assert!(
            excerpt.contains("FileNotFoundError"),
            "expected FileNotFoundError in excerpt: {excerpt}"
        );
        assert!(
            !excerpt.contains("test_case_49"),
            "expected first traceback rather than tail of 50 errors: {excerpt}"
        );
    }
}
