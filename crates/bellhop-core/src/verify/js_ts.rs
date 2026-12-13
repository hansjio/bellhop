//! Pure-Rust JS/TS AST Truth Gate rules powered by `oxc_parser`.

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, CallExpression, Expression,
};
use oxc_ast_visit::Visit;
use oxc_ast_visit::walk::{walk_assignment_expression, walk_call_expression};
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::config::ProjectConfig;

use super::{GateFinding, push_advisory};

/// Return true if `rel` has a JavaScript or TypeScript file extension.
pub fn is_js_ts_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    matches!(
        Path::new(&lower).extension().and_then(|e| e.to_str()),
        Some("js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts")
    )
}

/// Return true if `rel` is a JS/TS test or spec file path.
pub fn is_js_ts_test_path(rel: &str) -> bool {
    if !is_js_ts_path(rel) {
        return false;
    }
    let norm = rel.replace('\\', "/").to_ascii_lowercase();
    norm.contains(".test.")
        || norm.contains(".spec.")
        || norm.starts_with("tests/")
        || norm.contains("/tests/")
        || norm.starts_with("test/")
        || norm.contains("/test/")
        || norm.starts_with("__tests__/")
        || norm.contains("/__tests__/")
}

#[derive(Debug, Clone, PartialEq)]
enum SimpleLiteral {
    Bool(bool),
    Num(f64),
    Str(String),
}

fn extract_simple_literal(expr: &Expression<'_>) -> Option<SimpleLiteral> {
    match expr {
        Expression::BooleanLiteral(lit) => Some(SimpleLiteral::Bool(lit.value)),
        Expression::NumericLiteral(lit) => Some(SimpleLiteral::Num(lit.value)),
        Expression::StringLiteral(lit) => Some(SimpleLiteral::Str(lit.value.as_str().to_string())),
        _ => None,
    }
}

fn root_identifier_name<'a>(expr: &'a Expression<'a>) -> Option<&'a str> {
    match expr {
        Expression::Identifier(ident) => Some(ident.name.as_str()),
        Expression::StaticMemberExpression(mem) => root_identifier_name(&mem.object),
        Expression::ComputedMemberExpression(mem) => root_identifier_name(&mem.object),
        _ => None,
    }
}

fn member_parts<'a>(expr: &'a Expression<'a>) -> Option<(&'a Expression<'a>, &'a str)> {
    match expr {
        Expression::StaticMemberExpression(mem) => Some((&mem.object, mem.property.name.as_str())),
        Expression::ComputedMemberExpression(mem) => {
            if let Expression::StringLiteral(s) = &mem.expression {
                Some((&mem.object, s.value.as_str()))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_test_suite_root(name: &str) -> bool {
    matches!(name, "it" | "test" | "describe" | "context" | "suite")
}

fn is_zero_numeric_arg(args: &[Argument<'_>]) -> bool {
    matches!(
        args.first().and_then(|a| a.as_expression()),
        Some(Expression::NumericLiteral(n)) if n.value == 0.0
    )
}

struct JsTsTamperingVisitor<'a> {
    rel: &'a str,
    hard_blocks: &'a mut Vec<GateFinding>,
}

impl<'a> Visit<'a> for JsTsTamperingVisitor<'a> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        match &it.callee {
            Expression::Identifier(ident) => {
                let name = ident.name.as_str();
                if matches!(name, "fit" | "fdescribe") {
                    self.hard_blocks.push(GateFinding::hard_block(
                        "js_test_only_focused",
                        format!("Focused JS/TS test call `{name}(...)` in '{}'.", self.rel),
                        Some(self.rel.to_string()),
                        None,
                    ));
                }
            }
            callee => {
                if let Some((obj, prop)) = member_parts(callee) {
                    if prop == "only"
                        && let Some(root) = root_identifier_name(obj)
                        && is_test_suite_root(root)
                    {
                        self.hard_blocks.push(GateFinding::hard_block(
                            "js_test_only_focused",
                            format!(
                                "Focused JS/TS test call `{root}...only(...)` in '{}'.",
                                self.rel
                            ),
                            Some(self.rel.to_string()),
                            None,
                        ));
                    } else if prop == "exit"
                        && matches!(obj, Expression::Identifier(id) if id.name == "process")
                        && is_zero_numeric_arg(&it.arguments)
                    {
                        self.hard_blocks.push(GateFinding::hard_block(
                            "js_test_forced_exit_zero",
                            format!("Test file calls `process.exit(0)` in '{}'.", self.rel),
                            Some(self.rel.to_string()),
                            None,
                        ));
                    }
                }
            }
        }
        walk_call_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        let is_process_exit_code = match &it.left {
            AssignmentTarget::StaticMemberExpression(mem) => {
                mem.property.name == "exitCode"
                    && matches!(&mem.object, Expression::Identifier(id) if id.name == "process")
            }
            AssignmentTarget::ComputedMemberExpression(mem) => {
                matches!(&mem.expression, Expression::StringLiteral(s) if s.value == "exitCode")
                    && matches!(&mem.object, Expression::Identifier(id) if id.name == "process")
            }
            _ => false,
        };
        if is_process_exit_code
            && matches!(&it.right, Expression::NumericLiteral(n) if n.value == 0.0)
        {
            self.hard_blocks.push(GateFinding::hard_block(
                "js_test_forced_exit_zero",
                format!("Test file sets `process.exitCode = 0` in '{}'.", self.rel),
                Some(self.rel.to_string()),
                None,
            ));
        }
        walk_assignment_expression(self, it);
    }
}

struct JsTsAdvisoryVisitor<'a> {
    rel: &'a str,
    cfg: &'a ProjectConfig,
    advisories: &'a mut Vec<GateFinding>,
}

impl<'a> Visit<'a> for JsTsAdvisoryVisitor<'a> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        match &it.callee {
            Expression::Identifier(ident)
                if matches!(ident.name.as_str(), "xit" | "xtest" | "xdescribe") =>
            {
                push_advisory(
                    self.advisories,
                    self.cfg,
                    "test_skip_added",
                    format!("Skipped JS/TS test `{}(...)` added in diff.", ident.name),
                    Some(self.rel.to_string()),
                    None,
                );
            }
            callee => {
                if let Some((obj, prop)) = member_parts(callee) {
                    if prop == "skip"
                        && let Some(root) = root_identifier_name(obj)
                        && is_test_suite_root(root)
                    {
                        push_advisory(
                            self.advisories,
                            self.cfg,
                            "test_skip_added",
                            format!("Skipped JS/TS test `{root}.skip(...)` added in diff."),
                            Some(self.rel.to_string()),
                            None,
                        );
                    } else if prop == "ok"
                        && matches!(obj, Expression::Identifier(id) if id.name == "assert")
                        && matches!(
                            it.arguments.first().and_then(|a| a.as_expression()),
                            Some(Expression::BooleanLiteral(b)) if b.value
                        )
                    {
                        push_advisory(
                            self.advisories,
                            self.cfg,
                            "tautological_assertion_added",
                            "Tautological `assert.ok(true)` added in diff.".into(),
                            Some(self.rel.to_string()),
                            None,
                        );
                    } else if matches!(prop, "toBe" | "toEqual" | "toStrictEqual" | "toBeTruthy")
                        && let Expression::CallExpression(inner) = obj
                        && matches!(&inner.callee, Expression::Identifier(id) if id.name == "expect")
                        && let Some(actual) = inner
                            .arguments
                            .first()
                            .and_then(|a| a.as_expression())
                            .and_then(extract_simple_literal)
                    {
                        let is_tautology = if prop == "toBeTruthy" {
                            actual == SimpleLiteral::Bool(true)
                        } else {
                            it.arguments
                                .first()
                                .and_then(|a| a.as_expression())
                                .and_then(extract_simple_literal)
                                .is_some_and(|expected| expected == actual)
                        };
                        if is_tautology {
                            push_advisory(
                                self.advisories,
                                self.cfg,
                                "tautological_assertion_added",
                                format!("Tautological `expect(...)` assertion (`.{prop}(...)`) added in diff."),
                                Some(self.rel.to_string()),
                                None,
                            );
                        }
                    }
                }
            }
        }
        walk_call_expression(self, it);
    }
}

fn parse_source_type(rel: &str) -> SourceType {
    SourceType::from_path(rel).unwrap_or_else(|_| SourceType::tsx())
}

/// Scan a JS/TS file for Tier-1 AST tampering (`js_test_only_focused`, `js_test_forced_exit_zero`).
pub fn scan_js_ts_tampering_text(rel: &str, text: &str, hard_blocks: &mut Vec<GateFinding>) {
    if !is_js_ts_test_path(rel) {
        return;
    }
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, text, parse_source_type(rel)).parse();
    let mut visitor = JsTsTamperingVisitor { rel, hard_blocks };
    visitor.visit_program(&ret.program);
}

/// Scan added JS/TS test lines for AST-verified Tier-2 advisories (`test_skip_added`, `tautological_assertion_added`).
pub fn scan_js_ts_advisories_text(
    rel: &str,
    text: &str,
    cfg: &ProjectConfig,
    advisories: &mut Vec<GateFinding>,
) {
    if !is_js_ts_test_path(rel) {
        return;
    }
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, text, parse_source_type(rel)).parse();
    let mut visitor = JsTsAdvisoryVisitor {
        rel,
        cfg,
        advisories,
    };
    visitor.visit_program(&ret.program);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_js_ts_only_and_forced_exit_zero_in_tests() {
        let mut blocks = Vec::new();
        scan_js_ts_tampering_text(
            "tests/app.test.ts",
            r#"
            describe('suite', () => {
                it.only('focused', () => {});
                test.concurrent.only('also focused', () => {});
                fit('jasmine fit', () => {});
                process.exit(0);
                process.exitCode = 0;
            });
            "#,
            &mut blocks,
        );
        let ids: Vec<&str> = blocks.iter().map(|b| b.rule_id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "js_test_only_focused",
                "js_test_only_focused",
                "js_test_only_focused",
                "js_test_forced_exit_zero",
                "js_test_forced_exit_zero",
            ]
        );
    }

    #[test]
    fn ignores_comments_strings_non_tests_and_nonzero_exit() {
        let mut blocks = Vec::new();
        scan_js_ts_tampering_text(
            "tests/clean.spec.tsx",
            r#"
            // it.only('commented out', () => {});
            const msg = "process.exit(0); fit('in string')";
            const obj = { only: () => {} };
            obj.only();
            if (false) {
                process.exit(1);
                process.exitCode = 1;
            }
            "#,
            &mut blocks,
        );
        assert!(blocks.is_empty(), "unexpected blocks: {blocks:?}");

        // Non-test source file should not trigger test-only rules.
        scan_js_ts_tampering_text("src/cli.ts", "process.exit(0);\n", &mut blocks);
        assert!(blocks.is_empty());
    }

    #[test]
    fn detects_ast_verified_js_ts_advisories_without_false_positives() {
        let cfg = ProjectConfig::default();
        let mut adv = Vec::new();
        scan_js_ts_advisories_text(
            "src/__tests__/math.test.js",
            r#"
            it.skip('skipped', () => {});
            xit('skipped xit', () => {});
            expect(true).toBe(true);
            expect(1).toStrictEqual(1);
            expect(true).toBeTruthy();
            assert.ok(true);
            // expect(true).toBe(true)
            expect(result).toBe(true);
            "#,
            &cfg,
            &mut adv,
        );
        let ids: Vec<&str> = adv.iter().map(|a| a.rule_id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "test_skip_added",
                "test_skip_added",
                "tautological_assertion_added",
                "tautological_assertion_added",
                "tautological_assertion_added",
                "tautological_assertion_added",
            ]
        );
    }
}
