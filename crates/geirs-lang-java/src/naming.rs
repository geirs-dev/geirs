//! Java naming: `UpperCamelCase` types and union variants,
//! `lowerCamelCase` fields (record components), parameters and methods,
//! `SCREAMING_SNAKE_CASE` enum constants, lower-case package segments (the
//! Google Java Style Guide, which Checkstyle's default naming checks follow).
//!
//! | Rule | Example |
//! |---|---|
//! | types, union variants: `UpperCamelCase` | `block object` → `BlockObject` |
//! | fields, parameters, methods: `lowerCamelCase` | `block id` → `blockId` |
//! | enum constants: `SCREAMING_SNAKE_CASE` ([`enum_constant`]) | `in progress` → `IN_PROGRESS` |
//! | package segment: lower case, words joined | `Acme API` → `acmeapi` |
//! | keyword or restricted identifier (`class`, `default`, `var`, `record`, …) | trailing `_`: `class_` |
//! | a member every object or every generated model has (`hashCode`, `toString`, `getClass`, `toJson`, `builder`, …), or a package root generated code qualifies names with (`java`, `com`) | trailing `_`: `hashCode_` |
//! | type name that shadows `java.lang`, the runtime or a nested class every record has (`String`, `Object`, `Override`, `Error`, `Nullable`, `Builder`, …) | trailing `_`: `Error_` |
//! | first word starts with a digit | prefix `v` / `V`: `1st` → `v1st` / `V1st` |
//!
//! Generated code refers to every type outside `java.lang` and the
//! package by its fully qualified name (`java.util.List`), so model names
//! never clash with imports.

use geirs_core::Name;
use geirs_plugin::Naming;

/// Java keywords, literals and restricted identifiers (`var`, `yield`,
/// `record`, `sealed`, `permits`; `_` cannot reach a cased name).
pub const KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "null",
    "package",
    "permits",
    "private",
    "protected",
    "public",
    "record",
    "return",
    "sealed",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "true",
    "try",
    "var",
    "void",
    "volatile",
    "while",
    "yield",
];

/// Member names a record component, method or parameter must not take:
/// the methods of `java.lang.Object` (record components cannot have these
/// names), the members every generated model declares, and the first
/// segment of the qualified names generated code writes (a field `java`
/// would obscure `java.util.List`).
pub const RESERVED_MEMBERS: &[&str] = &[
    "clone",
    "equals",
    "finalize",
    "getClass",
    "hashCode",
    "notify",
    "notifyAll",
    "toString",
    "wait",
    // generated on every model
    "toJson",
    "decodeJson",
    "builder",
    // package roots of qualified names
    "java",
    "javax",
    "com",
];

/// Type names generated code relies on (`java.lang` types it names without
/// qualification, the annotations it uses, and the models runtime): a spec
/// type with one of these names gets a trailing `_`.
pub const SHADOWING_TYPES: &[&str] = &[
    // java.lang
    "Boolean",
    "Byte",
    "Character",
    "CharSequence",
    "Class",
    "Deprecated",
    "Double",
    "Enum",
    "Error",
    "Exception",
    "Float",
    "FunctionalInterface",
    "IllegalArgumentException",
    "IllegalStateException",
    "Integer",
    "InterruptedException",
    "Iterable",
    "Long",
    "Math",
    "NullPointerException",
    "Number",
    "Object",
    "Override",
    "Record",
    "Runnable",
    "RuntimeException",
    "SafeVarargs",
    "Short",
    "String",
    "StringBuilder",
    "SuppressWarnings",
    "System",
    "Thread",
    "Throwable",
    "Void",
    // nested in every record and in the client
    "Builder",
    // the models runtime
    "Nullable",
    "FileUpload",
    "JsonDecodeException",
    "GeirsJson",
];

/// The Java naming rules.
#[derive(Debug, Clone, Copy, Default)]
pub struct JavaNaming;

fn digit_prefix(s: String, prefix: char) -> String {
    if s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("{prefix}{s}")
    } else {
        s
    }
}

fn member(name: &Name) -> String {
    let s = digit_prefix(name.camel(), 'v');
    if KEYWORDS.contains(&s.as_str()) || RESERVED_MEMBERS.contains(&s.as_str()) {
        format!("{s}_")
    } else {
        s
    }
}

/// An enum constant: `SCREAMING_SNAKE_CASE`, `V` before a digit.
pub fn enum_constant(name: &Name) -> String {
    digit_prefix(name.screaming_snake(), 'V')
}

impl Naming for JavaNaming {
    fn type_name(&self, name: &Name) -> String {
        let s = digit_prefix(name.pascal(), 'V');
        if SHADOWING_TYPES.contains(&s.as_str()) {
            format!("{s}_")
        } else {
            s
        }
    }

    fn field_name(&self, name: &Name) -> String {
        member(name)
    }

    fn variant_name(&self, name: &Name) -> String {
        self.type_name(name)
    }

    fn operation_name(&self, name: &Name) -> String {
        member(name)
    }

    fn param_name(&self, name: &Name) -> String {
        member(name)
    }

    fn module_name(&self, name: &Name) -> String {
        let s = digit_prefix(name.words.concat(), 'v');
        if KEYWORDS.contains(&s.as_str()) || RESERVED_MEMBERS.contains(&s.as_str()) {
            format!("{s}_")
        } else {
            s
        }
    }

    fn string_literal(&self, value: &str) -> String {
        string_literal(value)
    }
}

/// A Java string literal holding `value` exactly. Non-ASCII characters are
/// `\uXXXX` escapes (UTF-16 units), so the source reads the same in any
/// encoding; control characters use `\n`-style or octal escapes (a `\u000a`
/// escape would end the literal: Java translates them before lexing).
pub fn string_literal(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\{:03o}", c as u32));
            }
            c if c.is_ascii() => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

/// `ident` without a trailing escape `_` (`class_` → `class`).
pub fn unescape(ident: &str) -> &str {
    ident.strip_suffix('_').unwrap_or(ident)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table() {
        let n = JavaNaming;
        let rows: &[(&str, &str, &str, &str)] = &[
            // input, type, field, constant
            ("block_object", "BlockObject", "blockObject", "BLOCK_OBJECT"),
            ("class", "Class_", "class_", "CLASS"),
            ("default", "Default", "default_", "DEFAULT"),
            ("record", "Record_", "record_", "RECORD"),
            ("var", "Var", "var_", "VAR"),
            ("1st", "V1st", "v1st", "V1ST"),
            ("String", "String_", "string", "STRING"),
            ("Error", "Error_", "error", "ERROR"),
            ("Nullable", "Nullable_", "nullable", "NULLABLE"),
            ("hashCode", "HashCode", "hashCode_", "HASH_CODE"),
            ("to_json", "ToJson", "toJson_", "TO_JSON"),
            ("java", "Java", "java_", "JAVA"),
            ("Écoute", "Écoute", "écoute", "ÉCOUTE"),
            ("HTTPServer", "HttpServer", "httpServer", "HTTP_SERVER"),
        ];
        for (input, ty, field, constant) in rows {
            let name = Name::new(*input);
            assert_eq!(n.type_name(&name), *ty, "type {input}");
            assert_eq!(n.field_name(&name), *field, "field {input}");
            assert_eq!(enum_constant(&name), *constant, "constant {input}");
        }
        assert_eq!(n.module_name(&Name::new("Acme API")), "acmeapi");
        assert_eq!(n.module_name(&Name::new("1 api")), "v1api");
        assert_eq!(n.module_name(&Name::new("new")), "new_");
    }

    #[test]
    fn string_literals() {
        assert_eq!(string_literal("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(string_literal("é\n"), "\"\\u00e9\\n\"");
        assert_eq!(string_literal("\u{1}"), "\"\\001\"");
        assert_eq!(string_literal("😀"), "\"\\ud83d\\ude00\"");
        assert_eq!(string_literal("\\u0041"), "\"\\\\u0041\"");
    }

    #[test]
    fn every_keyword_is_escaped() {
        for k in KEYWORDS {
            let f = JavaNaming.field_name(&Name::new(*k));
            assert!(!KEYWORDS.contains(&f.as_str()), "{k} -> {f}");
        }
    }
}
