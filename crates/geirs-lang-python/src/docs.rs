//! Docstrings from spec text.
//!
//! Spec descriptions are Markdown written for other tools. They become
//! docstrings, so [`docstring`] makes them safe inside `"""…"""`:
//! backslashes and triple quotes are escaped, tabs expanded, control
//! characters removed and trailing whitespace trimmed.

use geirs_core::{Constraints, Doc, Field};

/// Plain text lines of a [`Doc`] plus extra paragraphs (no quotes yet).
pub fn paragraphs(doc: &Doc, extra: &[String]) -> Vec<String> {
    geirs_plugin::docs::paragraphs(doc, extra, clean)
}

/// Lines of `text`: tabs expanded, control characters removed, trailing
/// whitespace trimmed, no leading or trailing blank lines.
pub fn clean(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            l.replace('\t', "    ")
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect();
    geirs_plugin::docs::trim_blank_lines(&mut out);
    out
}

/// The lines of a docstring literal for `lines` (empty: no docstring).
/// A single short line is `"""text."""`; anything else puts the closing
/// quotes on their own line (so text ending in `"` stays valid).
pub fn docstring(lines: &[String]) -> Vec<String> {
    if lines.is_empty() {
        return Vec::new();
    }
    let esc: Vec<String> = lines
        .iter()
        .map(|l| l.replace('\\', "\\\\").replace("\"\"\"", "\\\"\\\"\\\""))
        .collect();
    if esc.len() == 1 && !esc[0].ends_with('"') {
        return vec![format!("\"\"\"{}\"\"\"", esc[0])];
    }
    let mut out = Vec::with_capacity(esc.len() + 1);
    out.push(format!("\"\"\"{}", esc[0]));
    out.extend(esc[1..].iter().cloned());
    out.push("\"\"\"".to_owned());
    out
}

pub use geirs_plugin::docs::markdown_code as code;

/// The docstring lines of a field, parameter or type: the first paragraph of
/// its description on one line, followed by `notes` as one sentence, then the
/// other paragraphs. A first paragraph laid out as Markdown (a list, a table,
/// a code block) keeps its lines, and the notes become a paragraph after it.
pub fn compact(doc: &Doc, notes: &[String]) -> Vec<String> {
    let mut first = paragraphs(doc, &[]);
    let rest = first.split_off(
        first
            .iter()
            .position(String::is_empty)
            .unwrap_or(first.len()),
    );
    if first.len() > 1 && first.iter().all(|l| is_prose(l)) {
        first = vec![first.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ")];
    }
    if let Some(sentence) = sentence(notes) {
        match first.as_mut_slice() {
            [] => first.push(sentence),
            [line] => {
                if !line.ends_with(['.', '!', '?', ':']) {
                    line.push('.');
                }
                line.push(' ');
                line.push_str(&sentence);
            }
            _ => {
                first.push(String::new());
                first.push(sentence);
            }
        }
    }
    first.extend(rest);
    first
}

/// `notes` joined into one sentence, its first letter capitalized.
fn sentence(notes: &[String]) -> Option<String> {
    let mut s = notes.join(", ");
    let first = s.chars().next()?;
    if first.is_lowercase() {
        s.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
    }
    s.push('.');
    Some(s)
}

/// A line that reads as running text, not Markdown layout.
fn is_prose(line: &str) -> bool {
    if line.starts_with("    ") {
        return false;
    }
    let t = line.trim_start();
    let numbered = t
        .split_once(". ")
        .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    !(numbered
        || ["- ", "* ", "+ ", "#", "|", "```", "~~~", ">"]
            .iter()
            .any(|m| t.starts_with(m)))
}

/// The constraints on `name` as Python expressions in code spans
/// (`` `5 <= limit <= 200` ``, `` `len(name) <= 255` ``), in a fixed order.
/// Array item and map value constraints are stated on `item` and `value`.
pub fn constraint_notes(name: &str, c: &Constraints) -> Vec<String> {
    let mut out = Vec::new();
    let mut bounds = |subject: &str, low: Vec<(String, &str)>, high: Vec<(String, &str)>| match (
        low.as_slice(),
        high.as_slice(),
    ) {
        ([], []) => {}
        ([(lo, lo_op)], [(hi, hi_op)]) => {
            out.push(code(&format!("{lo} {lo_op} {subject} {hi_op} {hi}")));
        }
        _ => {
            for (lo, op) in &low {
                let flipped = if *op == "<" { ">" } else { ">=" };
                out.push(code(&format!("{subject} {flipped} {lo}")));
            }
            for (hi, op) in &high {
                out.push(code(&format!("{subject} {op} {hi}")));
            }
        }
    };
    let numbers = |n: &Option<serde_json::Number>, op| n.as_ref().map(|n| (n.to_string(), op));
    bounds(
        name,
        [
            numbers(&c.minimum, "<="),
            numbers(&c.exclusive_minimum, "<"),
        ]
        .into_iter()
        .flatten()
        .collect(),
        [
            numbers(&c.maximum, "<="),
            numbers(&c.exclusive_maximum, "<"),
        ]
        .into_iter()
        .flatten()
        .collect(),
    );
    let sizes = |n: Option<u64>| n.map(|n| (n.to_string(), "<="));
    let len = format!("len({name})");
    for (min, max) in [
        (c.min_length, c.max_length),
        (c.min_items, c.max_items),
        (c.min_properties, c.max_properties),
    ] {
        bounds(
            &len,
            sizes(min).into_iter().collect(),
            sizes(max).into_iter().collect(),
        );
    }
    if let Some(m) = &c.multiple_of {
        out.push(code(&format!("{name} % {m} == 0")));
    }
    if let Some(p) = &c.pattern {
        out.push(format!("matches {}", code(p)));
    }
    if c.unique_items {
        out.push("unique items".to_owned());
    }
    for (inner, nested) in [("item", &c.items), ("value", &c.values)] {
        if let Some(nested) = nested {
            out.extend(
                constraint_notes(inner, nested)
                    .into_iter()
                    .map(|n| format!("each {n}")),
            );
        }
    }
    out
}

/// The notes of a struct field named `name`: its constraints, the server's
/// default, and whether only one side sends it.
pub fn field_notes(name: &str, f: &Field) -> Vec<String> {
    let mut notes = constraint_notes(name, &f.constraints);
    if let Some(d) = &f.default {
        notes.push(server_default(d));
    }
    if f.read_only {
        notes.push("read-only (never sent)".to_owned());
    }
    if f.write_only {
        notes.push("write-only (never returned)".to_owned());
    }
    notes
}

/// `Constraints: ...` paragraph of a type whose values are `value`, or
/// `None`.
pub fn constraints_paragraph(c: &Constraints) -> Option<String> {
    let notes = constraint_notes("value", c);
    (!notes.is_empty()).then(|| format!("Constraints: {}.", notes.join(", ")))
}

/// `server default `20``.
pub fn server_default(value: &serde_json::Value) -> String {
    format!("server default {}", code(&value.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docstrings_are_safe() {
        assert_eq!(docstring(&[]), Vec::<String>::new());
        assert_eq!(docstring(&["Hi.".into()]), ["\"\"\"Hi.\"\"\""]);
        assert_eq!(
            docstring(&["Say \"hi\"".into()]),
            ["\"\"\"Say \"hi\"", "\"\"\""]
        );
        assert_eq!(
            docstring(&["a\\b \"\"\" c".into(), "x".into()]),
            ["\"\"\"a\\\\b \\\"\\\"\\\" c", "x", "\"\"\""]
        );
    }

    fn described(text: &str) -> Doc {
        Doc {
            summary: None,
            description: Some(text.into()),
            examples: vec![],
        }
    }

    #[test]
    fn compact_puts_the_notes_on_the_first_line() {
        let notes = [
            "query parameter".to_owned(),
            "`5 <= limit <= 200`".to_owned(),
        ];
        assert_eq!(
            compact(&described("Maximum number\nof items"), &notes),
            ["Maximum number of items. Query parameter, `5 <= limit <= 200`."]
        );
        assert_eq!(
            compact(&Doc::default(), &notes[1..]),
            ["`5 <= limit <= 200`."]
        );
        assert_eq!(
            compact(&described("Title.\n\nMore."), &notes[..1]),
            ["Title. Query parameter.", "", "More."]
        );
        assert_eq!(
            compact(&described("- a\n- b"), &notes[..1]),
            ["- a", "- b", "", "Query parameter."]
        );
        assert_eq!(compact(&described("Plain"), &[]), ["Plain"]);
    }

    #[test]
    fn constraints_read_as_python_expressions() {
        let c = Constraints {
            minimum: Some(5.into()),
            maximum: Some(200.into()),
            ..Constraints::default()
        };
        assert_eq!(constraint_notes("limit", &c), ["`5 <= limit <= 200`"]);
        let c = Constraints {
            exclusive_minimum: Some(0.into()),
            max_length: Some(255),
            pattern: Some("^a$".into()),
            min_items: Some(1),
            unique_items: true,
            items: Some(Box::new(Constraints {
                max_length: Some(3),
                ..Constraints::default()
            })),
            ..Constraints::default()
        };
        assert_eq!(
            constraint_notes("x", &c),
            [
                "`x > 0`",
                "`len(x) <= 255`",
                "`len(x) >= 1`",
                "matches `^a$`",
                "unique items",
                "each `len(item) <= 3`",
            ]
        );
    }

    #[test]
    fn clean_text() {
        assert_eq!(clean("\n a\t\u{1}b  \n\n"), [" a    b"]);
    }
}
