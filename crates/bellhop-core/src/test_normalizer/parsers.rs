//! Streaming XML and JSON parsers for polyglot test runner outputs.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;
use serde::Deserialize;

use crate::{BellhopError, Result};

/// Normalized test outcome counts across ecosystems.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NormalizedCounts {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Copy)]
enum TestCaseOutcome {
    Passed,
    Failed,
    Error,
    Skipped,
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
/// Falls back to counting individual `test ... ok/FAILED/ignored` lines if killed mid-run.
pub fn parse_cargo_test_stdout(stdout: &str) -> NormalizedCounts {
    let mut counts = NormalizedCounts::default();
    let mut saw_summary = false;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("test result:") {
            continue;
        }
        let Some(after_dot) = trimmed.split('.').nth(1) else {
            continue;
        };
        saw_summary = true;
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

    if !saw_summary {
        for line in stdout.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with("test ") {
                continue;
            }
            if trimmed.ends_with("... ok") {
                counts.passed += 1;
                counts.total += 1;
            } else if trimmed.ends_with("... FAILED") {
                counts.failed += 1;
                counts.total += 1;
            } else if trimmed.ends_with("... ignored") {
                counts.skipped += 1;
                counts.total += 1;
            }
        }
    }
    counts
}

/// Extract partial pytest progress counts from stdout when a run is killed or timed out
/// before JUnit XML or session-finish probe output is written.
pub fn parse_pytest_progress_stdout(stdout: &str) -> NormalizedCounts {
    let mut counts = NormalizedCounts::default();
    let mut collected = 0usize;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(n) = parse_pytest_collected_line(trimmed) {
            collected = collected.max(n);
            continue;
        }
        if let Some(status) = parse_pytest_verbose_status(trimmed) {
            match status {
                TestCaseOutcome::Passed => counts.passed += 1,
                TestCaseOutcome::Failed => counts.failed += 1,
                TestCaseOutcome::Error => counts.errors += 1,
                TestCaseOutcome::Skipped => counts.skipped += 1,
            }
            continue;
        }
        if let Some(dots) = extract_pytest_progress_chars(trimmed) {
            for ch in dots.chars() {
                match ch {
                    '.' => counts.passed += 1,
                    'F' => counts.failed += 1,
                    'E' => counts.errors += 1,
                    's' | 'x' | 'X' => counts.skipped += 1,
                    _ => {}
                }
            }
        }
    }

    let executed = counts.passed + counts.failed + counts.errors + counts.skipped;
    counts.total = collected.max(executed);
    counts
}

fn parse_pytest_collected_line(trimmed: &str) -> Option<usize> {
    let rest = trimmed.strip_prefix("collected ")?;
    let num_str = rest.split_whitespace().next()?;
    num_str.parse::<usize>().ok()
}

fn parse_pytest_verbose_status(trimmed: &str) -> Option<TestCaseOutcome> {
    if !(trimmed.contains("::") && (trimmed.contains(" PASSED") || trimmed.contains(" FAILED") || trimmed.contains(" ERROR") || trimmed.contains(" SKIPPED"))) {
        return None;
    }
    let without_pct = if let Some(idx) = trimmed.rfind('[')
        && trimmed.ends_with(']')
    {
        trimmed[..idx].trim()
    } else {
        trimmed
    };
    let last = without_pct.split_whitespace().next_back()?;
    match last {
        "PASSED" => Some(TestCaseOutcome::Passed),
        "FAILED" => Some(TestCaseOutcome::Failed),
        "ERROR" => Some(TestCaseOutcome::Error),
        "SKIPPED" => Some(TestCaseOutcome::Skipped),
        _ => None,
    }
}

fn extract_pytest_progress_chars(trimmed: &str) -> Option<&str> {
    let candidate = if let Some(idx) = trimmed.rfind('[')
        && (trimmed.ends_with('%') || trimmed.ends_with(']'))
    {
        let inner = trimmed.get(idx + 1..trimmed.len().saturating_sub(1))?.trim();
        if trimmed.ends_with(']') && inner.ends_with('%') {
            trimmed[..idx].trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    // Either `<file.py> ....F` or standalone `....F`
    let token = if let Some((_, rhs)) = candidate.rsplit_once(char::is_whitespace) {
        let lhs = candidate[..candidate.len() - rhs.len()].trim();
        if lhs.contains(".py") || lhs.contains('/') || lhs.contains('\\') {
            rhs
        } else {
            return None;
        }
    } else {
        candidate
    };

    if !token.is_empty() && token.chars().all(|c| matches!(c, '.' | 'F' | 'E' | 's' | 'x' | 'X')) {
        Some(token)
    } else {
        None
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

        let cargo_partial = "
test tests::a ... ok
test tests::b ... FAILED
test tests::c ... ignored
";
        let cp = parse_cargo_test_stdout(cargo_partial);
        assert_eq!((cp.total, cp.passed, cp.failed, cp.skipped), (3, 1, 1, 1));
    }

    #[test]
    fn parses_pytest_partial_progress_from_killed_stdout() {
        let out = "
============================= test session starts =============================
collected 120 items

tests/test_a.py ....F.s                                                  [  5%]
tests/test_b.py ..E
";
        let counts = parse_pytest_progress_stdout(out);
        assert_eq!(counts.total, 120);
        assert_eq!(counts.passed, 7);
        assert_eq!(counts.failed, 1);
        assert_eq!(counts.errors, 1);
        assert_eq!(counts.skipped, 1);

        let verbose = "
collected 10 items
tests/test_a.py::test_1 PASSED [ 10%]
tests/test_a.py::test_2 FAILED [ 20%]
tests/test_a.py::test_3 SKIPPED
";
        let vcounts = parse_pytest_progress_stdout(verbose);
        assert_eq!(vcounts.total, 10);
        assert_eq!(vcounts.passed, 1);
        assert_eq!(vcounts.failed, 1);
        assert_eq!(vcounts.skipped, 1);
    }
}
