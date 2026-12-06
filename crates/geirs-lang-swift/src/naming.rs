//! Swift naming: `UpperCamelCase` types, `lowerCamelCase` properties,
//! parameters, functions and enum cases (the API Design Guidelines, and
//! what SwiftLint's `identifier_name` rule expects), `UpperCamelCase`
//! modules.
//!
//! | Rule | Example |
//! |---|---|
//! | types, modules: `UpperCamelCase` | `block object` → `BlockObject` |
//! | properties, parameters, functions, enum cases, variants: `lowerCamelCase` | `block id` → `blockId` |
//! | keyword | `` `default` `` (backticks) |
//! | a name Swift reads specially or the generated code defines (`self`, `init`, `hashValue`, `rawValue`, …) | trailing `_`: `self_` |
//! | type name that shadows the standard library, Foundation or the runtime (`String`, `Date`, `Result`, `Nullable`, `Type`, …) | trailing `_`: `Date_` |
//! | first word starts with a digit | prefix `v`: `1st` → `v1st` / `V1st` |
//!
//! `CodingKeys` entries carry the wire name whenever the Swift name
//! (without backticks) differs from it.

use geirs_core::Name;
use geirs_plugin::Naming;

/// Swift keywords (declarations, statements, expressions and types),
/// escaped with backticks.
pub const KEYWORDS: &[&str] = &[
    "Any",
    "as",
    "associatedtype",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "continue",
    "default",
    "defer",
    "deinit",
    "do",
    "else",
    "enum",
    "extension",
    "fallthrough",
    "false",
    "fileprivate",
    "for",
    "func",
    "guard",
    "if",
    "import",
    "in",
    "inout",
    "internal",
    "is",
    "let",
    "nil",
    "open",
    "operator",
    "precedencegroup",
    "private",
    "protocol",
    "public",
    "repeat",
    "rethrows",
    "return",
    "static",
    "struct",
    "subscript",
    "super",
    "switch",
    "throw",
    "throws",
    "true",
    "try",
    "typealias",
    "var",
    "where",
    "while",
];

/// Lower-case names that cannot be backtick-escaped usefully (`self`,
/// `init`) or that collide with members the generated code defines or the
/// compiler synthesizes (`rawValue`, `hashValue`, …): a trailing `_`.
pub const RESERVED_MEMBERS: &[&str] = &[
    "self",
    "init",
    "hash",
    "hashValue",
    "rawValue",
    "encode",
    "dynamicType",
];

/// Type names the generated code and the runtime rely on: a spec type
/// with one of these names gets a trailing `_`.
pub const SHADOWING_TYPES: &[&str] = &[
    // keywords and metatypes
    "Any",
    "AnyObject",
    "Self",
    "Type",
    "Protocol",
    // standard library
    "Array",
    "Bool",
    "Character",
    "CodingKey",
    "Decodable",
    "Decoder",
    "DecodingError",
    "Dictionary",
    "Double",
    "Encodable",
    "Encoder",
    "EncodingError",
    "Equatable",
    "Error",
    "Float",
    "Hashable",
    "Hasher",
    "Int",
    "Int8",
    "Int16",
    "Int32",
    "Int64",
    "Never",
    "Optional",
    "RawRepresentable",
    "Result",
    "Sendable",
    "Set",
    "String",
    "Substring",
    "UInt",
    "UInt8",
    "UInt16",
    "UInt32",
    "UInt64",
    "Void",
    "Codable",
    // Foundation
    "Data",
    "Date",
    "Foundation",
    "JSONDecoder",
    "JSONEncoder",
    "Swift",
    "URL",
    "UUID",
    // generated code and the runtime
    "AnyCodable",
    "BestFitShape",
    "CodingKeys",
    "DateTime",
    "DynamicKey",
    "FileUpload",
    "Indirect",
    "Nullable",
];

/// The Swift naming rules (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct SwiftNaming;

fn digit_prefixed(name: &Name) -> Name {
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

/// Escapes a lower-case identifier: backticks for keywords, a trailing
/// `_` for names in [`RESERVED_MEMBERS`].
pub fn escape(ident: String) -> String {
    if RESERVED_MEMBERS.contains(&ident.as_str()) {
        format!("{ident}_")
    } else if KEYWORDS.contains(&ident.as_str()) {
        format!("`{ident}`")
    } else {
        ident
    }
}

/// The identifier without backticks (what `CodingKey` raw values and
/// `_`-prefixed storage names are built from).
pub fn unescape(ident: &str) -> &str {
    ident
        .strip_prefix('`')
        .and_then(|i| i.strip_suffix('`'))
        .unwrap_or(ident)
}

fn pascal(name: &Name) -> String {
    let p = digit_prefixed(name).pascal();
    if SHADOWING_TYPES.contains(&p.as_str()) {
        format!("{p}_")
    } else {
        p
    }
}

fn camel(name: &Name) -> String {
    escape(digit_prefixed(name).camel())
}

impl Naming for SwiftNaming {
    fn type_name(&self, name: &Name) -> String {
        pascal(name)
    }

    fn field_name(&self, name: &Name) -> String {
        camel(name)
    }

    fn variant_name(&self, name: &Name) -> String {
        camel(name)
    }

    fn operation_name(&self, name: &Name) -> String {
        camel(name)
    }

    fn param_name(&self, name: &Name) -> String {
        camel(name)
    }

    fn module_name(&self, name: &Name) -> String {
        pascal(name)
    }

    fn string_literal(&self, value: &str) -> String {
        let mut out = String::with_capacity(value.len() + 2);
        out.push('"');
        for c in value.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\0' => out.push_str("\\0"),
                c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                    out.push_str(&format!("\\u{{{:x}}}", c as u32));
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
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
        let r = SwiftNaming;
        // (input, field/variant, type)
        let cases = [
            ("type", "type", "Type_"),
            ("default", "`default`", "Default"),
            ("self", "self_", "Self_"),
            ("Self", "self_", "Self_"),
            ("init", "init_", "Init"),
            ("in", "`in`", "In"),
            ("Any", "any", "Any_"),
            ("1st", "v1st", "V1st"),
            ("fooBar", "fooBar", "FooBar"),
            ("HTTPServer", "httpServer", "HttpServer"),
            ("string", "string", "String_"),
            ("Date", "date", "Date_"),
            ("nullable", "nullable", "Nullable_"),
            ("best_fit_shape", "bestFitShape", "BestFitShape_"),
            ("hash value", "hashValue_", "HashValue"),
            ("raw_value", "rawValue_", "RawValue"),
            ("-", "minus", "Minus"),
            ("écoute", "écoute", "Écoute"),
        ];
        for (input, field, ty) in cases {
            assert_eq!(r.field_name(&n(input)), field, "field {input}");
            assert_eq!(r.type_name(&n(input)), ty, "type {input}");
            assert_eq!(r.variant_name(&n(input)), field, "variant {input}");
        }
        assert_eq!(r.module_name(&n("acme api")), "AcmeApi");
        assert_eq!(unescape("`default`"), "default");
        assert_eq!(unescape("plain"), "plain");
    }

    #[test]
    fn string_literals() {
        let r = SwiftNaming;
        assert_eq!(r.string_literal("a\"b\n"), "\"a\\\"b\\n\"");
        assert_eq!(r.string_literal("\\(x)"), "\"\\\\(x)\"");
        assert_eq!(r.string_literal("tab\t\u{1}"), "\"tab\\t\\u{1}\"");
        assert_eq!(r.string_literal("é€"), "\"é€\"");
    }
}
