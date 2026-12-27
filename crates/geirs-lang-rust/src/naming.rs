//! Rust naming: `snake_case` values, `PascalCase` types and variants,
//! raw identifiers for keywords where legal, a trailing `_` otherwise.
//!
//! | Rule | Example |
//! |---|---|
//! | fields, params, functions, modules: `snake_case` | `block id` → `block_id` |
//! | types, variants: `PascalCase` | `block object` → `BlockObject` |
//! | keyword that can be raw | `type` → `r#type`, `match` → `r#match` |
//! | keyword that cannot be raw (`self`, `Self`, `super`, `crate`) | `self_`, `Self_` |
//! | type name that shadows the prelude or a derive (`Option`, `Result`, `String`, `Vec`, `Box`, `Value`, …) | `Result_` |
//! | first word starts with a digit | prefix `v`: `1st` → `v1st` / `V1st` |
//!
//! The serde backend adds `#[serde(rename = "…")]` whenever the identifier
//! (without `r#`) differs from the wire name.

use geirs_core::Name;
use geirs_plugin::Naming;

/// Strict and reserved keywords of Rust 2024 (`gen` included).
pub const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Keywords that cannot be raw identifiers.
const NOT_RAW: &[&str] = &["self", "Self", "super", "crate", "_"];

/// Type names that would shadow names generated code relies on.
pub const SHADOWING_TYPES: &[&str] = &[
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "String",
    "Vec",
    "Box",
    "Default",
    "Clone",
    "Copy",
    "Debug",
    "PartialEq",
    "Eq",
    "Hash",
    "Send",
    "Sync",
    "Sized",
    "From",
    "Into",
    "Serialize",
    "Deserialize",
    "Serializer",
    "Deserializer",
    "Value",
];

/// The Rust naming rules (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct RustNaming;

pub(crate) fn digit_prefixed(name: &Name) -> Name {
    let starts_with_digit = name
        .words
        .first()
        .and_then(|w| w.chars().next())
        .is_some_and(|c| c.is_ascii_digit());
    if starts_with_digit {
        let mut words = name.words.clone();
        words[0] = format!("v{}", words[0]);
        Name::from_words(name.original.clone(), words)
    } else {
        name.clone()
    }
}

/// Escapes a keyword: `r#kw` when legal, else `kw_`.
pub fn escape(ident: String) -> String {
    if NOT_RAW.contains(&ident.as_str()) {
        format!("{ident}_")
    } else if KEYWORDS.contains(&ident.as_str()) {
        format!("r#{ident}")
    } else {
        ident
    }
}

/// The identifier without a leading `r#` (what serde sees).
pub fn unraw(ident: &str) -> &str {
    ident.strip_prefix("r#").unwrap_or(ident)
}

fn pascal(name: &Name) -> String {
    let p = digit_prefixed(name).pascal();
    if SHADOWING_TYPES.contains(&p.as_str()) || NOT_RAW.contains(&p.as_str()) {
        format!("{p}_")
    } else {
        escape(p)
    }
}

fn snake(name: &Name) -> String {
    escape(digit_prefixed(name).snake())
}

impl Naming for RustNaming {
    fn type_name(&self, name: &Name) -> String {
        pascal(name)
    }

    fn field_name(&self, name: &Name) -> String {
        snake(name)
    }

    fn variant_name(&self, name: &Name) -> String {
        let p = digit_prefixed(name).pascal();
        if NOT_RAW.contains(&p.as_str()) {
            format!("{p}_")
        } else {
            escape(p)
        }
    }

    fn operation_name(&self, name: &Name) -> String {
        snake(name)
    }

    fn param_name(&self, name: &Name) -> String {
        snake(name)
    }

    fn module_name(&self, name: &Name) -> String {
        snake(name)
    }

    fn string_literal(&self, value: &str) -> String {
        format!("{value:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> Name {
        Name::for_value(s)
    }

    #[test]
    fn table() {
        let r = RustNaming;
        let cases = [
            ("type", "r#type", "Type"),
            ("self", "self_", "Self_"),
            ("Self", "self_", "Self_"),
            ("super", "super_", "Super"),
            ("crate", "crate_", "Crate"),
            ("fn", "r#fn", "Fn"),
            ("1st", "v1st", "V1st"),
            ("fooBar", "foo_bar", "FooBar"),
            ("None", "none", "None_"),
            ("result", "result", "Result_"),
            ("gen", "r#gen", "Gen"),
            ("-", "minus", "Minus"),
        ];
        for (input, field, ty) in cases {
            assert_eq!(r.field_name(&n(input)), field, "field {input}");
            assert_eq!(r.type_name(&n(input)), ty, "type {input}");
        }
        // Variants may be named like prelude items (they are scoped).
        assert_eq!(r.variant_name(&n("None")), "None");
        assert_eq!(r.variant_name(&n("Self")), "Self_");
        assert_eq!(r.string_literal("a\"b\n"), "\"a\\\"b\\n\"");
        assert_eq!(unraw("r#type"), "type");
    }
}
