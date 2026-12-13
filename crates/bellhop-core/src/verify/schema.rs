//! Versioned Draft 2020-12 JSON Schema for `bellhop-ai verify --json` (`VerifyReport` v1).

use serde_json::{Value, json};

/// Current machine-readable contract version for `bellhop-ai verify --json`.
pub const VERIFY_JSON_SCHEMA_VERSION: u32 = 1;

/// Canonical `$schema` URI emitted in `VerifyReport` v1 JSON outputs.
pub const VERIFY_JSON_SCHEMA_ID: &str =
    "https://raw.githubusercontent.com/hansjio/bellhop/main/schemas/verify-report.v1.schema.json";

/// Build the Draft 2020-12 JSON Schema for [`super::VerifyReport`] v1.
pub fn build_verify_report_schema_v1() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": VERIFY_JSON_SCHEMA_ID,
        "title": "Bellhop VerifyReport v1",
        "description": "Versioned machine-readable output contract for `bellhop-ai verify --json`.",
        "type": "object",
        "additionalProperties": false,
        "required": [
            "$schema",
            "schema_version",
            "tool_version",
            "status",
            "exit_code",
            "verification_complete",
            "headline",
            "repo_root",
            "branch",
            "verified_in_clean_worktree",
            "rules_only",
            "head_sha",
            "base_sha",
            "changed_files",
            "dirty_files",
            "hard_blocks",
            "advisories",
            "test_receipt",
            "human_review_focus",
            "not_checked",
            "unverified_reason"
        ],
        "properties": {
            "$schema": {
                "type": "string",
                "format": "uri",
                "description": "Canonical URI of the VerifyReport JSON Schema."
            },
            "schema_version": {
                "type": "integer",
                "const": VERIFY_JSON_SCHEMA_VERSION,
                "description": "Integer contract version for `verify --json`."
            },
            "tool_version": {
                "type": "string",
                "description": "Bellhop package version that produced this report."
            },
            "status": {
                "type": "string",
                "enum": ["PASSED", "BLOCKED", "UNVERIFIED"],
                "description": "Overall Truth Gate verdict (never prints SAFE TO MERGE)."
            },
            "exit_code": {
                "type": "integer",
                "enum": [0, 2],
                "description": "Process exit code associated with this verdict (0 for PASSED/UNVERIFIED, 2 for BLOCKED)."
            },
            "verification_complete": {
                "type": "boolean",
                "description": "True only when status is PASSED, --rules-only was not used, and a valid test receipt passed."
            },
            "headline": {
                "type": "string",
                "description": "Human-readable one-line summary of the Truth Gate outcome."
            },
            "repo_root": {
                "type": "string",
                "description": "Resolved repository root path."
            },
            "branch": {
                "type": ["string", "null"],
                "description": "Current Git branch name, or null if detached HEAD."
            },
            "verified_in_clean_worktree": {
                "type": "boolean",
                "description": "Whether verification executed inside an isolated temporary detached worktree."
            },
            "rules_only": {
                "type": "boolean",
                "description": "Whether --rules-only mode skipped test execution."
            },
            "head_sha": {
                "type": "string",
                "description": "Resolved HEAD commit SHA."
            },
            "base_sha": {
                "type": ["string", "null"],
                "description": "Resolved base commit SHA used for diff checks, or null if none."
            },
            "changed_files": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Repository-relative paths changed relative to base_sha plus dirty files."
            },
            "dirty_files": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Uncommitted working-tree paths outside scratch directories."
            },
            "hard_blocks": {
                "type": "array",
                "items": { "$ref": "#/$defs/GateFinding" },
                "description": "Tier-1 deterministic hard-block findings."
            },
            "advisories": {
                "type": "array",
                "items": { "$ref": "#/$defs/GateFinding" },
                "description": "Tier-2 non-blocking advisory findings."
            },
            "test_receipt": {
                "oneOf": [
                    { "$ref": "#/$defs/TestReceipt" },
                    { "type": "null" }
                ],
                "description": "Normalized host test-execution receipt, or null if tests were not run."
            },
            "human_review_focus": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Targeted human diff-review cues."
            },
            "not_checked": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Explicit list of surfaces not verified by deterministic checks."
            },
            "unverified_reason": {
                "type": ["string", "null"],
                "description": "Human-TTY override reason when status is UNVERIFIED, otherwise null."
            }
        },
        "$defs": {
            "GateFinding": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                    "rule_id",
                    "tier",
                    "severity",
                    "message",
                    "file",
                    "line",
                    "remediation"
                ],
                "properties": {
                    "rule_id": {
                        "type": "string",
                        "description": "Stable Truth Gate rule identifier (inspectable via `bellhop-ai explain <rule_id>`)."
                    },
                    "tier": {
                        "type": "string",
                        "enum": ["tier1_hard_block", "tier2_advisory"]
                    },
                    "severity": {
                        "type": "string",
                        "enum": ["error", "warning"]
                    },
                    "message": {
                        "type": "string"
                    },
                    "file": {
                        "type": ["string", "null"]
                    },
                    "line": {
                        "type": ["integer", "null"],
                        "minimum": 1
                    },
                    "remediation": {
                        "type": "string",
                        "description": "Actionable remediation guidance for resolving this finding."
                    }
                }
            },
            "TestReceipt": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                    "runner",
                    "command",
                    "exit_code",
                    "timed_out",
                    "partial",
                    "duration_ms",
                    "structured_proof",
                    "total",
                    "passed",
                    "failed",
                    "errors",
                    "skipped",
                    "probe_verified",
                    "banned_flags",
                    "raw_excerpt"
                ],
                "properties": {
                    "runner": {
                        "type": "string",
                        "enum": [
                            "pytest",
                            "vitest",
                            "jest",
                            "go_test",
                            "cargo_nextest",
                            "cargo_test",
                            "generic"
                        ]
                    },
                    "command": { "type": "string" },
                    "exit_code": { "type": "integer" },
                    "timed_out": { "type": "boolean" },
                    "partial": { "type": "boolean" },
                    "duration_ms": { "type": "integer", "minimum": 0 },
                    "structured_proof": { "type": "boolean" },
                    "total": { "type": "integer", "minimum": 0 },
                    "passed": { "type": "integer", "minimum": 0 },
                    "failed": { "type": "integer", "minimum": 0 },
                    "errors": { "type": "integer", "minimum": 0 },
                    "skipped": { "type": "integer", "minimum": 0 },
                    "probe_verified": { "type": "boolean" },
                    "banned_flags": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "failed_tests": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "raw_excerpt": { "type": "string" }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_normalizer::{TestReceipt, TestRunnerKind};
    use crate::verify::{GateFinding, VerifyReport, VerifyStatus};
    use std::path::PathBuf;

    fn assert_matches_object_schema(val: &Value, obj_schema: &Value, defs: &Value) {
        let obj = val.as_object().expect("expected JSON object");
        let props = obj_schema["properties"].as_object().expect("properties");
        let required = obj_schema["required"].as_array().expect("required");

        for req in required {
            let key = req.as_str().expect("required key string");
            assert!(obj.contains_key(key), "missing required key '{key}'");
        }
        if obj_schema["additionalProperties"].as_bool() == Some(false) {
            for key in obj.keys() {
                assert!(
                    props.contains_key(key),
                    "unexpected additional property '{key}'"
                );
            }
        }
        for (key, field_val) in obj {
            let prop_schema = &props[key];
            assert_matches_field_schema(key, field_val, prop_schema, defs);
        }
    }

    fn assert_matches_field_schema(key: &str, val: &Value, schema: &Value, defs: &Value) {
        if let Some(ref_path) = schema.get("$ref").and_then(Value::as_str) {
            let def_name = ref_path.strip_prefix("#/$defs/").expect("local $ref");
            assert_matches_object_schema(val, &defs[def_name], defs);
            return;
        }
        if let Some(one_of) = schema.get("oneOf").and_then(Value::as_array) {
            if val.is_null() {
                assert!(one_of.iter().any(|s| s["type"] == "null"));
            } else {
                let ref_schema = one_of
                    .iter()
                    .find(|s| s.get("$ref").is_some())
                    .expect("object branch in oneOf");
                assert_matches_field_schema(key, val, ref_schema, defs);
            }
            return;
        }
        if let Some(const_val) = schema.get("const") {
            assert_eq!(val, const_val, "const mismatch on '{key}'");
        }
        if let Some(enum_vals) = schema.get("enum").and_then(Value::as_array) {
            assert!(
                enum_vals.contains(val),
                "value {val} for '{key}' not in enum {enum_vals:?}"
            );
        }
        match &schema["type"] {
            Value::String(t) => assert_type(key, val, t, schema, defs),
            Value::Array(types) => {
                let matched = types.iter().filter_map(Value::as_str).any(|t| match t {
                    "null" => val.is_null(),
                    "string" => val.is_string(),
                    "integer" => val.is_i64() || val.is_u64(),
                    "boolean" => val.is_boolean(),
                    _ => false,
                });
                assert!(matched, "value {val} for '{key}' did not match {types:?}");
                if (val.is_i64() || val.is_u64())
                    && let Some(min) = schema.get("minimum").and_then(Value::as_i64)
                {
                    let n = val.as_i64().unwrap_or(i64::MAX);
                    assert!(n >= min, "integer '{key}' ({n}) < minimum {min}");
                }
            }
            _ => panic!("missing type for '{key}'"),
        }
    }

    fn assert_type(key: &str, val: &Value, ty: &str, schema: &Value, defs: &Value) {
        match ty {
            "string" => assert!(val.is_string(), "'{key}' must be string"),
            "integer" => {
                assert!(val.is_i64() || val.is_u64(), "'{key}' must be integer");
                if let Some(min) = schema.get("minimum").and_then(Value::as_i64) {
                    let n = val.as_i64().unwrap_or(i64::MAX);
                    assert!(n >= min, "integer '{key}' ({n}) < minimum {min}");
                }
            }
            "boolean" => assert!(val.is_boolean(), "'{key}' must be boolean"),
            "array" => {
                let arr = val.as_array().unwrap_or_else(|| panic!("'{key}' must be array"));
                let item_schema = &schema["items"];
                for item in arr {
                    assert_matches_field_schema(key, item, item_schema, defs);
                }
            }
            other => panic!("unexpected type '{other}' for '{key}'"),
        }
    }

    #[test]
    fn checked_in_schema_file_matches_builder() {
        let schema_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/verify-report.v1.schema.json");
        let raw = std::fs::read_to_string(&schema_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", schema_path.display()));
        let on_disk: Value = serde_json::from_str(&raw).expect("valid JSON schema on disk");
        let generated = build_verify_report_schema_v1();
        assert_eq!(on_disk, generated);
    }

    #[test]
    fn verify_report_variants_conform_to_v1_schema() {
        let schema = build_verify_report_schema_v1();
        let defs = &schema["$defs"];

        let passed_with_receipt = VerifyReport {
            schema: VERIFY_JSON_SCHEMA_ID.to_string(),
            schema_version: VERIFY_JSON_SCHEMA_VERSION,
            tool_version: "0.3.1".to_string(),
            status: VerifyStatus::Passed,
            exit_code: 0,
            verification_complete: true,
            headline: "Checks passed".into(),
            repo_root: PathBuf::from("."),
            branch: Some("main".into()),
            verified_in_clean_worktree: false,
            rules_only: false,
            head_sha: "abc1234".into(),
            base_sha: Some("def5678".into()),
            changed_files: vec!["src/lib.rs".into()],
            dirty_files: vec![],
            hard_blocks: vec![],
            advisories: vec![GateFinding::advisory(
                "test_skip_added",
                "skip added".into(),
                Some("tests/a.rs".into()),
                Some(4),
            )],
            test_receipt: Some(TestReceipt {
                runner: TestRunnerKind::CargoTest,
                command: "cargo test".into(),
                exit_code: 0,
                timed_out: false,
                partial: false,
                duration_ms: 120,
                structured_proof: true,
                total: 3,
                passed: 3,
                failed: 0,
                errors: 0,
                skipped: 0,
                probe_verified: true,
                banned_flags: vec![],
                failed_tests: vec![],
                raw_excerpt: "ok".into(),
            }),
            human_review_focus: vec![],
            not_checked: vec!["Business logic".into()],
            unverified_reason: None,
        };
        assert_matches_object_schema(
            &serde_json::to_value(&passed_with_receipt).unwrap(),
            &schema,
            defs,
        );

        let blocked_rules_only = VerifyReport {
            status: VerifyStatus::Blocked,
            exit_code: 2,
            verification_complete: false,
            rules_only: true,
            branch: None,
            base_sha: None,
            hard_blocks: vec![
                GateFinding::hard_block(
                    "test_forced_exit_zero",
                    "exit 0".into(),
                    Some("tests/test_a.py".into()),
                    None,
                ),
                GateFinding::custom(
                    "custom.forbid_unwrap".into(),
                    crate::verify::RuleTier::Tier1HardBlock,
                    "Unwrap banned.".into(),
                    Some("src/lib.rs".into()),
                    Some(2),
                    "Use `?` instead.".into(),
                ),
            ],
            test_receipt: None,
            ..passed_with_receipt.clone()
        };
        assert_matches_object_schema(
            &serde_json::to_value(&blocked_rules_only).unwrap(),
            &schema,
            defs,
        );

        let unverified = VerifyReport {
            status: VerifyStatus::Unverified,
            exit_code: 0,
            verification_complete: false,
            unverified_reason: Some("Emergency hotfix".into()),
            test_receipt: Some(TestReceipt {
                failed_tests: vec!["test_one".into()],
                exit_code: 1,
                failed: 1,
                passed: 0,
                ..passed_with_receipt.test_receipt.unwrap()
            }),
            ..passed_with_receipt
        };
        assert_matches_object_schema(&serde_json::to_value(&unverified).unwrap(), &schema, defs);
    }
}
