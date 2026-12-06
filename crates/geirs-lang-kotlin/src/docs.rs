//! KDoc comments (`/** … */`) from spec text.
//!
//! Spec descriptions are Markdown, which KDoc understands. Kotlin block
//! comments nest, so both `/*` and `*/` inside the text are broken up
//! (`/&#42;`, `*&#47;`); trailing whitespace is dropped and repeated
//! title/description pairs are collapsed.

use geirs_core::{Constraints, Doc};
use geirs_plugin::docs;

/// Lines of `text` without trailing whitespace and without comment
/// delimiters; leading and trailing blank lines are dropped.
pub fn sanitize(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .lines()
        .map(|l| l.trim_end().replace("*/", "*&#47;").replace("/*", "/&#42;"))
        .collect();
    docs::trim_blank_lines(&mut out);
    out
}

/// KDoc lines (each starting with `indent`) from a [`Doc`] and extra
/// paragraphs; empty when there is nothing to say.
pub fn comment(indent: &str, doc: &Doc, extra: &[String]) -> Vec<String> {
    let md = paragraphs(doc, extra);
    if md.is_empty() {
        return Vec::new();
    }
    if md.len() == 1 && md[0].len() + indent.len() <= 110 {
        return vec![format!("{indent}/** {} */", md[0])];
    }
    let mut out = vec![format!("{indent}/**")];
    out.extend(md.into_iter().map(|l| {
        if l.is_empty() {
            format!("{indent} *")
        } else {
            format!("{indent} * {l}")
        }
    }));
    out.push(format!("{indent} */"));
    out
}

/// The Markdown lines of a [`Doc`] and extra paragraphs (blank lines between
/// paragraphs), without comment markers.
pub fn paragraphs(doc: &Doc, extra: &[String]) -> Vec<String> {
    docs::paragraphs(doc, extra, sanitize)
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
            description: Some("Body /* x */.\n\nMore.  ".into()),
            examples: vec![],
        };
        assert_eq!(
            comment("    ", &d, &[]),
            [
                "    /**",
                "     * Title",
                "     *",
                "     * Body /&#42; x *&#47;.",
                "     *",
                "     * More.",
                "     */",
            ]
        );
        let same = Doc {
            summary: Some("Same".into()),
            description: Some("Same".into()),
            examples: vec![],
        };
        assert_eq!(comment("", &same, &[]), ["/** Same */"]);
        assert!(comment("", &Doc::default(), &[]).is_empty());
    }
}
