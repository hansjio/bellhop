//! Declarative custom rules engine (`[[custom_rules]]` in `.bellhop.toml`).

use std::collections::BTreeSet;

use globset::{Glob, GlobSet, GlobSetBuilder};
use regex::{Regex, RegexBuilder};

use crate::config::{
    CustomRuleConfig, CustomRuleMatchScope, CustomRuleSeverity, MAX_CUSTOM_RULE_REGEX_SIZE_BYTES,
    ProjectConfig,
};
use crate::{BellhopError, Result};

use super::{GateFinding, RuleTier};

/// Maximum unified diff size (8 MiB) evaluated by `AddedLines` custom rules.
pub const MAX_CUSTOM_RULE_DIFF_BYTES: usize = 8 * 1024 * 1024;
/// Maximum findings emitted per custom rule in a single `verify` run.
pub const MAX_FINDINGS_PER_RULE: usize = 50;

struct CompiledCustomRule<'a> {
    cfg: &'a CustomRuleConfig,
    regex: Regex,
    include: Option<GlobSet>,
    exclude: Option<GlobSet>,
}

impl<'a> CompiledCustomRule<'a> {
    fn compile(cfg: &'a CustomRuleConfig) -> Result<Self> {
        let regex = RegexBuilder::new(&cfg.pattern)
            .size_limit(MAX_CUSTOM_RULE_REGEX_SIZE_BYTES)
            .dfa_size_limit(MAX_CUSTOM_RULE_REGEX_SIZE_BYTES)
            .build()
            .map_err(|e| {
                BellhopError::Config(format!(
                    "Invalid regex pattern for custom rule '{}': {e}",
                    cfg.rule_id
                ))
            })?;

        let include = build_globset(&cfg.include, &cfg.rule_id)?;
        let exclude = build_globset(&cfg.exclude, &cfg.rule_id)?;

        Ok(Self {
            cfg,
            regex,
            include,
            exclude,
        })
    }

    fn matches_path(&self, posix_path: &str) -> bool {
        if let Some(ref ex) = self.exclude
            && ex.is_match(posix_path)
        {
            return false;
        }
        match self.include {
            Some(ref inc) => inc.is_match(posix_path),
            None => true,
        }
    }
}

fn build_globset(patterns: &[String], rule_id: &str) -> Result<Option<GlobSet>> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let mut builder = GlobSetBuilder::new();
    for pat in patterns {
        let glob = Glob::new(pat).map_err(|e| {
            BellhopError::Config(format!("Invalid glob '{pat}' in custom rule '{rule_id}': {e}"))
        })?;
        builder.add(glob);
    }
    let set = builder.build().map_err(|e| {
        BellhopError::Config(format!(
            "Failed to build glob set for custom rule '{rule_id}': {e}"
        ))
    })?;
    Ok(Some(set))
}

struct ParsedAddedLine<'a> {
    file: String,
    line: usize,
    text: &'a str,
}

struct ParsedDiff<'a> {
    paths: BTreeSet<String>,
    added_lines: Vec<ParsedAddedLine<'a>>,
}

fn parse_unified_diff<'a>(unified_diff: &'a str) -> ParsedDiff<'a> {
    let mut paths = BTreeSet::new();
    let mut added_lines = Vec::new();
    let mut current_file: Option<String> = None;
    let mut next_new_line: usize = 0;
    let mut remaining_old: usize = 0;
    let mut remaining_new: usize = 0;

    for raw_line in unified_diff.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if remaining_old > 0 || remaining_new > 0 {
            if let Some(added) = line.strip_prefix('+') {
                if let Some(ref file) = current_file {
                    added_lines.push(ParsedAddedLine {
                        file: file.clone(),
                        line: next_new_line.max(1),
                        text: added,
                    });
                }
                next_new_line = next_new_line.saturating_add(1);
                remaining_new = remaining_new.saturating_sub(1);
            } else if line.starts_with('-') {
                remaining_old = remaining_old.saturating_sub(1);
            } else if line.starts_with(' ') {
                next_new_line = next_new_line.saturating_add(1);
                remaining_old = remaining_old.saturating_sub(1);
                remaining_new = remaining_new.saturating_sub(1);
            } else if line.starts_with("\\ No newline at end of file") {
                continue;
            } else {
                // Unexpected non-hunk line; reset hunk counters and fall through to header parsing.
                remaining_old = 0;
                remaining_new = 0;
            }
            if remaining_old > 0 || remaining_new > 0 || line.starts_with(['+', '-', ' ']) {
                continue;
            }
        }

        if let Some(rest) = line.strip_prefix("diff --git ") {
            current_file = None;
            if let Some((a_part, b_part)) = rest.rsplit_once(" b/") {
                let b_norm = b_part.trim().replace('\\', "/");
                if !b_norm.is_empty() {
                    paths.insert(b_norm.clone());
                    current_file = Some(b_norm);
                }
                if let Some(a_norm) = a_part.trim().strip_prefix("a/") {
                    let a_clean = a_norm.replace('\\', "/");
                    if !a_clean.is_empty() {
                        paths.insert(a_clean);
                    }
                }
            }
            continue;
        }
        if let Some(a_path) = line.strip_prefix("--- ") {
            if let Some(rel) = a_path.strip_prefix("a/") {
                let norm = rel.trim().replace('\\', "/");
                if !norm.is_empty() {
                    paths.insert(norm);
                }
            }
            continue;
        }
        if let Some(b_path) = line.strip_prefix("+++ ") {
            if b_path.trim() == "/dev/null" {
                current_file = None;
            } else if let Some(rel) = b_path.strip_prefix("b/") {
                let norm = rel.trim().replace('\\', "/");
                if !norm.is_empty() {
                    paths.insert(norm.clone());
                    current_file = Some(norm);
                }
            }
            continue;
        }
        if line.starts_with("@@ ")
            && let Some((old_count, new_start, new_count)) = parse_hunk_header(line)
        {
            remaining_old = old_count;
            next_new_line = new_start;
            remaining_new = new_count;
        }
    }

    ParsedDiff { paths, added_lines }
}

fn parse_hunk_header(header: &str) -> Option<(usize, usize, usize)> {
    let after_at = header.strip_prefix("@@ -")?;
    let space_pos = after_at.find(' ')?;
    let old_part = &after_at[..space_pos];
    let old_count = match old_part.split_once(',') {
        Some((_, cnt)) => cnt.parse::<usize>().ok()?,
        None => 1,
    };

    let after_plus = after_at[space_pos + 1..].strip_prefix('+')?;
    let end_pos = after_plus
        .find(|c: char| !c.is_ascii_digit() && c != ',')
        .unwrap_or(after_plus.len());
    let new_part = &after_plus[..end_pos];
    let (new_start, new_count) = match new_part.split_once(',') {
        Some((start, cnt)) => (start.parse::<usize>().ok()?, cnt.parse::<usize>().ok()?),
        None => (new_part.parse::<usize>().ok()?, 1),
    };
    Some((old_count, new_start, new_count))
}

/// Evaluate declarative `[[custom_rules]]` against normalized `changed_files` and `-U0` `unified_diff`.
pub(super) fn evaluate_custom_rules_on_diff(
    rules: &[CustomRuleConfig],
    changed_files: &[String],
    unified_diff: &str,
    cfg: &ProjectConfig,
    hard_blocks: &mut Vec<GateFinding>,
    advisories: &mut Vec<GateFinding>,
) -> Result<()> {
    if rules.is_empty() {
        return Ok(());
    }

    let has_added_lines_rule = rules
        .iter()
        .any(|r| r.match_scope == CustomRuleMatchScope::AddedLines);
    if has_added_lines_rule && unified_diff.len() > MAX_CUSTOM_RULE_DIFF_BYTES {
        return Err(BellhopError::Config(format!(
            "Unified diff size ({} bytes) exceeds custom-rule evaluation limit ({MAX_CUSTOM_RULE_DIFF_BYTES} bytes); cannot safely evaluate [[custom_rules]].",
            unified_diff.len()
        )));
    }

    let compiled: Vec<CompiledCustomRule<'_>> = rules
        .iter()
        .map(CompiledCustomRule::compile)
        .collect::<Result<Vec<_>>>()?;

    let parsed = if has_added_lines_rule {
        parse_unified_diff(unified_diff)
    } else {
        ParsedDiff {
            paths: BTreeSet::new(),
            added_lines: Vec::new(),
        }
    };
    let mut all_paths: BTreeSet<String> = parsed.paths;
    for f in changed_files {
        let norm = f.replace('\\', "/");
        if !norm.is_empty() {
            all_paths.insert(norm);
        }
    }

    for rule in compiled {
        let is_muted = rule.cfg.severity == CustomRuleSeverity::Advisory
            && cfg
                .muted_advisories
                .iter()
                .any(|m| m == &rule.cfg.rule_id);
        if is_muted {
            continue;
        }

        let tier = match rule.cfg.severity {
            CustomRuleSeverity::Advisory => RuleTier::Tier2Advisory,
            CustomRuleSeverity::HardBlock => RuleTier::Tier1HardBlock,
        };
        let target = match rule.cfg.severity {
            CustomRuleSeverity::Advisory => &mut *advisories,
            CustomRuleSeverity::HardBlock => &mut *hard_blocks,
        };

        let mut emitted = 0usize;
        let mut seen_locations: BTreeSet<(Option<String>, Option<usize>)> = BTreeSet::new();
        match rule.cfg.match_scope {
            CustomRuleMatchScope::ChangedPaths => {
                for path in &all_paths {
                    if emitted >= MAX_FINDINGS_PER_RULE {
                        break;
                    }
                    if rule.matches_path(path)
                        && rule.regex.is_match(path)
                        && seen_locations.insert((Some(path.clone()), None))
                    {
                        target.push(GateFinding::custom(
                            rule.cfg.rule_id.clone(),
                            tier,
                            rule.cfg.message.trim().to_string(),
                            Some(path.clone()),
                            None,
                            rule.cfg.remediation.trim().to_string(),
                        ));
                        emitted += 1;
                    }
                }
            }
            CustomRuleMatchScope::AddedLines => {
                for entry in &parsed.added_lines {
                    if emitted >= MAX_FINDINGS_PER_RULE {
                        break;
                    }
                    if rule.matches_path(&entry.file)
                        && rule.regex.is_match(entry.text)
                        && seen_locations.insert((Some(entry.file.clone()), Some(entry.line)))
                    {
                        target.push(GateFinding::custom(
                            rule.cfg.rule_id.clone(),
                            tier,
                            rule.cfg.message.trim().to_string(),
                            Some(entry.file.clone()),
                            Some(entry.line),
                            rule.cfg.remediation.trim().to_string(),
                        ));
                        emitted += 1;
                    }
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, severity: CustomRuleSeverity, scope: CustomRuleMatchScope, pat: &str) -> CustomRuleConfig {
        CustomRuleConfig {
            rule_id: id.to_string(),
            severity,
            match_scope: scope,
            include: Vec::new(),
            exclude: Vec::new(),
            pattern: pat.to_string(),
            message: format!("Matched {id}"),
            remediation: format!("Fix {id}"),
        }
    }

    #[test]
    fn added_lines_preserves_exact_line_numbers_and_respects_include_exclude() {
        let mut r = rule(
            "custom.no_print",
            CustomRuleSeverity::Advisory,
            CustomRuleMatchScope::AddedLines,
            r"\bprint\s*\(",
        );
        r.include = vec!["src/**/*.py".into()];
        r.exclude = vec!["src/generated/**".into()];

        let diff = "\
diff --git a/src/app.py b/src/app.py
index 1111111..2222222 100644
--- a/src/app.py
+++ b/src/app.py
@@ -10,0 +11,2 @@
+x = 1
+print('debug')
diff --git a/src/generated/out.py b/src/generated/out.py
index 1111111..2222222 100644
--- a/src/generated/out.py
+++ b/src/generated/out.py
@@ -1,0 +1,1 @@
+print('ignored')
";
        let cfg = ProjectConfig::default();
        let mut hard = Vec::new();
        let mut adv = Vec::new();
        evaluate_custom_rules_on_diff(
            &[r],
            &["src/app.py".into(), "src/generated/out.py".into()],
            diff,
            &cfg,
            &mut hard,
            &mut adv,
        )
        .unwrap();

        assert!(hard.is_empty());
        assert_eq!(adv.len(), 1);
        assert_eq!(adv[0].rule_id, "custom.no_print");
        assert_eq!(adv[0].file.as_deref(), Some("src/app.py"));
        assert_eq!(adv[0].line, Some(12));
        assert_eq!(adv[0].remediation, "Fix custom.no_print");
    }

    #[test]
    fn changed_paths_matches_deletions_and_hard_blocks_cannot_be_muted() {
        let mut r_adv = rule(
            "custom.muted_adv",
            CustomRuleSeverity::Advisory,
            CustomRuleMatchScope::ChangedPaths,
            r"\.txt$",
        );
        r_adv.include = vec!["docs/**".into()];
        let r_block = rule(
            "custom.prod_env",
            CustomRuleSeverity::HardBlock,
            CustomRuleMatchScope::ChangedPaths,
            r"(^|/)\.env\.prod$",
        );

        let diff = "\
diff --git a/.env.prod b/.env.prod
deleted file mode 100644
--- a/.env.prod
+++ /dev/null
@@ -1 +0,0 @@
-SECRET=1
";
        let cfg = ProjectConfig {
            muted_advisories: vec!["custom.muted_adv".into(), "custom.prod_env".into()],
            ..Default::default()
        };

        let mut hard = Vec::new();
        let mut adv = Vec::new();
        evaluate_custom_rules_on_diff(
            &[r_adv, r_block],
            &["docs/notes.txt".into(), ".env.prod".into()],
            diff,
            &cfg,
            &mut hard,
            &mut adv,
        )
        .unwrap();

        assert!(adv.is_empty(), "muted advisory should be suppressed");
        assert_eq!(hard.len(), 1, "hard_block must never be muted");
        assert_eq!(hard[0].rule_id, "custom.prod_env");
        assert_eq!(hard[0].file.as_deref(), Some(".env.prod"));
        assert_eq!(hard[0].line, None);
    }

    #[test]
    fn fails_closed_when_diff_exceeds_size_limit() {
        let r = rule(
            "custom.any",
            CustomRuleSeverity::HardBlock,
            CustomRuleMatchScope::AddedLines,
            "foo",
        );
        let huge = "a".repeat(MAX_CUSTOM_RULE_DIFF_BYTES + 1);
        let cfg = ProjectConfig::default();
        let mut hard = Vec::new();
        let mut adv = Vec::new();
        let err = evaluate_custom_rules_on_diff(&[r], &[], &huge, &cfg, &mut hard, &mut adv)
            .unwrap_err();
        assert!(err.to_string().contains("exceeds custom-rule evaluation limit"));
    }

    #[test]
    fn added_line_starting_with_double_plus_is_not_misparsed_as_header() {
        let r = rule(
            "custom.ban_marker",
            CustomRuleSeverity::HardBlock,
            CustomRuleMatchScope::AddedLines,
            "BANNED",
        );
        let diff = "\
diff --git a/src/doc.md b/src/doc.md
index 1111111..2222222 100644
--- a/src/doc.md
+++ b/src/doc.md
@@ -4,0 +5,2 @@
+++ BANNED
+normal BANNED
";
        let cfg = ProjectConfig::default();
        let mut hard = Vec::new();
        let mut adv = Vec::new();
        evaluate_custom_rules_on_diff(&[r], &["src/doc.md".into()], diff, &cfg, &mut hard, &mut adv)
            .unwrap();
        assert_eq!(hard.len(), 2);
        assert_eq!(hard[0].file.as_deref(), Some("src/doc.md"));
        assert_eq!(hard[0].line, Some(5));
        assert_eq!(hard[1].line, Some(6));
    }
}
