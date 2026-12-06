//! Doc comments from spec text.
//!
//! Spec descriptions are Markdown written for other tools. Emitted as-is
//! they would trip `clippy::doc_lazy_continuation` (wrapped list items),
//! and indented or unlabeled code blocks would become doctests that do not
//! compile. [`sanitize`] fixes exactly those cases and nothing else:
//!
//! - trailing whitespace is removed;
//! - every code fence becomes ```` ```text ```` (the spec's language tag
//!   is dropped; a doctest would not compile);
//! - a non-blank line continuing a list item is moved to the item's text
//!   column (wrapped text, and text aligned with the item's label);
//! - outside lists and fences, leading indentation of 4+ spaces is removed
//!   (it would start an indented code block).

use geirs_core::{Constraints, Doc};
use geirs_plugin::docs;

/// Sanitized Markdown lines (no comment markers).
pub fn sanitize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut fence: Option<String> = None;
    let mut list_indent: Option<usize> = None;
    for raw in text.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if let Some(marker) = &fence {
            if trimmed.starts_with(marker.as_str()) {
                fence = None;
            }
            out.push(line.to_owned());
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker: String = trimmed
                .chars()
                .take_while(|c| *c == '`' || *c == '~')
                .collect();
            // Every fenced block becomes `text` (its language is dropped):
            // as a doctest it would not compile.
            out.push(format!("{}{marker}text", " ".repeat(indent.min(3))));
            fence = Some(marker);
            list_indent = None;
            continue;
        }
        if trimmed.is_empty() {
            list_indent = None;
            out.push(String::new());
            continue;
        }
        if let Some(text_col) = list_item_text_column(line) {
            list_indent = Some(text_col);
            out.push(line.to_owned());
            continue;
        }
        match list_indent {
            // Under- and over-indented continuations both go to the text
            // column (`clippy::doc_lazy_continuation`,
            // `clippy::doc_overindented_list_items`).
            Some(col) => out.push(format!("{}{trimmed}", " ".repeat(col))),
            None if indent >= 4 => out.push(trimmed.to_owned()),
            None => out.push(line.to_owned()),
        }
    }
    if fence.is_some() {
        out.push("```".to_owned());
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

/// The column where a list item's text starts, if `line` is a list item.
fn list_item_text_column(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    let marker_len =
        if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
            1
        } else {
            let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
            if digits == 0 || digits > 9 {
                return None;
            }
            let after = &trimmed[digits..];
            if after.starts_with(". ") || after.starts_with(") ") {
                digits + 1
            } else {
                return None;
            }
        };
    let rest = &trimmed[marker_len..];
    let spaces = rest.len() - rest.trim_start().len();
    Some(indent + marker_len + spaces)
}

/// Builds doc comment lines (with `prefix`, e.g. `///`) from a [`Doc`] and
/// extra paragraphs.
pub fn comment(prefix: &str, doc: &Doc, extra: &[String]) -> Vec<String> {
    docs::prefixed(prefix, docs::paragraphs(doc, extra, sanitize))
}

pub use docs::markdown_code as code;

/// `Constraints: ...` line for docs, or `None`.
pub fn constraints_line(c: &Constraints) -> Option<String> {
    docs::constraints_line(c, &code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fences_and_lists() {
        let text = "Intro.\n\n- first item\nwraps here\n- second\n\n```json\n{\"a\": 1}\n```\n\n    indented code\n";
        assert_eq!(
            sanitize(text),
            [
                "Intro.",
                "",
                "- first item",
                "  wraps here",
                "- second",
                "",
                "```text",
                "{\"a\": 1}",
                "```",
                "",
                "indented code"
            ]
        );
        assert_eq!(sanitize("1. one\ntwo"), ["1. one", "   two"]);
        // Aligned continuations are overindented for clippy.
        assert_eq!(
            sanitize("- `a`:    one\n         wraps\n- `bb`: two"),
            ["- `a`:    one", "  wraps", "- `bb`: two"]
        );
        assert_eq!(sanitize("```\nunclosed"), ["```text", "unclosed", "```"]);
    }

    #[test]
    fn comment_lines() {
        let d = Doc {
            summary: Some("Title".into()),
            description: Some("Body.".into()),
            examples: vec![],
        };
        assert_eq!(comment("///", &d, &[]), ["/// Title", "///", "/// Body."]);
    }
}
