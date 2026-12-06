//! Kotlin naming (the Kotlin coding conventions): `UpperCamelCase` types,
//! enum entries and union variants (nested classes and objects),
//! `lowerCamelCase` properties, parameters and functions.
//!
//! | Rule | Example |
//! |---|---|
//! | types, enum entries, union variants: `UpperCamelCase` | `block object` → `BlockObject` |
//! | properties, parameters, functions: `lowerCamelCase` | `block id` → `blockId` |
//! | hard keyword | `` `when` `` (backticks) |
//! | a name the generated code defines on every type (`Serializer`, `Companion`) or that shadows the standard library, kotlinx.serialization, `java.time`/`java.util` or the runtime (`String`, `List`, `Result`, `JsonElement`, `UUID`, `Nullable`, …) | trailing `_`: `String_` |
//! | first word starts with a digit | prefix `v` / `V`: `1st` → `v1st` / `V1st` |
//!
//! `@SerialName` carries the wire name whenever the Kotlin name (without
//! backticks) differs from it.

use geirs_core::Name;
use geirs_plugin::Naming;

/// Kotlin hard keywords: they cannot be identifiers without backticks.
/// Soft and modifier keywords (`value`, `data`, `open`, …) are valid names.
pub const KEYWORDS: &[&str] = &[
    "as",
    "break",
    "class",
    "continue",
    "do",
    "else",
    "false",
    "for",
    "fun",
    "if",
    "in",
    "interface",
    "is",
    "null",
    "object",
    "package",
    "return",
    "super",
    "this",
    "throw",
    "true",
    "try",
    "typealias",
    "typeof",
    "val",
    "var",
    "when",
    "while",
];

/// Type names the generated code and the runtime rely on: a spec type with
/// one of these names gets a trailing `_`.
pub const SHADOWING_TYPES: &[&str] = &[
    // kotlin
    "Any",
    "Array",
    "Boolean",
    "Byte",
    "ByteArray",
    "Char",
    "CharSequence",
    "Collection",
    "Comparable",
    "Deprecated",
    "Double",
    "Enum",
    "Exception",
    "Float",
    "Int",
    "Iterable",
    "Lazy",
    "List",
    "Long",
    "Map",
    "Nothing",
    "Number",
    "OptIn",
    "Pair",
    "Result",
    "Sequence",
    "Set",
    "Short",
    "String",
    "Suppress",
    "Throwable",
    "UByte",
    "UInt",
    "ULong",
    "UShort",
    "Unit",
    // kotlinx.serialization
    "Decoder",
    "EncodeDefault",
    "Encoder",
    "ExperimentalSerializationApi",
    "Json",
    "JsonArray",
    "JsonDecoder",
    "JsonElement",
    "JsonEncoder",
    "JsonIgnoreUnknownKeys",
    "JsonNull",
    "JsonObject",
    "JsonPrimitive",
    "KSerializer",
    "KeepGeneratedSerializer",
    "SerialDescriptor",
    "SerialName",
    "Serializable",
    "SerializationException",
    "Transient",
    "UseSerializers",
    // java
    "OffsetDateTime",
    "UUID",
    // generated code and the runtime
    "BestFitAttempt",
    "BestFitShape",
    "Companion",
    "FileUpload",
    "Nullable",
    "Serializer",
];

/// The Kotlin naming rules (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct KotlinNaming;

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

/// Escapes a lower-case identifier: backticks for hard keywords.
pub fn escape(ident: String) -> String {
    if KEYWORDS.contains(&ident.as_str()) {
        format!("`{ident}`")
    } else {
        ident
    }
}

/// The identifier without backticks (what serial names are compared with).
pub fn unescape(ident: &str) -> &str {
    ident
        .strip_prefix('`')
        .and_then(|i| i.strip_suffix('`'))
        .unwrap_or(ident)
}

fn pascal(name: &Name) -> String {
    let p = digit_prefixed(name).pascal();
    if p.is_empty() {
        return "Value".to_owned();
    }
    if SHADOWING_TYPES.contains(&p.as_str()) {
        format!("{p}_")
    } else {
        p
    }
}

fn camel(name: &Name) -> String {
    let c = digit_prefixed(name).camel();
    if c.is_empty() {
        return "value".to_owned();
    }
    escape(c)
}

impl Naming for KotlinNaming {
    fn type_name(&self, name: &Name) -> String {
        pascal(name)
    }

    fn field_name(&self, name: &Name) -> String {
        camel(name)
    }

    /// Enum entries and union variants are classes or objects nested in
    /// the type: `UpperCamelCase`.
    fn variant_name(&self, name: &Name) -> String {
        pascal(name)
    }

    fn operation_name(&self, name: &Name) -> String {
        camel(name)
    }

    fn param_name(&self, name: &Name) -> String {
        camel(name)
    }

    /// A Kotlin package segment: the words in lower case, joined.
    fn module_name(&self, name: &Name) -> String {
        let s: String = digit_prefixed(name)
            .words
            .iter()
            .flat_map(|w| w.chars())
            .filter(char::is_ascii_alphanumeric)
            .flat_map(char::to_lowercase)
            .collect();
        if s.is_empty() { "api".to_owned() } else { s }
    }

    fn string_literal(&self, value: &str) -> String {
        let mut out = String::with_capacity(value.len() + 2);
        out.push('"');
        for c in value.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '$' => out.push_str("\\$"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{8}' => out.push_str("\\b"),
                c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
}

/// `true` when `text` contains `word` as a whole identifier.
pub fn has_word(text: &str, word: &str) -> bool {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + word.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

/// The package as Kotlin code: keyword segments in backticks.
pub fn package_code(package: &str) -> String {
    package
        .split('.')
        .map(|s| {
            if KEYWORDS.contains(&s) {
                format!("`{s}`")
            } else {
                s.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> Name {
        Name::for_value(s)
    }

    #[test]
    fn table() {
        let r = KotlinNaming;
        // (input, field, type and variant)
        let cases = [
            ("type", "type", "Type"),
            ("when", "`when`", "When"),
            ("object", "`object`", "Object"),
            ("value", "value", "Value"),
            ("in", "`in`", "In"),
            ("Any", "any", "Any_"),
            ("1st", "v1st", "V1st"),
            ("fooBar", "fooBar", "FooBar"),
            ("HTTPServer", "httpServer", "HttpServer"),
            ("string", "string", "String_"),
            ("list", "list", "List_"),
            ("nullable", "nullable", "Nullable_"),
            ("best_fit_shape", "bestFitShape", "BestFitShape_"),
            ("best_fit_attempt", "bestFitAttempt", "BestFitAttempt_"),
            ("serializer", "serializer", "Serializer_"),
            ("companion", "companion", "Companion_"),
            ("uuid", "uuid", "Uuid"),
            ("-", "minus", "Minus"),
            ("écoute", "écoute", "Écoute"),
        ];
        for (input, field, ty) in cases {
            assert_eq!(r.field_name(&n(input)), field, "field {input}");
            assert_eq!(r.type_name(&n(input)), ty, "type {input}");
            assert_eq!(r.variant_name(&n(input)), ty, "variant {input}");
        }
        assert_eq!(r.module_name(&n("acme api")), "acmeapi");
        assert_eq!(r.module_name(&n("2 fast")), "v2fast");
        assert_eq!(unescape("`when`"), "when");
        assert_eq!(unescape("plain"), "plain");
    }

    #[test]
    fn string_literals() {
        let r = KotlinNaming;
        assert_eq!(r.string_literal("a\"b\n"), "\"a\\\"b\\n\"");
        assert_eq!(r.string_literal("${x}"), "\"\\${x}\"");
        assert_eq!(r.string_literal("tab\t\u{1}"), "\"tab\\t\\u0001\"");
        assert_eq!(r.string_literal("é€"), "\"é€\"");
    }
}
