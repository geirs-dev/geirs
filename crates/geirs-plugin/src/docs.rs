//! Language-neutral helpers for doc comments built from spec text.
//!
//! Every language turns a [`Doc`] (summary, description) plus a few extra
//! paragraphs into comment lines, and lists a type's [`Constraints`]. What
//! differs is how one line of spec text is made safe for the comment syntax
//! (the `sanitize` argument) and how the lines are wrapped; this module
//! holds the parts that are the same everywhere.

use geirs_core::{Constraints, Doc};

/// The paragraphs of `doc` and `extra` as lines, with an empty line between
/// paragraphs and no comment markers. Each text goes through `sanitize`
/// (one call per summary, description or extra paragraph); a description
/// equal to the summary (utoipa often repeats the title) and texts that
/// sanitize to nothing are left out.
pub fn paragraphs(
    doc: &Doc,
    extra: &[String],
    sanitize: impl Fn(&str) -> Vec<String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |lines: Vec<String>| {
        if lines.is_empty() {
            return;
        }
        if !out.is_empty() {
            out.push(String::new());
        }
        out.extend(lines);
    };
    if let Some(s) = &doc.summary {
        push(sanitize(s));
    }
    if let Some(d) = &doc.description
        && doc.summary.as_deref().map(str::trim) != Some(d.trim())
    {
        push(sanitize(d));
    }
    for e in extra {
        push(sanitize(e));
    }
    out
}

/// Lines of `text` with trailing whitespace removed and leading and trailing
/// blank lines dropped.
pub fn trimmed_lines(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text.lines().map(|l| l.trim_end().to_owned()).collect();
    trim_blank_lines(&mut out);
    out
}

/// Drops the leading and trailing empty lines of `lines`.
pub fn trim_blank_lines(lines: &mut Vec<String>) {
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let lead = lines.iter().take_while(|l| l.is_empty()).count();
    lines.drain(..lead);
}

/// `prefix text` for every line, and `prefix` alone for an empty one
/// (`// a`, `//`).
pub fn prefixed(prefix: &str, lines: impl IntoIterator<Item = String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| {
            if l.is_empty() {
                prefix.to_owned()
            } else {
                format!("{prefix} {l}")
            }
        })
        .collect()
}

/// A Markdown inline code span holding `text` (backticks inside are
/// handled with a longer delimiter).
pub fn markdown_code(text: &str) -> String {
    let mut ticks = "`".to_owned();
    while text.contains(ticks.as_str()) {
        ticks.push('`');
    }
    if ticks.len() > 1 || text.starts_with('`') || text.ends_with('`') {
        format!("{ticks} {text} {ticks}")
    } else {
        format!("`{text}`")
    }
}

/// `Constraints: a, b.` for docs, each `key = value` passed through `wrap`
/// (a code span, or nothing), or `None` when there is no constraint.
pub fn constraints_line(c: &Constraints, wrap: &dyn Fn(&str) -> String) -> Option<String> {
    let parts = constraint_parts(c, "", wrap);
    (!parts.is_empty()).then(|| format!("Constraints: {}.", parts.join(", ")))
}

/// `minimum = 1`, `items.max_length = 3`, ... (each through `wrap`), in a
/// fixed order; nested item and value constraints get a `items.` /
/// `values.` prefix.
pub fn constraint_parts(
    c: &Constraints,
    prefix: &str,
    wrap: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let mut p = Vec::new();
    let mut add = |k: &str, v: &dyn std::fmt::Display| p.push(wrap(&format!("{prefix}{k} = {v}")));
    let numbers = [
        ("minimum", &c.minimum),
        ("maximum", &c.maximum),
        ("exclusive_minimum", &c.exclusive_minimum),
        ("exclusive_maximum", &c.exclusive_maximum),
        ("multiple_of", &c.multiple_of),
    ];
    for (k, v) in numbers {
        if let Some(v) = v {
            add(k, v);
        }
    }
    for (k, v) in [("min_length", c.min_length), ("max_length", c.max_length)] {
        if let Some(v) = v {
            add(k, &v);
        }
    }
    if let Some(v) = &c.pattern {
        add("pattern", v);
    }
    for (k, v) in [("min_items", c.min_items), ("max_items", c.max_items)] {
        if let Some(v) = v {
            add(k, &v);
        }
    }
    if c.unique_items {
        add("unique_items", &"true");
    }
    for (k, v) in [
        ("min_properties", c.min_properties),
        ("max_properties", c.max_properties),
    ] {
        if let Some(v) = v {
            add(k, &v);
        }
    }
    if let Some(i) = &c.items {
        p.extend(constraint_parts(i, &format!("{prefix}items."), wrap));
    }
    if let Some(v) = &c.values {
        p.extend(constraint_parts(v, &format!("{prefix}values."), wrap));
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(summary: &str, description: &str) -> Doc {
        Doc {
            summary: Some(summary.into()),
            description: Some(description.into()),
            examples: vec![],
        }
    }

    #[test]
    fn paragraphs_skip_a_repeated_title_and_empty_text() {
        let d = doc("Title", "Body.");
        assert_eq!(
            paragraphs(&d, &["More.".into(), " ".into()], trimmed_lines),
            ["Title", "", "Body.", "", "More."]
        );
        assert_eq!(
            paragraphs(&doc("Same", "Same"), &[], trimmed_lines),
            ["Same"]
        );
    }

    #[test]
    fn code_spans() {
        assert_eq!(markdown_code("a"), "`a`");
        assert_eq!(markdown_code("a`b"), "`` a`b ``");
    }

    #[test]
    fn constraints() {
        let c = Constraints {
            min_length: Some(1),
            pattern: Some("^a$".into()),
            items: Some(Box::new(Constraints {
                max_items: Some(3),
                ..Constraints::default()
            })),
            ..Constraints::default()
        };
        assert_eq!(
            constraints_line(&c, &markdown_code).as_deref(),
            Some("Constraints: `min_length = 1`, `pattern = ^a$`, `items.max_items = 3`.")
        );
        assert_eq!(
            constraints_line(&Constraints::default(), &str::to_owned),
            None
        );
    }

    #[test]
    fn prefixes_and_blank_lines() {
        assert_eq!(prefixed("//", ["a".into(), String::new()]), ["// a", "//"]);
        assert_eq!(trimmed_lines("\n a  \n\nb\n\n"), [" a", "", "b"]);
    }
}
