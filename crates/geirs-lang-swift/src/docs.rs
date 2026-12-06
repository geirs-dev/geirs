//! Doc comments (`///`) from spec text.
//!
//! Spec descriptions are Markdown, which Swift's doc comments understand;
//! the only cleanup is trailing whitespace, a closing `*/` is irrelevant for
//! line comments, and repeated title/description pairs are collapsed.

use geirs_core::{Constraints, Doc};
use geirs_plugin::docs;

pub use docs::trimmed_lines as sanitize;

/// Doc comment lines (each starting with `indent` and `///`) from a [`Doc`]
/// and extra paragraphs.
pub fn comment(indent: &str, doc: &Doc, extra: &[String]) -> Vec<String> {
    docs::prefixed(
        &format!("{indent}///"),
        docs::paragraphs(doc, extra, sanitize),
    )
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
    fn comment_lines() {
        let d = Doc {
            summary: Some("Title".into()),
            description: Some("Body.\n\nMore.  ".into()),
            examples: vec![],
        };
        assert_eq!(
            comment("    ", &d, &[]),
            [
                "    /// Title",
                "    ///",
                "    /// Body.",
                "    ///",
                "    /// More."
            ]
        );
        let same = Doc {
            summary: Some("Same".into()),
            description: Some("Same".into()),
            examples: vec![],
        };
        assert_eq!(comment("", &same, &[]), ["/// Same"]);
    }
}
