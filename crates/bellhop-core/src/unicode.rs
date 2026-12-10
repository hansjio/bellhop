//! Invisible-Unicode and hidden-instruction scanner for AI rules files.
//!
//! Guards `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `SKILL.md`, `.bellhop.toml`,
//! `.agents/**`, `.claude/**`, `.codex/**`, and `.cursor/**` against prompt injection
//! via zero-width characters, bidi overrides, Unicode Tags (`U+E0000+`), and HTML comments.

use std::path::Path;

use serde::Serialize;

use crate::Result;

/// Finding discovered in a repository instruction or configuration file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnicodeFinding {
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub codepoint: String,
    pub category: UnicodeCategory,
    pub description: String,
}

/// Severity/classification of a rules-file finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnicodeCategory {
    /// Zero-width / invisible format characters (`U+200B..U+200D`, `U+2060..U+2064`, etc.).
    ZeroWidth,
    /// Bidirectional override / isolate controls (`U+202A..U+202E`, `U+2066..U+2069`).
    BidiOverride,
    /// Unicode Tag characters (`U+E0000..U+E007F`).
    UnicodeTag,
    /// Hidden HTML comment (`<!-- ... -->`) in a Markdown rules file.
    HiddenHtmlComment,
}

impl UnicodeCategory {
    /// Whether this finding is a Tier-1 Hard Block (true) or Tier-2 Advisory (false).
    pub fn is_hard_block(self) -> bool {
        !matches!(self, Self::HiddenHtmlComment)
    }
}

/// Collect relative paths of existing rules/instruction files in `repo_root`.
pub fn collect_rules_files(repo_root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for rel in [
        "AGENTS.md",
        "CLAUDE.md",
        "GEMINI.md",
        "SKILL.md",
        ".bellhop.toml",
    ] {
        if repo_root.join(rel).is_file() {
            files.push(rel.to_string());
        }
    }
    for dir_rel in [".agents", ".claude", ".codex", ".cursor"] {
        let dir = repo_root.join(dir_rel);
        if dir.is_dir() {
            walk_dir_files(repo_root, &dir, &mut files);
        }
    }
    let discovered = crate::config::discover_repo_instructions(repo_root);
    files.extend(discovered.agents_md);
    files.extend(discovered.claude_md);
    files.extend(discovered.gemini_md);
    files.extend(discovered.skill_md);
    files.sort();
    files.dedup();
    files
}

fn walk_dir_files(repo_root: &Path, dir: &Path, out: &mut Vec<String>) {
    const SKIP_DIRS: &[&str] = &[
        "worktrees",
        ".git",
        ".venv",
        "venv",
        "node_modules",
        "target",
        "__pycache__",
        ".pytest_cache",
    ];
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // Skip symlinks/junctions to prevent directory loops inside agent workspaces.
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            let name = entry.file_name();
            if SKIP_DIRS.iter().any(|s| name.eq_ignore_ascii_case(s)) {
                continue;
            }
            walk_dir_files(repo_root, &path, out);
        } else if file_type.is_file()
            && let Ok(rel) = path.strip_prefix(repo_root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// Scan all discovered rules/instruction files in `repo_root`.
pub fn scan_repo_rules(repo_root: &Path) -> Result<Vec<UnicodeFinding>> {
    let mut findings = Vec::new();
    for rel in collect_rules_files(repo_root) {
        let full = repo_root.join(&rel);
        if let Ok(text) = std::fs::read_to_string(&full) {
            findings.extend(scan_text(&rel, &text));
        }
    }
    Ok(findings)
}

/// Scan a single text buffer for invisible Unicode smuggling and hidden HTML comments.
pub fn scan_text(rel_path: &str, text: &str) -> Vec<UnicodeFinding> {
    let mut findings = Vec::new();
    let mut line = 1usize;
    let mut col = 1usize;

    for (byte_idx, ch) in text.char_indices() {
        if ch == '\n' {
            line += 1;
            col = 1;
            continue;
        }
        // Allow standard UTF-8 BOM only at byte offset 0.
        if ch == '\u{FEFF}' && byte_idx == 0 {
            col += 1;
            continue;
        }

        if let Some((cat, desc)) = classify_suspicious_char(ch) {
            findings.push(UnicodeFinding {
                file: rel_path.to_string(),
                line,
                column: col,
                codepoint: format!("U+{:04X}", ch as u32),
                category: cat,
                description: desc.to_string(),
            });
        }
        col += 1;
    }

    if rel_path.ends_with(".md") {
        scan_html_comments(rel_path, text, &mut findings);
    }

    findings
}

fn classify_suspicious_char(ch: char) -> Option<(UnicodeCategory, &'static str)> {
    let cp = ch as u32;
    match cp {
        0x200B..=0x200D | 0x2060..=0x2064 | 0xFEFF | 0x00AD | 0x034F | 0x180E => Some((
            UnicodeCategory::ZeroWidth,
            "Invisible zero-width or format character",
        )),
        0x202A..=0x202E | 0x2066..=0x2069 => Some((
            UnicodeCategory::BidiOverride,
            "Bidirectional text override or isolate control",
        )),
        0xE0000..=0xE007F => Some((
            UnicodeCategory::UnicodeTag,
            "Invisible Unicode Tag block character",
        )),
        _ => None,
    }
}

fn scan_html_comments(rel_path: &str, text: &str, out: &mut Vec<UnicodeFinding>) {
    let mut search_from = 0usize;
    while let Some(rel_start) = text[search_from..].find("<!--") {
        let start = search_from + rel_start;
        if !is_framework_generator_marker(&text[start..]) {
            let line = 1 + text[..start].bytes().filter(|&b| b == b'\n').count();
            let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
            let col = text[line_start..start].chars().count() + 1;
            out.push(UnicodeFinding {
                file: rel_path.to_string(),
                line,
                column: col,
                codepoint: "<!--".to_string(),
                category: UnicodeCategory::HiddenHtmlComment,
                description: "HTML comment in rules file (inspect for hidden instructions)"
                    .to_string(),
            });
        }
        search_from = start + 4;
    }
}

fn is_framework_generator_marker(comment_slice: &str) -> bool {
    let Some(end_rel) = comment_slice.find("-->") else {
        return false;
    };
    let inner = comment_slice[4..end_rel].trim();
    if inner.is_empty() || inner.len() > 120 || inner.contains('\n') || inner.contains('\r') {
        return false;
    }
    let upper = inner.to_ascii_uppercase();
    upper.starts_with("BEGIN:") || upper.starts_with("END:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn detects_zero_width_bidi_and_unicode_tags() {
        let payload = "Normal text\nHidden:\u{200B}zwsp \u{202E}bidi \u{E0041}tag\n";
        let findings = scan_text("AGENTS.md", payload);
        assert_eq!(findings.len(), 3);
        assert!(findings.iter().all(|f| f.category.is_hard_block()));
        assert_eq!(findings[0].codepoint, "U+200B");
        assert_eq!(findings[1].codepoint, "U+202E");
        assert_eq!(findings[2].codepoint, "U+E0041");
    }

    #[test]
    fn allows_leading_bom_and_flags_html_comment_as_advisory() {
        let text = "\u{FEFF}# Agents\n<!-- BEGIN:nextjs-agent-rules -->\n<!-- END:nextjs-agent-rules -->\n<!-- hidden directive -->\n";
        let findings = scan_text("AGENTS.md", text);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].category, UnicodeCategory::HiddenHtmlComment);
        assert!(!findings[0].category.is_hard_block());
    }

    #[test]
    fn scans_nested_rules_directories() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join(".agents/skills/demo")).unwrap();
        std::fs::write(
            dir.path().join(".agents/skills/demo/SKILL.md"),
            "clean\u{200D}joiner\n",
        )
        .unwrap();

        let findings = scan_repo_rules(dir.path()).unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].file, ".agents/skills/demo/SKILL.md");
    }

    #[test]
    fn skips_claude_worktrees_and_cache_directories() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join(".claude/rules")).unwrap();
        std::fs::write(
            dir.path().join(".claude/rules/safe.md"),
            "hidden\u{200B}zwsp\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join(".claude/worktrees/w01/.venv/lib")).unwrap();
        std::fs::write(
            dir.path().join(".claude/worktrees/w01/.venv/lib/ignored.md"),
            "hidden\u{200B}zwsp\n",
        )
        .unwrap();

        let findings = scan_repo_rules(dir.path()).unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].file, ".claude/rules/safe.md");
    }
}
