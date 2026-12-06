//! Import blocks and dependency pins shared by the model backends and the
//! transports.

use std::collections::BTreeSet;

/// Needed for `deprecated` before Python 3.13 and `TypeAliasType` before 3.12.
pub const TYPING_EXTENSIONS_REQUIREMENT: &str = "typing-extensions>=4.12";

/// The import lines of a module below the package root (`models/<unit>.py`):
/// the `_model_runtime` imports are absolute (a relative import of a parent is
/// banned by the strict lint set), and dropped when `body` does not use
/// `_model_runtime`.
pub(crate) fn for_unit(lines: &BTreeSet<String>, package: &str, body: &str) -> BTreeSet<String> {
    lines
        .iter()
        .filter_map(|l| {
            if l == "from . import _model_runtime" {
                crate::units::mentions(body, "_model_runtime")
                    .then(|| format!("from {package} import _model_runtime"))
            } else if let Some(rest) = l.strip_prefix("from ._model_runtime import ") {
                Some(format!("from {package}._model_runtime import {rest}"))
            } else {
                Some(l.clone())
            }
        })
        .collect()
}

/// The names that the import `lines` bind and the type expressions written as
/// strings (`strings`) mention. The strict lint set counts a name in a string
/// as a use for type checkers only and wants its import in a
/// `typing.TYPE_CHECKING` block (`typing` itself is exempt), where evaluating
/// the string cannot find it.
pub(crate) fn names_in_strings(lines: &BTreeSet<String>, strings: &[String]) -> Vec<String> {
    let names: BTreeSet<&str> = lines
        .iter()
        .flat_map(|l| bound_names(l))
        .filter(|n| *n != "typing" && strings.iter().any(|s| crate::units::mentions(s, n)))
        .collect();
    names.into_iter().map(str::to_owned).collect()
}

/// The names an import line binds: `import a.b` binds `a`, `import a as b`
/// and `from a import c as b` bind `b`.
fn bound_names(line: &str) -> Vec<&str> {
    let (items, from) = match line.split_once("import ") {
        Some((head, items)) => (items, head.starts_with("from ")),
        None => return Vec::new(),
    };
    items
        .split([',', '(', ')'])
        .filter_map(|item| {
            let mut words = item.split_whitespace();
            let name = words.next()?;
            match words.next() {
                Some("as") => words.next(),
                _ if from => Some(name),
                _ => name.split('.').next(),
            }
        })
        .collect()
}

/// Import lines grouped like isort: standard library, third party, local.
pub fn group_imports(lines: &BTreeSet<String>) -> Vec<String> {
    group_imports_of(lines, None)
}

/// [`group_imports`] where imports from `package` (the generated package,
/// as the strict lint set sees it) are local too.
pub(crate) fn group_imports_of(lines: &BTreeSet<String>, package: Option<&str>) -> Vec<String> {
    const STDLIB: &[&str] = &[
        "dataclasses",
        "datetime",
        "enum",
        "typing",
        "uuid",
        "collections",
        "decimal",
        "pathlib",
        // Used by transports.
        "abc",
        "base64",
        "codecs",
        "json",
        "re",
        "types",
        "urllib",
    ];
    let module = |l: &str| -> String {
        l.strip_prefix("from ")
            .or_else(|| l.strip_prefix("import "))
            .and_then(|r| r.split_whitespace().next())
            .unwrap_or_default()
            .split('.')
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let mut std_l = Vec::new();
    let mut third = Vec::new();
    let mut local = Vec::new();
    for l in lines {
        if l.starts_with("from .") || package.is_some_and(|p| module(l) == p) {
            local.push(l.clone());
        } else if STDLIB.contains(&module(l).as_str()) {
            std_l.push(l.clone());
        } else {
            third.push(l.clone());
        }
    }
    let mut out = Vec::new();
    for group in [std_l, third, local] {
        if group.is_empty() {
            continue;
        }
        out.push(String::new());
        out.extend(group);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bound_names_are_what_an_import_defines() {
        assert_eq!(bound_names("import datetime"), ["datetime"]);
        assert_eq!(bound_names("import a.b, c as d"), ["a", "d"]);
        assert_eq!(bound_names("import a.b as c"), ["c"]);
        assert_eq!(bound_names("from .pet import Cat, Pet"), ["Cat", "Pet"]);
        assert_eq!(bound_names("from m import (A as B, C)"), ["B", "C"]);
        assert_eq!(
            bound_names("from pkg import _model_runtime"),
            ["_model_runtime"]
        );
    }

    #[test]
    fn names_in_strings_are_whole_names_of_imports() {
        let lines = ["import typing", "import uuid", "from .pet import Cat, Pet"]
            .map(str::to_owned)
            .into();
        let strings = ["typing.Any | Pet | CatList | list[T]".to_owned()];
        assert_eq!(names_in_strings(&lines, &strings), ["Pet"]);
        assert!(names_in_strings(&lines, &[]).is_empty());
    }
}
