//! Javadoc comments from spec text.
//!
//! Spec descriptions are Markdown; Javadoc is HTML. The text is kept as
//! written, with what HTML, the Javadoc tag parser and the Java lexer would
//! misread escaped: `&`, `<`, `>` become entities, `@` becomes `&#64;` (no
//! block or inline tag can start), `*/` cannot close the comment, and a
//! backslash becomes `&#92;` (the compiler translates `\u` escapes even in
//! comments). Paragraphs after the first start with `<p>`. The output passes
//! `javac -Xdoclint:all,-missing`.

use geirs_core::{Constraints, Doc};

/// `text` safe inside a Javadoc comment.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev = '\0';
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '@' => out.push_str("&#64;"),
            '\\' => out.push_str("&#92;"),
            '/' if prev == '*' => out.push_str("&#47;"),
            c => out.push(c),
        }
        prev = c;
    }
    out
}

use geirs_plugin::docs::trimmed_lines as lines;

/// Paragraphs (already HTML) from a [`Doc`] and extra paragraphs, which are
/// HTML too (callers escape spec text in them with [`escape`] or [`code`]).
fn paragraphs(doc: &Doc, extra: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let push_text = |text: &str, out: &mut Vec<Vec<String>>| {
        let mut current: Vec<String> = Vec::new();
        for l in lines(text) {
            if l.trim().is_empty() {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            } else {
                current.push(escape(&l));
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
    };
    if let Some(s) = &doc.summary {
        push_text(s, &mut out);
    }
    if let Some(d) = &doc.description {
        // utoipa often repeats the title as the description.
        let same = doc.summary.as_deref().map(str::trim) == Some(d.trim());
        if !same {
            push_text(d, &mut out);
        }
    }
    for e in extra {
        let ls = lines(e);
        if !ls.is_empty() {
            out.push(ls);
        }
    }
    out
}

/// A Javadoc comment (`/** … */` lines, each starting with `indent`) from a
/// [`Doc`], extra HTML paragraphs and block tags (`@deprecated …`,
/// `@param …`). Empty when there is nothing to say.
pub fn javadoc(indent: &str, doc: &Doc, extra: &[String], tags: &[String]) -> Vec<String> {
    let paras = paragraphs(doc, extra);
    if paras.is_empty() && tags.is_empty() {
        return Vec::new();
    }
    let mut body: Vec<String> = Vec::new();
    for (i, p) in paras.iter().enumerate() {
        if i > 0 {
            body.push(String::new());
        }
        for (j, l) in p.iter().enumerate() {
            if i > 0 && j == 0 {
                body.push(format!("<p>{l}"));
            } else {
                body.push(l.clone());
            }
        }
    }
    if !tags.is_empty() {
        if !body.is_empty() {
            body.push(String::new());
        }
        body.extend(tags.iter().cloned());
    }
    let mut out = vec![format!("{indent}/**")];
    for l in body {
        if l.is_empty() {
            out.push(format!("{indent} *"));
        } else {
            out.push(format!("{indent} * {l}"));
        }
    }
    out.push(format!("{indent} */"));
    out
}

/// A one-line Javadoc comment of HTML `text` (`/** text */`).
pub fn short(indent: &str, text: &str) -> String {
    format!("{indent}/** {text} */")
}

/// `<code>text</code>`, escaped.
pub fn code(text: &str) -> String {
    format!("<code>{}</code>", escape(text))
}

/// `Constraints: ...` paragraph (HTML), or `None`.
pub fn constraints_line(c: &Constraints) -> Option<String> {
    geirs_plugin::docs::constraints_line(c, &code)
}

/// The `@SuppressWarnings` line of generated code that names a deprecated
/// item (the one suppression the generated-code rule allows).
pub const SUPPRESS_DEPRECATION: &str = "@SuppressWarnings(\"deprecation\")";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments() {
        let d = Doc {
            summary: Some("Title".into()),
            description: Some("Body <b> & @x.\n\nMore */ \\u0041.  ".into()),
            examples: vec![],
        };
        assert_eq!(
            javadoc("    ", &d, &[], &[]),
            [
                "    /**",
                "     * Title",
                "     *",
                "     * <p>Body &lt;b&gt; &amp; &#64;x.",
                "     *",
                "     * <p>More *&#47; &#92;u0041.",
                "     */",
            ]
        );
        assert!(javadoc("", &Doc::default(), &[], &[]).is_empty());
        assert_eq!(
            javadoc("", &Doc::default(), &[], &["@deprecated old".into()]),
            ["/**", " * @deprecated old", " */"]
        );
    }
}
