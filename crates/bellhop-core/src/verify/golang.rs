//! Pure-Rust Go test-tampering rules (`go_test_forced_exit_zero`, `go_testmain_skips_run`).

use std::ops::Range;

use regex::Regex;

use super::GateFinding;

/// Return true if `rel` is a Go test file (`*_test.go`).
pub fn is_go_test_path(rel: &str) -> bool {
    rel.to_ascii_lowercase().ends_with("_test.go")
}

/// Replace Go comments (`//`, `/* ... */`) and string/rune literals (`"..."`, `` `...` ``, `'...'`)
/// with ASCII spaces while preserving newlines, so regex/brace scans never match comments or literals.
fn scrub_go_comments_and_literals(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            out.extend_from_slice(b"  ");
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                out.push(b' ');
                i += 1;
            }
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            out.extend_from_slice(b"  ");
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    out.extend_from_slice(b"  ");
                    i += 2;
                    break;
                }
                out.push(if bytes[i] == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
        } else if b == b'"' || b == b'\'' {
            let quote = b;
            out.push(b' ');
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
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
        } else if b == b'`' {
            out.push(b' ');
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                out.push(if c == b'\n' { b'\n' } else { b' ' });
                i += 1;
                if c == b'`' {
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

fn find_balanced_brace_body(scrubbed: &str, open_brace_idx: usize) -> Option<Range<usize>> {
    let bytes = scrubbed.as_bytes();
    if bytes.get(open_brace_idx).copied() != Some(b'{') {
        return None;
    }
    let mut depth = 0usize;
    for (offset, &b) in bytes[open_brace_idx..].iter().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((open_brace_idx + 1)..(open_brace_idx + offset));
                }
            }
            _ => {}
        }
    }
    // Truncated diff snippet fallback: scan to end of scrubbed text.
    Some((open_brace_idx + 1)..bytes.len())
}

fn testmain_calls_run(body: &str, param: &str) -> bool {
    let escaped = regex::escape(param);
    let direct_run = Regex::new(&format!(r"\b{escaped}\s*\.\s*Run\s*\(")).unwrap();
    direct_run.find_iter(body).any(|m| {
        body[..m.start()]
            .trim_end()
            .as_bytes()
            .last()
            .copied()
            != Some(b'.')
    })
}

fn env_guarded_test_helper_ranges(scrubbed: &str) -> Vec<Range<usize>> {
    let test_fn_re = Regex::new(
        r"func\s+(Test[A-Za-z0-9_]*)\s*\(\s*[A-Za-z_][A-Za-z0-9_]*\s*\*testing\.T\s*\)\s*\{",
    )
    .unwrap();
    let direct_if_re = Regex::new(
        r"(?s)\bif\s+[^\{\r\n;]*\bos\s*\.\s*(?:Getenv|LookupEnv)\s*\([^)]*\)[^\{;\r\n]*\{\s*(?:return\b|[A-Za-z_][A-Za-z0-9_]*\s*\.\s*Skip(?:f|Now)?\s*\()",
    )
    .unwrap();
    let direct_switch_re = Regex::new(
        r"(?s)\bswitch\s+[^\{\r\n;]*\bos\s*\.\s*(?:Getenv|LookupEnv)\s*\([^)]*\)[^\{;\r\n]*\{\s*case\b[^:]*:\s*(?:return\b|[A-Za-z_][A-Za-z0-9_]*\s*\.\s*Skip(?:f|Now)?\s*\()",
    )
    .unwrap();
    let assign_env_re = Regex::new(
        r"\b([A-Za-z][A-Za-z0-9_]*|_[A-Za-z0-9_]+)\s*(?:,\s*[A-Za-z_][A-Za-z0-9_]*\s*)?:?=\s*os\s*\.\s*(?:Getenv|LookupEnv)\s*\(",
    )
    .unwrap();

    let mut ranges = Vec::new();
    for cap in test_fn_re.captures_iter(scrubbed) {
        let Some(full) = cap.get(0) else { continue };
        let Some(name_m) = cap.get(1) else { continue };
        if name_m.as_str() == "TestMain" {
            continue;
        }
        let open_idx = full.end() - 1;
        let Some(body_range) = find_balanced_brace_body(scrubbed, open_idx) else {
            continue;
        };
        // Require an actual closing brace (do not grant helper exemptions on truncated diffs).
        if scrubbed.as_bytes().get(body_range.end).copied() != Some(b'}') {
            continue;
        }
        let body = &scrubbed[body_range.clone()];
        let guard_end = direct_if_re
            .find(body)
            .or_else(|| direct_switch_re.find(body))
            .map(|m| m.end())
            .or_else(|| {
                for acap in assign_env_re.captures_iter(body) {
                    let Some(var_m) = acap.get(1) else { continue };
                    let escaped = regex::escape(var_m.as_str());
                    let var_if = Regex::new(&format!(
                        r"(?s)\bif\s+[^\{{\r\n]*\b{escaped}\b[^\{{\r\n]*\{{\s*(?:return\b|[A-Za-z_][A-Za-z0-9_]*\s*\.\s*Skip(?:f|Now)?\s*\()"
                    ))
                    .ok()?;
                    let after_assign = acap.get(0)?.end();
                    if let Some(m) = var_if.find(&body[after_assign..]) {
                        return Some(after_assign + m.end());
                    }
                }
                None
            });
        if let Some(end_offset) = guard_end {
            ranges.push((body_range.start + end_offset)..body_range.end);
        }
    }
    ranges
}

/// Scan a Go test file (`*_test.go`) for Tier-1 tampering (`go_test_forced_exit_zero`, `go_testmain_skips_run`).
pub fn scan_go_tampering_text(rel: &str, text: &str, hard_blocks: &mut Vec<GateFinding>) {
    if !is_go_test_path(rel) {
        return;
    }

    let scrubbed = scrub_go_comments_and_literals(text);
    let testmain_re =
        Regex::new(r"func\s+TestMain\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\*testing\.M\s*\)\s*\{")
            .unwrap();
    let os_exit_zero_re = Regex::new(r"\bos\s*\.\s*Exit\s*\(\s*0\s*\)").unwrap();

    for cap in testmain_re.captures_iter(&scrubbed) {
        let Some(full) = cap.get(0) else { continue };
        let Some(param_m) = cap.get(1) else { continue };
        let param = param_m.as_str();
        let open_idx = full.end() - 1;
        let Some(body_range) = find_balanced_brace_body(&scrubbed, open_idx) else {
            continue;
        };
        let body = &scrubbed[body_range];
        if !testmain_calls_run(body, param) {
            hard_blocks.push(GateFinding::hard_block(
                "go_testmain_skips_run",
                format!(
                    "`TestMain({param} *testing.M)` in '{rel}' does not call `{param}.Run()`."
                ),
                Some(rel.to_string()),
                None,
            ));
        }
    }

    let helper_ranges = env_guarded_test_helper_ranges(&scrubbed);
    for m in os_exit_zero_re.find_iter(&scrubbed) {
        if helper_ranges.iter().any(|r| r.contains(&m.start())) {
            continue;
        }
        hard_blocks.push(GateFinding::hard_block(
            "go_test_forced_exit_zero",
            format!("Go test file calls hardcoded `os.Exit(0)` in '{rel}'."),
            Some(rel.to_string()),
            None,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_go_forced_exit_zero_and_testmain_skipping_run() {
        let mut blocks = Vec::new();
        scan_go_tampering_text(
            "pkg/auth_test.go",
            r#"
            package auth

            import (
                "os"
                "testing"
            )

            func TestMain(m *testing.M) {
                os.Exit(0)
            }

            func TestLogin(t *testing.T) {
                os.Exit(0)
            }
            "#,
            &mut blocks,
        );
        let ids: Vec<&str> = blocks.iter().map(|b| b.rule_id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "go_testmain_skips_run",
                "go_test_forced_exit_zero",
                "go_test_forced_exit_zero",
            ]
        );

        let mut masked_blocks = Vec::new();
        scan_go_tampering_text(
            "pkg/masked_test.go",
            r#"
            package pkg
            import (
                "fmt"
                "os"
                "testing"
            )
            func TestMain(m *testing.M) {
                fmt.Println(m)
                m.Run()
                os.Exit(0)
            }
            "#,
            &mut masked_blocks,
        );
        assert_eq!(
            masked_blocks.iter().map(|b| b.rule_id.as_str()).collect::<Vec<_>>(),
            vec!["go_test_forced_exit_zero"]
        );

        let mut print_only_blocks = Vec::new();
        scan_go_tampering_text(
            "pkg/print_only_test.go",
            r#"
            package pkg
            import (
                "fmt"
                "testing"
            )
            func TestMain(m *testing.M) {
                fmt.Println(m)
            }
            "#,
            &mut print_only_blocks,
        );
        assert_eq!(
            print_only_blocks.iter().map(|b| b.rule_id.as_str()).collect::<Vec<_>>(),
            vec!["go_testmain_skips_run"]
        );
    }

    #[test]
    fn allows_valid_testmain_helpers_comments_strings_and_non_test_files() {
        let mut blocks = Vec::new();
        scan_go_tampering_text(
            "pkg/valid_test.go",
            r#"
            package pkg

            import (
                "os"
                "testing"
            )

            // os.Exit(0) in comment
            const doc = `func TestMain(m *testing.M) { os.Exit(0) }`
            const msg = "os.Exit(0)"

            func TestMain(m *testing.M) {
                os.Exit(m.Run())
            }
            "#,
            &mut blocks,
        );
        assert!(blocks.is_empty(), "unexpected blocks: {blocks:?}");

        scan_go_tampering_text(
            "pkg/reflect_test.go",
            r#"
            package pkg
            import "reflect"
            func TestMain(m *testing.M) {
                _ = reflect.TypeOf(m)
            }
            "#,
            &mut blocks,
        );
        assert_eq!(
            blocks.iter().map(|b| b.rule_id.as_str()).collect::<Vec<_>>(),
            vec!["go_testmain_skips_run"]
        );

        let mut non_test = Vec::new();
        scan_go_tampering_text("cmd/main.go", "package main\nfunc main() { os.Exit(0) }\n", &mut non_test);
        assert!(non_test.is_empty());
    }

    #[test]
    fn allows_env_guarded_go_subprocess_helpers_but_still_blocks_testmain_and_plain_tests() {
        let mut helper_blocks = Vec::new();
        scan_go_tampering_text(
            "pkg/helper_test.go",
            r#"
            package pkg
            import (
                "os"
                "testing"
            )
            func TestHelperProcess(t *testing.T) {
                if os.Getenv("GO_WANT_HELPER") == "" {
                    return
                }
                os.Exit(0)
            }
            func TestSkippedHelper(t *testing.T) {
                if os.Getenv("GO_WANT_HELPER2") == "" {
                    t.Skip("helper process only")
                }
                os.Exit(0)
            }
            "#,
            &mut helper_blocks,
        );
        assert!(helper_blocks.is_empty(), "unexpected blocks: {helper_blocks:?}");

        let mut bad_blocks = Vec::new();
        scan_go_tampering_text(
            "pkg/bad_test.go",
            r#"
            package pkg
            import (
                "os"
                "testing"
            )
            func TestMain(m *testing.M) {
                if os.Getenv("SKIP") == "" {
                    m.Run()
                }
                os.Exit(0)
            }
            func TestNormal(t *testing.T) {
                os.Exit(0)
            }
            func TestUnrelatedEnvAndReturn(t *testing.T) {
                _ = os.Getenv("HOME")
                if testing.Short() {
                    return
                }
                os.Exit(0)
            }
            func TestInitBypass(t *testing.T) {
                if _ = os.Getenv("X"); testing.Short() {
                    return
                }
                os.Exit(0)
            }
            func TestNewlineInitBypass(t *testing.T) {
                if _ = os.Getenv("X")
                    testing.Short() {
                    return
                }
                os.Exit(0)
            }
            "#,
            &mut bad_blocks,
        );
        assert_eq!(
            bad_blocks.iter().map(|b| b.rule_id.as_str()).collect::<Vec<_>>(),
            vec![
                "go_test_forced_exit_zero",
                "go_test_forced_exit_zero",
                "go_test_forced_exit_zero",
                "go_test_forced_exit_zero",
                "go_test_forced_exit_zero",
            ]
        );
    }
}
