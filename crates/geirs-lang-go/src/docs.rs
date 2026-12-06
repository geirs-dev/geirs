//! Doc comments from spec text.
//!
//! Spec descriptions are Markdown written for other tools. Go doc comments
//! are plain text with a few conventions (`gofmt` rewrites lists, code
//! blocks and headings), so the text is passed through nearly as is:
//!
//! - trailing whitespace is removed and `\r` dropped;
//! - a line that would end the comment (`*/` is harmless in `//` comments)
//!   needs no escaping;
//! - Markdown code fences are kept (gofmt leaves them alone, readers see
//!   them as text).
//!
//! A `Deprecated:` paragraph (the convention `staticcheck` and `gopls`
//! understand) is added by the backend for deprecated types and fields.

use geirs_core::{Constraints, Doc};
use geirs_plugin::docs;

/// Sanitized lines of `text` (no comment markers).
pub fn sanitize(text: &str) -> Vec<String> {
    let mut out = docs::trimmed_lines(text);
    // Collapse runs of blank lines.
    out.dedup_by(|a, b| a.is_empty() && b.is_empty());
    out
}

/// Doc comment lines (`// …`) from a [`Doc`] and extra paragraphs.
pub fn comment(doc: &Doc, extra: &[String]) -> Vec<String> {
    lines_to_comment(&docs::paragraphs(doc, extra, sanitize))
}

/// `// text` lines (`//` for blank ones).
pub fn lines_to_comment(lines: &[String]) -> Vec<String> {
    docs::prefixed("//", lines.iter().cloned())
}

/// The deprecation paragraph for a type or field.
pub fn deprecated_paragraph(what: &str) -> String {
    format!("Deprecated: this {what} is deprecated in the API description.")
}

/// `Constraints: ...` line for docs, or `None`.
pub fn constraints_line(c: &Constraints) -> Option<String> {
    docs::constraints_line(c, &str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_lines() {
        let d = Doc {
            summary: Some("Title".into()),
            description: Some("Body.\r\n\r\n\r\nMore.   ".into()),
            examples: vec![],
        };
        assert_eq!(
            comment(&d, &["Extra.".into()]),
            [
                "// Title",
                "//",
                "// Body.",
                "//",
                "// More.",
                "//",
                "// Extra."
            ]
        );
    }

    #[test]
    fn repeated_title_is_dropped() {
        let d = Doc {
            summary: Some("Same".into()),
            description: Some("Same".into()),
            examples: vec![],
        };
        assert_eq!(comment(&d, &[]), ["// Same"]);
    }
}
