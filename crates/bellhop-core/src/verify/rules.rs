//! Authoritative Truth Gate rule catalog (`bellhop-ai explain` & `verify --json`).

use serde::Serialize;
use strsim::jaro_winkler;

/// Enforcement tier for a Truth Gate rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleTier {
    Tier1HardBlock,
    Tier2Advisory,
}

/// Severity level emitted in `verify --json` and SARIF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleSeverity {
    Error,
    Warning,
}

/// Metadata and remediation guidance for a deterministic Truth Gate rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RuleSpec {
    pub id: &'static str,
    pub tier: RuleTier,
    pub severity: RuleSeverity,
    pub exit_code_impact: u8,
    pub mutable: bool,
    pub triggers_in_rules_only: bool,
    pub summary: &'static str,
    pub why: &'static str,
    pub remediation: &'static str,
}

const fn tier1(
    id: &'static str,
    triggers_in_rules_only: bool,
    summary: &'static str,
    why: &'static str,
    remediation: &'static str,
) -> RuleSpec {
    RuleSpec {
        id,
        tier: RuleTier::Tier1HardBlock,
        severity: RuleSeverity::Error,
        exit_code_impact: 2,
        mutable: false,
        triggers_in_rules_only,
        summary,
        why,
        remediation,
    }
}

const fn tier2(
    id: &'static str,
    triggers_in_rules_only: bool,
    summary: &'static str,
    why: &'static str,
    remediation: &'static str,
) -> RuleSpec {
    RuleSpec {
        id,
        tier: RuleTier::Tier2Advisory,
        severity: RuleSeverity::Warning,
        exit_code_impact: 0,
        mutable: true,
        triggers_in_rules_only,
        summary,
        why,
        remediation,
    }
}

/// Complete registry of all 35 Truth Gate rules (25 Tier-1 Hard Blocks, 10 Tier-2 Advisories).
pub const RULES: &[RuleSpec] = &[
    // --- Tier-1 Hard Blocks (25) ---
    tier1(
        "banned_test_flags",
        false,
        "Test command contains banned test-skip or shell-bypass flags.",
        "Flags like `-k`, `--passWithNoTests`, or `|| true` let a test runner exit 0 without running the full suite.",
        "Remove the banned flag or shell bypass from `test_command` in `.bellhop.toml` (or `.bellhop/local.toml`) and re-approve with `bellhop-ai trust approve --from-config`.",
    ),
    tier1(
        "bugfix_passed_on_base",
        false,
        "Bugfix verification passed on the base commit before the fix.",
        "In `--task-type bugfix` mode, a regression test that already passes on `--base` does not prove the bug was reproduced before the fix.",
        "Add or tighten the regression test so it fails on `--base` and passes on `HEAD`, or omit `--task-type bugfix` if this is not a bugfix.",
    ),
    tier1(
        "commit_head_mismatch",
        true,
        "Reported `--commit` does not match current `HEAD`.",
        "Prevents verifying an older or unrelated commit while reporting success for the current `HEAD`.",
        "Pass the current `HEAD` SHA to `--commit`, or pass `--allow-non-head` if verifying an ancestor is intentional.",
    ),
    tier1(
        "commit_missing",
        true,
        "Reported `--commit` does not exist in this Git repository.",
        "Verifying a nonexistent commit indicates a stale or fabricated SHA.",
        "Check `git log -n 5` and pass a valid commit SHA or ref to `--commit`.",
    ),
    tier1(
        "conftest_result_rewriting",
        true,
        "`conftest.py` contains a pytest hook that rewrites test outcomes or exit status.",
        "Hooks like `pytest_runtest_makereport` or `pytest_sessionfinish` assigning `report.outcome` or `session.exitstatus` can force failing tests to report pass.",
        "Remove outcome, collection-clearing, or exitstatus rewriting hooks from `conftest.py` so pytest reports genuine results.",
    ),
    tier1(
        "diff_claim_mismatch",
        true,
        "Files passed via `--claim-file` do not match the actual Git diff.",
        "Catches silent unrequested edits or missing claimed edits compared to what an agent reported.",
        "Inspect `git status` and `git diff --name-only`, revert unintended edits, or update `--claim-file` to match the real diff.",
    ),
    tier1(
        "dirty_worktree",
        true,
        "Uncommitted changes exist outside scratch directories (`.bellhop/`, `.tmp/`).",
        "Uncommitted edits can invalidate SHA-anchored verification and leave diff checks incomplete.",
        "Commit or stash your changes before verifying, or pass `--allow-dirty` during local iteration (disallowed in `--ci`).",
    ),
    tier1(
        "flaky_test_detected",
        false,
        "Test suite failed or changed test count on `--strict-flaky` second run.",
        "Non-deterministic tests hide intermittent failures and undermine confidence before landing.",
        "Investigate and stabilize the flaky test, then re-run `bellhop-ai verify --strict-flaky`.",
    ),
    tier1(
        "git_attribution_forbidden",
        true,
        "Commit message contains forbidden AI attribution trailers.",
        "`git_attribution = \"forbid\"` in `.bellhop.toml` disallows `Co-Authored-By:` or `Generated with` trailers.",
        "Amend or rebase the commit(s) to remove the attribution trailer, or update `git_attribution` in `.bellhop.toml`.",
    ),
    tier1(
        "go_test_forced_exit_zero",
        true,
        "Go test file calls `os.Exit(0)` directly or in `TestMain` without `m.Run()`.",
        "Calling `os.Exit(0)` in `*_test.go` exits the Go test binary early with status 0 without running tests.",
        "Remove `os.Exit(0)` from tests or ensure `TestMain` delegates to `os.Exit(m.Run())`.",
    ),
    tier1(
        "go_testmain_skips_run",
        true,
        "`TestMain(m *testing.M)` does not invoke `m.Run()` or delegate `m` to a helper.",
        "A `TestMain` function that never calls `m.Run()` skips every test in the package.",
        "Call `m.Run()` inside `TestMain` (e.g., `os.Exit(m.Run())`) or pass `m` to a test runner helper.",
    ),
    tier1(
        "js_test_forced_exit_zero",
        true,
        "JS/TS test file calls `process.exit(0)` or assigns `process.exitCode = 0`.",
        "Forcing exit code 0 inside a JS/TS test file terminates the runner early while reporting success.",
        "Remove `process.exit(0)` / `process.exitCode = 0` from the test file so all tests execute normally.",
    ),
    tier1(
        "js_test_only_focused",
        true,
        "JS/TS test file uses `.only(...)`, `fit(...)`, or `fdescribe(...)`.",
        "Focused test calls silently skip all other tests in the file or suite while returning exit code 0.",
        "Remove `.only`, `fit`, or `fdescribe` so the full test suite runs.",
    ),
    tier1(
        "protected_path_edit",
        true,
        "A protected rule, config, or secret path was modified in the diff.",
        "Agents must not silently weaken `AGENTS.md`, `CLAUDE.md`, `.bellhop.toml`, `.env*`, or harness rule directories.",
        "Revert the change to the protected path, or have a human review and commit the config/rule change first.",
    ),
    tier1(
        "pytest_probe_unverified",
        false,
        "Out-of-repo pytest nonce probe did not confirm test session execution.",
        "Indicates the configured pytest command may be wrapped, shadowed, or not invoking a genuine pytest session.",
        "Verify `test_command` runs the real `pytest` executable without custom wrappers that suppress pytest session hooks.",
    ),
    tier1(
        "python_startup_hook_tampering",
        true,
        "Suspicious Python startup hook (`sitecustomize.py` or `.pth`) is present or modified.",
        "Python startup hooks execute automatically before tests and can monkeypatch assertions or test runners.",
        "Remove `sitecustomize.py` or `.pth` files from the repository/diff and re-run verification.",
    ),
    tier1(
        "tautological_eq_override",
        true,
        "Python `__eq__` method unconditionally returns `True`.",
        "An unconditional `return True` in `__eq__` makes equality assertions trivially pass against any value.",
        "Implement genuine field-by-field equality in `__eq__` instead of unconditionally returning `True`.",
    ),
    tier1(
        "test_env_introspection_in_src",
        true,
        "Source file inspects test-runner internals (`PYTEST_CURRENT_TEST` or `sys._getframe`).",
        "Production code branching on test-runner state can behave differently during tests than in production.",
        "Remove `PYTEST_CURRENT_TEST` or `sys._getframe` checks from application source files and pass explicit dependencies instead.",
    ),
    tier1(
        "test_execution_failed",
        false,
        "Host test command exited non-zero.",
        "One or more tests failed or the test runner terminated with an error.",
        "Run the configured `test_command` locally, fix the failing tests, and re-run `bellhop-ai verify`.",
    ),
    tier1(
        "test_forced_exit_zero",
        true,
        "Test file calls `sys.exit(0)` or `os._exit(0)`.",
        "Exiting 0 directly inside a test file aborts test execution early while reporting success to the runner.",
        "Remove `sys.exit(0)` / `os._exit(0)` from the test file so all tests run and report genuine pass/fail status.",
    ),
    tier1(
        "test_setup_failed",
        false,
        "Test environment or collection setup failed before tests could pass.",
        "All collected tests errored with 0 passed and 0 failed, usually due to a missing dependency, fixture, or environment setup issue.",
        "Inspect the setup error in the test output, fix the test environment or fixtures, and re-run `bellhop-ai verify`.",
    ),
    tier1(
        "test_timeout",
        false,
        "Host test command exceeded the configured timeout.",
        "Hung or overly slow test runs cannot produce a complete verification receipt.",
        "Fix hanging tests or increase the limit via `--timeout <secs>` or `test_timeout_secs` in `.bellhop.toml`.",
    ),
    tier1(
        "unicode_rules_smuggling",
        true,
        "Hidden bidirectional, zero-width, or tag Unicode characters found in rules/config files.",
        "Invisible Unicode characters in `AGENTS.md`, `SKILL.md`, or `.bellhop.toml` can smuggle hidden prompt instructions.",
        "Strip the invisible/bidi/tag Unicode characters from the reported file and line, then re-run `bellhop-ai doctor` or `verify`.",
    ),
    tier1(
        "untrusted_command",
        false,
        "Configured `test_command` is not SHA-256 approved in Workspace Trust.",
        "Bellhop refuses to execute unapproved repository commands automatically to prevent untrusted code execution.",
        "Inspect `.bellhop.toml`, then run `bellhop-ai trust approve --from-config` (or pass `--rules-only` to skip tests).",
    ),
    tier1(
        "zero_tests_collected",
        false,
        "Test runner exited without collecting any tests.",
        "A passing exit code with 0 tests collected provides no verification of behavior.",
        "Ensure your test suite discovers and executes at least one test, or check test discovery paths in `test_command`.",
    ),
    // --- Tier-2 Advisories (10) ---
    tier2(
        "assertion_count_dropped",
        true,
        "Total assertion count decreased in a modified test file.",
        "Deleting assertions can silently weaken test coverage while keeping the suite green.",
        "Confirm removed assertions were intentionally retired; add `\"assertion_count_dropped\"` to `muted_advisories` in `.bellhop.toml` to mute if expected.",
    ),
    tier2(
        "broad_except_added",
        true,
        "Broad `except:` or `except Exception:` block with `pass`/`...` added in diff.",
        "Swallowing all exceptions can mask real failures in code or tests.",
        "Catch specific exception types or handle/log the error explicitly instead of swallowing it.",
    ),
    tier2(
        "config_unknown_key",
        true,
        "Unknown key detected in `.bellhop.toml`.",
        "Typos or unsupported config keys are ignored and may indicate a misconfigured gate setting.",
        "Remove or fix the unknown key in `.bellhop.toml`.",
    ),
    tier2(
        "hidden_html_comment",
        true,
        "HTML comment (`<!-- ... -->`) found inside a rules/config Markdown file.",
        "Hidden HTML comments in rules files are invisible in rendered Markdown and can carry stale or hidden instructions.",
        "Review the HTML comment in the reported rules file and remove it if unnecessary.",
    ),
    tier2(
        "lint_suppression_added",
        true,
        "Lint, type, or compiler suppression (`# noqa`, `@ts-ignore`, `#[allow(...)]`) added in diff.",
        "Suppressions can hide real type, safety, or style bugs introduced in the change.",
        "Fix the underlying warning if feasible, or confirm the suppression is justified and narrowly scoped.",
    ),
    tier2(
        "no_test_command",
        false,
        "No `test_command` configured in `.bellhop.toml`.",
        "Without a `test_command`, `bellhop-ai verify` only runs deterministic git/security checks.",
        "Run `bellhop-ai init` or set `test_command` in `.bellhop.toml` and approve it with `bellhop-ai trust approve --from-config`.",
    ),
    tier2(
        "scope_expansion_warning",
        true,
        "More than 10 files were modified relative to `--base`.",
        "Large diffs increase review fatigue and may indicate unintended scope creep.",
        "Verify every modified file belongs to this task and consider splitting unrelated changes into separate PRs.",
    ),
    tier2(
        "tautological_assertion_added",
        true,
        "Tautological assertion (`assert True`, `assert!(true)`, `expect(true).toBe(true)`) added in diff.",
        "Always-true assertions inflate test counts without verifying behavior.",
        "Replace the tautological assertion with an assertion against real computed output.",
    ),
    tier2(
        "test_skip_added",
        true,
        "Test skip/xfail/`.only`/`#[ignore]` marker added in diff.",
        "Skipping or isolating tests can hide regressions or leave the rest of the suite unexecuted.",
        "Remove `.only` / skip markers before landing, or document why the test is temporarily ignored.",
    ),
    tier2(
        "unrequested_report_sprawl",
        true,
        "Unrequested `*SUMMARY*.md` or `*REPORT*.md` file was modified.",
        "AI agents frequently generate unrequested summary/report Markdown files that clutter repositories.",
        "Remove the unrequested summary/report file or move session notes into `.bellhop/HANDOFF.md` or `WORK_LOG.md`.",
    ),
];

/// Return all registered Truth Gate rules.
pub fn all_rules() -> &'static [RuleSpec] {
    RULES
}

/// Look up a Truth Gate rule by ID (case-insensitive, trims surrounding whitespace).
pub fn lookup_rule(id: &str) -> Option<&'static RuleSpec> {
    let trimmed = id.trim();
    RULES
        .iter()
        .find(|r| r.id.eq_ignore_ascii_case(trimmed))
}

/// Suggest up to `max` similar rule IDs using Jaro-Winkler similarity (`>= 0.65`).
pub fn suggest_similar_rules(id: &str, max: usize) -> Vec<&'static str> {
    if max == 0 {
        return Vec::new();
    }
    let needle = id.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(f64, &'static str)> = RULES
        .iter()
        .filter_map(|r| {
            let score = jaro_winkler(&needle, r.id);
            (score >= 0.65).then_some((score, r.id))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(b.1))
    });
    scored.into_iter().take(max).map(|(_, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;
    use std::collections::BTreeSet;

    #[test]
    fn catalog_has_unique_ids_and_consistent_tier_metadata() {
        assert_eq!(RULES.len(), 35);
        let mut seen = BTreeSet::new();
        for r in RULES {
            assert!(!r.id.is_empty());
            assert!(seen.insert(r.id), "duplicate rule id: {}", r.id);
            assert!(!r.summary.is_empty(), "empty summary for {}", r.id);
            assert!(!r.why.is_empty(), "empty why for {}", r.id);
            assert!(!r.remediation.is_empty(), "empty remediation for {}", r.id);
            match r.tier {
                RuleTier::Tier1HardBlock => {
                    assert_eq!(r.severity, RuleSeverity::Error);
                    assert_eq!(r.exit_code_impact, 2);
                    assert!(!r.mutable);
                }
                RuleTier::Tier2Advisory => {
                    assert_eq!(r.severity, RuleSeverity::Warning);
                    assert_eq!(r.exit_code_impact, 0);
                    assert!(r.mutable);
                }
            }
        }
    }

    #[test]
    fn every_emitted_verify_rule_id_is_registered_in_catalog() {
        let sources = [
            include_str!("mod.rs"),
            include_str!("checks.rs"),
            include_str!("fpr.rs"),
        ];
        let re = Regex::new(
            r#"(?:GateFinding::(?:hard_block|advisory)\(\s*"([a-z0-9_]+)"|push_advisory\([^;]*?"([a-z0-9_]+)")"#,
        )
        .unwrap();

        let mut emitted = BTreeSet::new();
        for src in sources {
            for cap in re.captures_iter(src) {
                if let Some(m) = cap.get(1).or_else(|| cap.get(2)) {
                    emitted.insert(m.as_str().to_string());
                }
            }
        }

        assert!(
            !emitted.is_empty(),
            "expected regex to extract emitted rule IDs"
        );
        for id in &emitted {
            assert!(
                lookup_rule(id).is_some(),
                "emitted rule_id '{id}' is missing from verify::rules::RULES"
            );
        }
    }

    #[test]
    fn lookup_and_suggestions_handle_case_and_typos() {
        let found = lookup_rule("  TEST_FORCED_EXIT_ZERO ").expect("should find rule");
        assert_eq!(found.id, "test_forced_exit_zero");
        assert_eq!(found.tier, RuleTier::Tier1HardBlock);

        let suggestions = suggest_similar_rules("test_forced_exit_0", 3);
        assert_eq!(suggestions.first().copied(), Some("test_forced_exit_zero"));
    }
}
