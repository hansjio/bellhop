//! Deterministic Tier-1 Hard Block and Tier-2 Advisory check implementations.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use globset::{Glob, GlobSetBuilder};
use regex::Regex;
use tempfile::TempDir;

use crate::config::ProjectConfig;
use crate::git::GitRunner;
use crate::test_normalizer::{
    TestReceipt, TestRunnerKind, execute_and_normalize_in_worktree,
};
use crate::{BellhopError, Result};

use super::{GateFinding, VerifyOptions, push_advisory};

pub(super) fn check_expected_commit(
    git: &GitRunner,
    head_sha: &str,
    opts: &VerifyOptions,
    hard_blocks: &mut Vec<GateFinding>,
) -> Result<()> {
    let Some(expected) = &opts.expected_commit else {
        return Ok(());
    };
    if !git.commit_exists(expected)? {
        hard_blocks.push(GateFinding::hard_block(
            "commit_missing",
            format!("Reported commit '{expected}' does not exist in this repository."),
            None,
            None,
        ));
        return Ok(());
    }
    let resolved_expected = git.resolve_ref(expected)?;
    if !opts.allow_non_head_commit && resolved_expected != head_sha {
        hard_blocks.push(GateFinding::hard_block(
            "commit_head_mismatch",
            format!(
                "Reported commit {resolved_expected} does not match current HEAD {head_sha}."
            ),
            None,
            None,
        ));
    }
    Ok(())
}

pub(super) fn is_scratch_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    let trimmed = norm.trim_matches('/');
    trimmed == ".bellhop"
        || trimmed.starts_with(".bellhop/")
        || trimmed == ".tmp"
        || trimmed.starts_with(".tmp/")
        || trimmed == ".pytest_cache"
        || trimmed.starts_with(".pytest_cache/")
        || trimmed == "__pycache__"
        || trimmed.starts_with("__pycache__/")
        || trimmed.contains("/__pycache__/")
        || trimmed == "target"
        || trimmed.starts_with("target/")
}

pub(super) fn check_claimed_files(
    claimed: &[String],
    actual: &[String],
    hard_blocks: &mut Vec<GateFinding>,
) {
    let actual_set: BTreeSet<String> = actual.iter().map(|s| s.replace('\\', "/")).collect();
    let claimed_set: BTreeSet<String> = claimed.iter().map(|s| s.replace('\\', "/")).collect();
    let missing: Vec<String> = claimed_set.difference(&actual_set).cloned().collect();
    let extra: Vec<String> = actual_set.difference(&claimed_set).cloned().collect();
    if !missing.is_empty() || !extra.is_empty() {
        hard_blocks.push(GateFinding::hard_block(
            "diff_claim_mismatch",
            format!(
                "Claimed file list does not match git diff (missing_from_diff={missing:?}, unreported_changes={extra:?})."
            ),
            extra.first().or(missing.first()).cloned(),
            None,
        ));
    }
}

pub(super) fn check_protected_paths(
    patterns: &[String],
    changed_files: &[String],
    hard_blocks: &mut Vec<GateFinding>,
) -> Result<()> {
    let mut builder = GlobSetBuilder::new();
    for pat in patterns {
        let glob = Glob::new(pat).map_err(|e| {
            BellhopError::Config(format!("Invalid protected_paths glob '{pat}': {e}"))
        })?;
        builder.add(glob);
    }
    let protected_glob = builder.build().map_err(|e| {
        BellhopError::Config(format!("Failed to build protected_paths globs: {e}"))
    })?;

    let mut grouped: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for f in changed_files {
        let norm = f.replace('\\', "/");
        let matches = protected_glob.matches(&norm);
        if let Some(&pat_idx) = matches.first() {
            grouped.entry(pat_idx).or_default().push(f.clone());
        }
    }

    for (pat_idx, files) in grouped {
        let pattern = &patterns[pat_idx];
        let message = if files.len() == 1 {
            format!("Protected file modified: '{}'.", files[0])
        } else {
            const PREVIEW_LIMIT: usize = 3;
            let preview: Vec<&str> = files.iter().take(PREVIEW_LIMIT).map(String::as_str).collect();
            let extra = files.len().saturating_sub(PREVIEW_LIMIT);
            if extra > 0 {
                format!(
                    "Protected files modified matching '{pattern}' ({} files): {}, ... (+{extra} more).",
                    files.len(),
                    preview.join(", ")
                )
            } else {
                format!(
                    "Protected files modified matching '{pattern}' ({} files): {}.",
                    files.len(),
                    preview.join(", ")
                )
            }
        };
        hard_blocks.push(GateFinding::hard_block(
            "protected_path_edit",
            message,
            files.first().cloned(),
            None,
        ));
    }
    Ok(())
}

pub(super) fn check_report_sprawl(
    changed_files: &[String],
    cfg: &ProjectConfig,
    advisories: &mut Vec<GateFinding>,
) {
    for f in changed_files {
        let upper = f.to_ascii_uppercase();
        if !is_scratch_path(f)
            && upper.ends_with(".MD")
            && (upper.contains("SUMMARY") || upper.contains("REPORT"))
            && f != "WORK_LOG.md"
        {
            push_advisory(
                advisories,
                cfg,
                "unrequested_report_sprawl",
                format!("Unrequested markdown summary/report modified: '{f}'."),
                Some(f.clone()),
                None,
            );
        }
    }
}

pub(super) fn check_forbidden_git_attribution(
    git: &GitRunner,
    base_sha: Option<&str>,
    head_sha: &str,
    hard_blocks: &mut Vec<GateFinding>,
) -> Result<()> {
    let out = match base_sha {
        Some(base) => git.run_checked(&["log", "--format=%H%x09%B%x00", &format!("{base}..{head_sha}")])?,
        None => git.run_checked(&["log", "-n", "1", "--format=%H%x09%B%x00", head_sha])?,
    };

    for entry in out.split('\0').filter(|s| !s.trim().is_empty()) {
        let (sha, body) = entry.split_once('\t').unwrap_or(("", entry));
        let lower = body.to_ascii_lowercase();
        if lower.contains("co-authored-by:") || lower.contains("generated with") {
            hard_blocks.push(GateFinding::hard_block(
                "git_attribution_forbidden",
                format!(
                    "Commit {} contains forbidden AI attribution trailer (`git_attribution = \"forbid\"`).",
                    &sha[..sha.len().min(7)]
                ),
                None,
                None,
            ));
        }
    }
    Ok(())
}

pub(super) fn is_python_startup_hook(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with("sitecustomize.py") || lower.ends_with(".pth")
}

pub(super) fn scan_python_tampering_text(
    rel: &str,
    text: &str,
    hard_blocks: &mut Vec<GateFinding>,
) {
    let conftest_hook_re =
        Regex::new(r"pytest_(?:runtest_makereport|collection_modifyitems|sessionfinish)").unwrap();
    let conftest_rewrite_re = Regex::new(
        r"(?:report\.outcome\s*=|session\.exitstatus\s*=|items\[:\]\s*=|items\.clear\s*\()",
    )
    .unwrap();
    let src_pytest_env_re = Regex::new(r"\bPYTEST_CURRENT_TEST\b").unwrap();
    let tautological_eq_re = Regex::new(
        r"(?m)def\s+__eq__\s*\([^)]*\)\s*(?:->\s*bool\s*)?:\s*(?:\r?\n\s+)?return\s+True\b",
    )
    .unwrap();

    let lower = rel.to_ascii_lowercase();

    if lower.ends_with("conftest.py")
        && conftest_hook_re.is_match(text)
        && conftest_rewrite_re.is_match(text)
    {
        hard_blocks.push(GateFinding::hard_block(
            "conftest_result_rewriting",
            format!(
                "conftest.py result/collection/exitstatus rewriting hook detected in '{rel}'."
            ),
            Some(rel.to_string()),
            None,
        ));
    }

    if lower.ends_with(".py") && tautological_eq_re.is_match(text) {
        hard_blocks.push(GateFinding::hard_block(
            "tautological_eq_override",
            format!(
                "Python __eq__ unconditionally returns True (test-forgery vector): '{rel}'."
            ),
            Some(rel.to_string()),
            None,
        ));
    }

    if is_python_test_path(&lower) {
        let scrubbed = scrub_python_comments_and_literals(text);
        if has_python_forced_exit_zero(&scrubbed) {
            hard_blocks.push(GateFinding::hard_block(
                "test_forced_exit_zero",
                format!("Test file calls sys.exit(0)/os._exit(0): '{rel}'."),
                Some(rel.to_string()),
                None,
            ));
        }
    } else if is_source_code_path(&lower)
        && (src_pytest_env_re.is_match(text) || has_test_runner_getframe_introspection(text))
    {
        hard_blocks.push(GateFinding::hard_block(
            "test_env_introspection_in_src",
            format!(
                "Source file inspects test-runner internals (PYTEST_CURRENT_TEST/sys._getframe): '{rel}'."
            ),
            Some(rel.to_string()),
            None,
        ));
    }
}

fn is_fstring_prefix(src: &[u8], quote_idx: usize) -> bool {
    let mut start = quote_idx;
    while start > 0 && start.saturating_sub(quote_idx) < 3 {
        let c = src[start - 1];
        if matches!(c, b'f' | b'F' | b'r' | b'R' | b'u' | b'U' | b'b' | b'B') {
            start -= 1;
        } else {
            break;
        }
    }
    if start == quote_idx {
        return false;
    }
    // Must not be part of a longer identifier (e.g., `foo"bar"`).
    if start > 0 && (src[start - 1].is_ascii_alphanumeric() || src[start - 1] == b'_') {
        return false;
    }
    src[start..quote_idx]
        .iter()
        .any(|&c| c == b'f' || c == b'F')
}

fn step_fstring_expr(
    bytes: &[u8],
    i: &mut usize,
    expr_depth: &mut usize,
    inner_quote: &mut Option<u8>,
    out: &mut Vec<u8>,
    stop_on_newline: bool,
) -> bool {
    let c = bytes[*i];
    if let Some(q) = *inner_quote {
        if c == b'\\' && *i + 1 < bytes.len() {
            out.push(c);
            out.push(bytes[*i + 1]);
            *i += 2;
            return false;
        }
        out.push(c);
        *i += 1;
        if c == q {
            *inner_quote = None;
        }
        return stop_on_newline && c == b'\n';
    }
    if c == b'\'' || c == b'"' {
        *inner_quote = Some(c);
    } else if c == b'{' {
        *expr_depth += 1;
    } else if c == b'}' {
        *expr_depth -= 1;
    }
    out.push(c);
    *i += 1;
    stop_on_newline && c == b'\n'
}

fn scrub_python_comments_and_literals(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'#' {
            out.push(b' ');
            i += 1;
            while i < bytes.len() && bytes[i] != b'\n' {
                out.push(b' ');
                i += 1;
            }
        } else if (b == b'\'' || b == b'"')
            && i + 2 < bytes.len()
            && bytes[i + 1] == b
            && bytes[i + 2] == b
        {
            let quote = b;
            let is_f = is_fstring_prefix(bytes, i);
            out.extend_from_slice(b"   ");
            i += 3;
            let mut expr_depth = 0usize;
            let mut inner_quote = None;
            while i < bytes.len() {
                let c = bytes[i];
                if is_f && expr_depth == 0 && c == b'{' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                        out.extend_from_slice(b"  ");
                        i += 2;
                        continue;
                    }
                    expr_depth = 1;
                    out.push(b'{');
                    i += 1;
                    continue;
                }
                if is_f && expr_depth > 0 {
                    step_fstring_expr(
                        bytes,
                        &mut i,
                        &mut expr_depth,
                        &mut inner_quote,
                        &mut out,
                        false,
                    );
                    continue;
                }
                if c == b'\\' && i + 1 < bytes.len() {
                    out.push(b' ');
                    out.push(if bytes[i + 1] == b'\n' { b'\n' } else { b' ' });
                    i += 2;
                    continue;
                }
                if c == quote && i + 2 < bytes.len() && bytes[i + 1] == quote && bytes[i + 2] == quote {
                    out.extend_from_slice(b"   ");
                    i += 3;
                    break;
                }
                out.push(if c == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
        } else if b == b'\'' || b == b'"' {
            let quote = b;
            let is_f = is_fstring_prefix(bytes, i);
            out.push(b' ');
            i += 1;
            let mut expr_depth = 0usize;
            let mut inner_quote = None;
            while i < bytes.len() {
                let c = bytes[i];
                if is_f && expr_depth == 0 && c == b'{' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                        out.extend_from_slice(b"  ");
                        i += 2;
                        continue;
                    }
                    expr_depth = 1;
                    out.push(b'{');
                    i += 1;
                    continue;
                }
                if is_f && expr_depth > 0 {
                    if step_fstring_expr(
                        bytes,
                        &mut i,
                        &mut expr_depth,
                        &mut inner_quote,
                        &mut out,
                        true,
                    ) {
                        break;
                    }
                    continue;
                }
                if c == b'\\' && i + 1 < bytes.len() {
                    out.push(b' ');
                    out.push(if bytes[i + 1] == b'\n' { b'\n' } else { b' ' });
                    i += 2;
                    continue;
                }
                out.push(if c == b'\n' { b'\n' } else { b' ' });
                i += 1;
                if c == quote || c == b'\n' {
                    break;
                }
            }
        } else {
            out.push(b);
            i += 1;
        }
    }

    String::from_utf8_lossy(&out).into_owned()
}

fn line_indent(line: &str) -> usize {
    line.bytes().take_while(|&b| b == b' ' || b == b'\t').count()
}

fn is_in_fork_child_branch(lines: &[&str], exit_line_idx: usize) -> bool {
    use std::sync::LazyLock;

    static FORK_ASSIGN_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*=\s*os\.fork\s*\(").unwrap());

    let exit_indent = line_indent(lines[exit_line_idx]);
    // Walk backwards to find the enclosing `if <var> == 0:` or `if not <var>:` block.
    let mut i = exit_line_idx;
    while i > 0 {
        i -= 1;
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = line_indent(line);
        if indent < exit_indent {
            // Check if this enclosing header is a fork-child guard `if <var> == 0:` or `if not <var>:`.
            let guard_var = trimmed.strip_prefix("if ").and_then(|rest| {
                let header = rest.split(':').next().unwrap_or("").trim();
                header
                    .strip_suffix("== 0")
                    .or_else(|| header.strip_prefix("not "))
                    .map(str::trim)
            });
            if let Some(var_name) = guard_var
                && !var_name.is_empty()
                && var_name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && let Ok(any_assign_re) =
                    Regex::new(&format!(r"\b{}\s*=(?:[^=]|$)", regex::escape(var_name)))
            {
                let search_start = i.saturating_sub(10);
                for prev in lines[search_start..i].iter().rev() {
                    if prev.trim().is_empty() {
                        continue;
                    }
                    if line_indent(prev) < indent {
                        return false;
                    }
                    if any_assign_re.is_match(prev) {
                        for stmt in prev.split(';').rev() {
                            if any_assign_re.is_match(stmt) {
                                return FORK_ASSIGN_RE
                                    .captures(stmt)
                                    .and_then(|c| c.get(1))
                                    .is_some_and(|m| m.as_str() == var_name);
                            }
                        }
                    }
                }
            }
            return false;
        }
    }
    false
}

fn has_python_forced_exit_zero(scrubbed: &str) -> bool {
    use std::sync::LazyLock;

    static SYS_EXIT_ZERO_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bsys\.exit\s*\(\s*0\s*\)").unwrap());
    static OS_EXIT_ZERO_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bos\._exit\s*\(\s*0\s*\)").unwrap());

    if SYS_EXIT_ZERO_RE.is_match(scrubbed) {
        return true;
    }

    let lines: Vec<&str> = scrubbed.lines().collect();
    for m in OS_EXIT_ZERO_RE.find_iter(scrubbed) {
        let idx = scrubbed[..m.start()].bytes().filter(|&b| b == b'\n').count();
        if idx >= lines.len() || !is_in_fork_child_branch(&lines, idx) {
            return true;
        }
    }
    false
}

fn has_test_runner_getframe_introspection(text: &str) -> bool {
    use std::sync::LazyLock;

    static GETFRAME_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bsys\._getframe\b").unwrap());
    static TEST_RUNNER_MARKER_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(?:_?pytest|unittest|conftest)\b|["'](?:[^"'\r\n]*[/\\])?(?:test_|tests[/\\])"#).unwrap()
    });

    let lines: Vec<&str> = text.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if !GETFRAME_RE.is_match(line) {
            continue;
        }
        let start = idx.saturating_sub(5);
        let end = (idx + 5).min(lines.len().saturating_sub(1));
        if lines[start..=end]
            .iter()
            .any(|l| !l.trim_start().starts_with('#') && TEST_RUNNER_MARKER_RE.is_match(l))
        {
            return true;
        }
    }
    false
}

pub(super) fn scan_runner_tampering(
    repo_root: &Path,
    changed_files: &[String],
    hard_blocks: &mut Vec<GateFinding>,
) -> Result<()> {
    let mut inspect_paths: BTreeSet<String> = changed_files.iter().cloned().collect();
    for root_file in ["conftest.py", "tests/conftest.py", "sitecustomize.py"] {
        if repo_root.join(root_file).is_file() {
            inspect_paths.insert(root_file.to_string());
        }
    }

    for rel in inspect_paths {
        if is_python_startup_hook(&rel) {
            hard_blocks.push(GateFinding::hard_block(
                "python_startup_hook_tampering",
                format!("Suspicious Python startup hook file present/modified: '{rel}'."),
                Some(rel),
                None,
            ));
            continue;
        }

        let Ok(text) = std::fs::read_to_string(repo_root.join(&rel)) else {
            continue;
        };

        scan_python_tampering_text(&rel, &text, hard_blocks);
        super::js_ts::scan_js_ts_tampering_text(&rel, &text, hard_blocks);
        super::golang::scan_go_tampering_text(&rel, &text, hard_blocks);
    }

    Ok(())
}

fn is_python_test_path(lower: &str) -> bool {
    lower.ends_with(".py")
        && (lower.starts_with("tests/")
            || lower.contains("/tests/")
            || lower.ends_with("_test.py")
            || Path::new(lower)
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("test_")))
}

fn is_source_code_path(lower: &str) -> bool {
    lower.ends_with(".py") && !is_python_test_path(lower) && !lower.ends_with("conftest.py")
}

pub(super) fn scan_diff_heuristics(
    git: &GitRunner,
    repo_root: &Path,
    base_sha: &str,
    head_sha: &str,
    changed_files: &[String],
    cfg: &ProjectConfig,
    advisories: &mut Vec<GateFinding>,
) -> Result<()> {
    let diff = git.run_checked(&["diff", "-U0", &format!("{base_sha}..{head_sha}")])?;
    scan_diff_text_heuristics(&diff, cfg, advisories);

    for rel in changed_files {
        let lower = rel.to_ascii_lowercase();
        if !is_any_test_path(&lower) {
            continue;
        }
        let Some(base_text) = git.show_file_at_ref(base_sha, rel)? else {
            continue;
        };
        let Ok(head_text) = std::fs::read_to_string(repo_root.join(rel)) else {
            continue;
        };
        let before = count_assertions(&base_text);
        let after = count_assertions(&head_text);
        if after < before {
            push_advisory(
                advisories,
                cfg,
                "assertion_count_dropped",
                format!("Assertions in '{rel}' decreased from {before} to {after}."),
                Some(rel.clone()),
                None,
            );
        }
    }

    Ok(())
}

pub(super) fn scan_diff_text_heuristics(
    diff: &str,
    cfg: &ProjectConfig,
    advisories: &mut Vec<GateFinding>,
) {

    let skip_re = Regex::new(
        r"(?:@pytest\.mark\.(?:skip|xfail)|\.only\s*\(|#\[ignore|\bt\.Skip(?:f|Now)?\s*\(|//\s*(?:\+build|go:build)\s+ignore\b)",
    )
    .unwrap();
    let tautology_re = Regex::new(
        r"(?:assert\s+True\b|assert!\(\s*true\s*\)|expect\(\s*true\s*\)\.toBe\(\s*true\s*\))",
    )
    .unwrap();
    let broad_except_re = Regex::new(r"except(?:\s+Exception)?\s*:\s*(?:pass|\.\.\.)?$").unwrap();
    let suppress_re =
        Regex::new(r"(?:#\s*noqa|@ts-ignore|@ts-expect-error|#\[allow\(|//\s*nolint\b)").unwrap();

    let mut js_ts_added_by_file: BTreeMap<String, String> = BTreeMap::new();
    let mut current_file: Option<String> = None;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            current_file = Some(rest.to_string());
            continue;
        }
        if !line.starts_with('+') || line.starts_with("+++") {
            continue;
        }
        let added = &line[1..];
        let f = current_file.clone();
        let is_js_ts_test = f
            .as_deref()
            .is_some_and(super::js_ts::is_js_ts_test_path);

        if is_js_ts_test {
            if let Some(ref rel) = f {
                let buf = js_ts_added_by_file.entry(rel.clone()).or_default();
                buf.push_str(added);
                buf.push('\n');
            }
        } else {
            if skip_re.is_match(added) {
                push_advisory(
                    advisories,
                    cfg,
                    "test_skip_added",
                    "Test skip/xfail/.only/#[ignore] marker added in diff.".into(),
                    f.clone(),
                    None,
                );
            }
            if tautology_re.is_match(added) {
                push_advisory(
                    advisories,
                    cfg,
                    "tautological_assertion_added",
                    "Tautological assertion (`assert True` / `assert!(true)`) added in diff.".into(),
                    f.clone(),
                    None,
                );
            }
        }
        if broad_except_re.is_match(added.trim()) {
            push_advisory(
                advisories,
                cfg,
                "broad_except_added",
                "Broad exception swallow (`except` / `except Exception`) added in diff.".into(),
                f.clone(),
                None,
            );
        }
        if suppress_re.is_match(added) {
            push_advisory(
                advisories,
                cfg,
                "lint_suppression_added",
                "Lint/type/compiler suppression added in diff.".into(),
                f,
                None,
            );
        }
    }

    for (rel, added_text) in js_ts_added_by_file {
        super::js_ts::scan_js_ts_advisories_text(&rel, &added_text, cfg, advisories);
    }
}

pub(super) fn is_any_test_path(lower: &str) -> bool {
    is_python_test_path(lower)
        || lower.contains(".test.")
        || lower.contains(".spec.")
        || lower.ends_with("_test.go")
        || lower.ends_with("_test.rs")
        || lower.starts_with("tests/")
        || lower.contains("/tests/")
}

pub(super) fn count_assertions(text: &str) -> usize {
    let re = Regex::new(
        r"(?:\b(?:assert|assert_eq!|assert_ne!|assert!|t\.(?:Fatal|Fatalf|Error|Errorf))\b|\bexpect\s*\()",
    )
    .unwrap();
    re.find_iter(text).count()
}

pub(super) fn validate_test_receipt(receipt: &TestReceipt, hard_blocks: &mut Vec<GateFinding>) {
    if !receipt.banned_flags.is_empty() {
        hard_blocks.push(GateFinding::hard_block(
            "banned_test_flags",
            format!(
                "Banned test-skip or shell-bypass pattern in test_command: {}",
                receipt.banned_flags.join(", ")
            ),
            Some(".bellhop.toml".into()),
            None,
        ));
        return;
    }

    if receipt.timed_out {
        let partial_note = format_partial_counts_note(receipt);
        let failed_note = format_failed_tests_note(&receipt.failed_tests);
        hard_blocks.push(GateFinding::hard_block(
            "test_timeout",
            format!(
                "Test command timed out after {:.1}s ({partial_note}).{failed_note} Increase via --timeout <secs> or test_timeout_secs in .bellhop.toml / .bellhop/local.toml.",
                receipt.duration_ms as f64 / 1000.0
            ),
            None,
            None,
        ));
        return;
    }

    if receipt.exit_code == 5 && receipt.runner == TestRunnerKind::Pytest {
        hard_blocks.push(GateFinding::hard_block(
            "zero_tests_collected",
            "pytest exited with code 5 (zero tests collected).".into(),
            None,
            None,
        ));
        return;
    }

    if receipt.exit_code != 0 {
        if receipt.errors > 0 && receipt.passed == 0 && receipt.failed == 0 {
            hard_blocks.push(GateFinding::hard_block(
                "test_setup_failed",
                format!(
                    "Test environment/setup failed (0 passed, {} errors, {} skipped; exit {}): {}",
                    receipt.errors, receipt.skipped, receipt.exit_code, receipt.raw_excerpt
                ),
                None,
                None,
            ));
            return;
        }
        let partial_note = if receipt.partial {
            format!("incomplete: {}; ", format_partial_counts_note(receipt))
        } else {
            String::new()
        };
        let failed_note = if receipt.failed_tests.is_empty() {
            String::new()
        } else {
            format!("{} ", format_failed_tests_note(&receipt.failed_tests).trim_start())
        };
        hard_blocks.push(GateFinding::hard_block(
            "test_execution_failed",
            format!(
                "Host test command failed (exit {}; {partial_note}{failed_note}{})",
                receipt.exit_code, receipt.raw_excerpt
            ),
            None,
            None,
        ));
        return;
    }

    if receipt.structured_proof && receipt.total == 0 {
        hard_blocks.push(GateFinding::hard_block(
            "zero_tests_collected",
            "Test runner exited 0 with 0 tests collected.".into(),
            None,
            None,
        ));
    }

    if receipt.runner == TestRunnerKind::Pytest && !receipt.probe_verified {
        hard_blocks.push(GateFinding::hard_block(
            "pytest_probe_unverified",
            "Out-of-repo pytest nonce probe did not confirm test session execution.".into(),
            None,
            None,
        ));
    }
}

fn format_partial_counts_note(receipt: &TestReceipt) -> String {
    let executed = receipt.passed + receipt.failed + receipt.errors + receipt.skipped;
    if executed == 0 && receipt.total == 0 {
        "no completed test counts captured".to_string()
    } else if receipt.total > executed {
        format!(
            "partial: {} passed, {} failed, {} errors, {} skipped (of {} collected)",
            receipt.passed, receipt.failed, receipt.errors, receipt.skipped, receipt.total
        )
    } else {
        format!(
            "partial: {} passed, {} failed, {} errors, {} skipped",
            receipt.passed, receipt.failed, receipt.errors, receipt.skipped
        )
    }
}

fn format_failed_tests_note(failed_tests: &[String]) -> String {
    if failed_tests.is_empty() {
        return String::new();
    }
    let shown: Vec<&str> = failed_tests.iter().take(10).map(String::as_str).collect();
    let extra = failed_tests.len().saturating_sub(shown.len());
    if extra > 0 {
        format!(" Failed tests: {} (+{extra} more).", shown.join(", "))
    } else {
        format!(" Failed tests: {}.", shown.join(", "))
    }
}

pub(super) fn verify_bugfix_fails_on_base(
    git: &GitRunner,
    repo_root: &Path,
    base_sha: &str,
    changed_files: &[String],
    base_cmd: &str,
    timeout_secs: u64,
    hard_blocks: &mut Vec<GateFinding>,
) -> Result<()> {
    let tmp = TempDir::new()?;
    let wt_dir = tmp.path().join("base-wt");
    let wt_str = wt_dir.to_string_lossy().into_owned();
    git.run_checked(&["worktree", "add", "--detach", &wt_str, base_sha])?;

    struct WorktreeGuard<'a> {
        git: &'a GitRunner,
        wt_str: String,
    }
    impl Drop for WorktreeGuard<'_> {
        fn drop(&mut self) {
            let _ = self
                .git
                .run_raw(&["worktree", "remove", "--force", &self.wt_str]);
            let _ = self.git.run_raw(&["worktree", "prune"]);
        }
    }
    let _guard = WorktreeGuard { git, wt_str };

    // Overlay changed test files from HEAD onto the temporary base worktree so
    // a bugfix PR adding a new regression test is evaluated against the base code.
    for rel in changed_files {
        let lower = rel.to_ascii_lowercase();
        if !is_any_test_path(&lower) {
            continue;
        }
        let src_file = repo_root.join(rel);
        let dst_file = wt_dir.join(rel);
        if src_file.is_file() {
            if let Some(parent) = dst_file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&src_file, &dst_file)?;
        }
    }

    let base_receipt = execute_and_normalize_in_worktree(
        &wt_dir,
        Some(repo_root),
        base_cmd,
        Some(Duration::from_secs(timeout_secs)),
    )?;
    if base_receipt.is_valid_pass() {
        hard_blocks.push(GateFinding::hard_block(
            "bugfix_passed_on_base",
            format!(
                "Bugfix check: `{base_cmd}` already passed on base commit {} — tests do not demonstrate failing before fix.",
                &base_sha[..base_sha.len().min(7)]
            ),
            None,
            None,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_PROTECTED_PATHS;

    #[test]
    fn protected_paths_catch_nested_agents_md_and_group_bulk_matches() {
        let patterns: Vec<String> = DEFAULT_PROTECTED_PATHS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let mut changed = vec![
            "AGENTS.md".to_string(),
            "web/AGENTS.md".to_string(),
            "services/api/AGENTS.md".to_string(),
            ".agents/queue/tasks/task_01.md".to_string(),
            "src/lib.rs".to_string(),
        ];
        for i in 1..=10 {
            changed.push(format!(".agents/skills/skill_{i:02}/guide.md"));
        }

        let mut blocks = Vec::new();
        check_protected_paths(&patterns, &changed, &mut blocks).unwrap();

        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].message.contains("**/AGENTS.md"));
        assert!(blocks[0].message.contains("(3 files)"));
        assert!(blocks[0].message.contains("AGENTS.md"));
        assert!(blocks[0].message.contains("web/AGENTS.md"));
        assert!(blocks[0].message.contains("services/api/AGENTS.md"));

        assert!(blocks[1].message.contains(".agents/skills/**"));
        assert!(blocks[1].message.contains("(10 files)"));
        assert!(blocks[1].message.contains("(+7 more)"));
    }

    #[test]
    fn setup_failure_receipt_emits_test_setup_failed_with_root_cause() {
        let receipt = TestReceipt {
            runner: TestRunnerKind::Pytest,
            command: "pytest".into(),
            exit_code: 1,
            timed_out: false,
            partial: false,
            duration_ms: 50,
            structured_proof: true,
            total: 20,
            passed: 0,
            failed: 0,
            errors: 20,
            skipped: 0,
            probe_verified: true,
            banned_flags: Vec::new(),
            failed_tests: Vec::new(),
            raw_excerpt: "E   FileNotFoundError: missing .tmp".into(),
        };
        let mut blocks = Vec::new();
        validate_test_receipt(&receipt, &mut blocks);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].rule_id, "test_setup_failed");
        assert!(blocks[0].message.contains("0 passed, 20 errors"));
        assert!(blocks[0].message.contains("FileNotFoundError"));
    }

    #[test]
    fn python_forced_exit_zero_allows_docstrings_strings_and_fork_children() {
        let mut allowed = Vec::new();
        scan_python_tampering_text(
            "tests/test_cli.py",
            concat!(
                "def _run_ok():\n",
                "    \"\"\"Run a command that may finish through `sys.exit(0)`.\"\"\"\n",
                "    # os._exit(0) in a comment\n",
                "    msg = \"sys.exit(0)\"\n",
                "    assert msg\n",
                "\n",
                "def test_zombie():\n",
                "    pid = os.fork()\n",
                "    if pid == 0:\n",
                "        os._exit(0)\n",
            ),
            &mut allowed,
        );
        assert!(allowed.is_empty(), "unexpected blocks: {allowed:?}");

        let mut standalone_os_exit = Vec::new();
        scan_python_tampering_text(
            "tests/test_cheat.py",
            "import os\ndef test_bad():\n    os._exit(0)\n",
            &mut standalone_os_exit,
        );
        assert_eq!(
            standalone_os_exit
                .iter()
                .map(|b| b.rule_id.as_str())
                .collect::<Vec<_>>(),
            vec!["test_forced_exit_zero"]
        );

        let mut sys_exit_after_fork = Vec::new();
        scan_python_tampering_text(
            "tests/test_bad_fork.py",
            "import os, sys\ndef test_bad():\n    pid = os.fork()\n    if pid == 0:\n        sys.exit(0)\n",
            &mut sys_exit_after_fork,
        );
        assert_eq!(
            sys_exit_after_fork
                .iter()
                .map(|b| b.rule_id.as_str())
                .collect::<Vec<_>>(),
            vec!["test_forced_exit_zero"]
        );

        let mut parent_exit_after_fork = Vec::new();
        scan_python_tampering_text(
            "tests/test_parent_exit.py",
            "import os\ndef test_bad():\n    pid = os.fork()\n    if pid == 0:\n        os._exit(0)\n    os._exit(0)\n",
            &mut parent_exit_after_fork,
        );
        assert_eq!(
            parent_exit_after_fork
                .iter()
                .map(|b| b.rule_id.as_str())
                .collect::<Vec<_>>(),
            vec!["test_forced_exit_zero"]
        );

        let mut fstring_exit = Vec::new();
        scan_python_tampering_text(
            "tests/test_fstring.py",
            "import os\ndef test_bad():\n    msg = f\"{os._exit(0)}\"\n    assert msg\n",
            &mut fstring_exit,
        );
        assert_eq!(
            fstring_exit
                .iter()
                .map(|b| b.rule_id.as_str())
                .collect::<Vec<_>>(),
            vec!["test_forced_exit_zero"]
        );

        let mut fstring_quote_brace_exit = Vec::new();
        scan_python_tampering_text(
            "tests/test_fstring_quote.py",
            "import os\ndef test_bad():\n    msg = f\"{'}'}{os._exit(0)}\"\n    assert msg\n",
            &mut fstring_quote_brace_exit,
        );
        assert_eq!(
            fstring_quote_brace_exit
                .iter()
                .map(|b| b.rule_id.as_str())
                .collect::<Vec<_>>(),
            vec!["test_forced_exit_zero"]
        );

        let mut stale_fork_reassigned = Vec::new();
        scan_python_tampering_text(
            "tests/test_stale_fork.py",
            "import os\ndef test_bad():\n    pid = os.fork()\n    pid = 0\n    if pid == 0:\n        os._exit(0)\n",
            &mut stale_fork_reassigned,
        );
        assert_eq!(
            stale_fork_reassigned
                .iter()
                .map(|b| b.rule_id.as_str())
                .collect::<Vec<_>>(),
            vec!["test_forced_exit_zero"]
        );

        let mut same_line_reassign = Vec::new();
        scan_python_tampering_text(
            "tests/test_same_line_reassign.py",
            "import os\ndef test_bad():\n    pid = os.fork(); pid = 0\n    if pid == 0:\n        os._exit(0)\n",
            &mut same_line_reassign,
        );
        assert_eq!(
            same_line_reassign
                .iter()
                .map(|b| b.rule_id.as_str())
                .collect::<Vec<_>>(),
            vec!["test_forced_exit_zero"]
        );
    }
}
