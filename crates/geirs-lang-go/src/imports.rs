//! Import blocks shared by the model backend and the transport.

use std::collections::BTreeSet;

/// Whether `spec` can import `path`. A spec is written as is, so it can hold
/// an alias, a comment or several imports. An escape can hide any path.
pub fn may_import(spec: &str, path: &str) -> bool {
    spec.contains('\\')
        || spec
            .split(|c: char| c.is_whitespace() || "\"`;".contains(c))
            .any(|part| part == path)
}

/// Import specs for a set of import paths: standard library first, then a
/// blank line, then the rest. A path that already carries a quote or an
/// alias is written as is.
pub fn import_specs(paths: &BTreeSet<String>) -> Vec<String> {
    let spec = |p: &String| {
        if p.contains('"') || p.contains(' ') {
            p.clone()
        } else {
            format!("\"{p}\"")
        }
    };
    let is_std = |p: &String| {
        let path = p.rsplit('"').nth(1).unwrap_or(p);
        !path.split('/').next().unwrap_or("").contains('.')
    };
    let std: Vec<String> = paths.iter().filter(|p| is_std(p)).map(spec).collect();
    let other: Vec<String> = paths.iter().filter(|p| !is_std(p)).map(spec).collect();
    let mut out = std;
    if !out.is_empty() && !other.is_empty() {
        out.push(String::new());
    }
    out.extend(other);
    out
}
