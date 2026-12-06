//! JSDoc text from IR documentation: summary, description, constraints,
//! default, deprecation. The text is kept as written (Markdown is fine in
//! JSDoc); [`crate::fmt::doc_block`] makes it safe inside a comment.

use geirs_core::{Constraints, Doc};

/// The lines of a doc comment (paragraphs separated by empty lines).
pub fn lines(
    doc: &Doc,
    constraints: Option<&Constraints>,
    default: Option<&serde_json::Value>,
    deprecated: bool,
) -> Vec<String> {
    let mut extra = Vec::new();
    if let Some(c) = constraints {
        let text = constraints_text(c);
        if !text.is_empty() {
            extra.push(format!("Constraints: {text}."));
        }
    }
    if let Some(v) = default {
        extra.push(format!("Default: `{v}`."));
    }
    let mut out = geirs_plugin::docs::paragraphs(doc, &extra, |text| {
        text.trim()
            .lines()
            .map(|l| crate::fmt::sanitize_doc_line(l.trim_end()))
            .collect()
    });
    if deprecated {
        if !out.is_empty() {
            out.push(String::new());
        }
        out.push("@deprecated The API description marks this as deprecated.".to_owned());
    }
    out
}

/// `minimum 1, max length 10, pattern ^a$` (empty when there is none).
pub fn constraints_text(c: &Constraints) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut num = |label: &str, v: &Option<serde_json::Number>| {
        if let Some(v) = v {
            parts.push(format!("{label} {v}"));
        }
    };
    num("minimum", &c.minimum);
    num("maximum", &c.maximum);
    num("exclusive minimum", &c.exclusive_minimum);
    num("exclusive maximum", &c.exclusive_maximum);
    num("multiple of", &c.multiple_of);
    let mut int = |label: &str, v: Option<u64>| {
        if let Some(v) = v {
            parts.push(format!("{label} {v}"));
        }
    };
    int("min length", c.min_length);
    int("max length", c.max_length);
    int("min items", c.min_items);
    int("max items", c.max_items);
    int("min properties", c.min_properties);
    int("max properties", c.max_properties);
    if let Some(p) = &c.pattern {
        parts.push(format!("pattern `{p}`"));
    }
    if c.unique_items {
        parts.push("unique items".to_owned());
    }
    if let Some(i) = &c.items {
        let t = constraints_text(i);
        if !t.is_empty() {
            parts.push(format!("items: {t}"));
        }
    }
    if let Some(v) = &c.values {
        let t = constraints_text(v);
        if !t.is_empty() {
            parts.push(format!("values: {t}"));
        }
    }
    parts.join(", ")
}
