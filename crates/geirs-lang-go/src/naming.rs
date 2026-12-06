//! Go naming: exported `PascalCase` types, fields, constants and methods
//! (with Go's initialisms), `camelCase` parameters and locals, lowercase
//! package names.
//!
//! | Rule | Example |
//! |---|---|
//! | types, fields, variants, operations: `PascalCase` | `block object` → `BlockObject` |
//! | initialisms stay upper case (and keep a plural `s`) | `user id` → `UserID`, `api urls` → `APIURLs` |
//! | parameters and locals: `camelCase` | `page size` → `pageSize`, `user id` → `userID`, `id` → `id` |
//! | package and module stems: lowercase, no separators | `acme client` → `acmeclient` |
//! | keyword or predeclared name used as a parameter | trailing `_`: `type` → `type_`, `string` → `string_` |
//! | first word starts with a digit | prefix `v`: `1st` → `V1st` / `v1st` |
//! | first letter has no upper case form (CJK, …) | prefix `X`: `日本` → `X日本` |
//! | type name equal to a name `model_runtime.go` declares (`Date`, `Nullable`, …) | suffix `Type`: `Date` → `DateType` |
//! | field named like a generated method (`MarshalJSON`, `UnmarshalJSONFrom`, …) | suffix `Field` |
//!
//! Exported names never clash with Go keywords or predeclared identifiers
//! (those are lower case), so only parameters and locals need escaping.

use geirs_core::Name;
use geirs_plugin::Naming;

/// Go keywords.
pub const KEYWORDS: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "map",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "type",
    "var",
];

/// Predeclared identifiers a parameter or local must not shadow.
pub const PREDECLARED: &[&str] = &[
    "any",
    "append",
    "bool",
    "byte",
    "cap",
    "clear",
    "close",
    "comparable",
    "complex",
    "complex128",
    "complex64",
    "copy",
    "delete",
    "error",
    "false",
    "float32",
    "float64",
    "imag",
    "int",
    "int16",
    "int32",
    "int64",
    "int8",
    "iota",
    "len",
    "make",
    "max",
    "min",
    "new",
    "nil",
    "panic",
    "print",
    "println",
    "real",
    "recover",
    "rune",
    "string",
    "true",
    "uint",
    "uint16",
    "uint32",
    "uint64",
    "uint8",
    "uintptr",
];

/// Exported names `model_runtime.go` may declare. A schema with one of these
/// names gets the suffix `Type`.
pub const RUNTIME_NAMES: &[&str] = &[
    "Date",
    "FileUpload",
    "Nullable",
    "NullableNull",
    "NullableValue",
];

/// Initialisms kept in capitals (the `golint` list).
const INITIALISMS: &[&str] = &[
    "acl", "api", "ascii", "cpu", "css", "dns", "eof", "guid", "html", "http", "https", "id", "ip",
    "json", "lhs", "qps", "ram", "rhs", "rpc", "sla", "smtp", "sql", "ssh", "tcp", "tls", "ttl",
    "udp", "ui", "uid", "uri", "url", "utf8", "uuid", "vm", "xml", "xmpp", "xsrf", "xss",
];

/// Methods the generated code defines on structs.
const GENERATED_METHODS: &[&str] = &["MarshalJSON", "UnmarshalJSON", "UnmarshalJSONFrom"];

/// The Go naming rules (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct GoNaming;

/// Keeps characters Go accepts in identifiers: ASCII letters and digits,
/// and non-ASCII alphabetic characters (digits like `½` are dropped).
fn clean(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_ascii_alphanumeric() || (!c.is_ascii() && c.is_alphabetic()))
        .collect()
}

fn words(name: &Name) -> Vec<String> {
    let mut words: Vec<String> = name
        .words
        .iter()
        .map(|w| clean(w))
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        words.push("x".to_owned());
    }
    if words[0].starts_with(|c: char| c.is_ascii_digit()) {
        words[0] = format!("v{}", words[0]);
    }
    words
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// One word in an exported name: initialisms in capitals (`id` → `ID`,
/// `ids` → `IDs`), the rest capitalized.
fn exported_word(word: &str) -> String {
    if INITIALISMS.contains(&word) {
        return word.to_uppercase();
    }
    if let Some(stem) = word.strip_suffix('s')
        && INITIALISMS.contains(&stem)
    {
        return format!("{}s", stem.to_uppercase());
    }
    capitalize(word)
}

/// `PascalCase` with initialisms; always starts with an upper-case letter.
pub fn pascal(name: &Name) -> String {
    let p: String = words(name).iter().map(|w| exported_word(w)).collect();
    if p.starts_with(char::is_uppercase) {
        p
    } else {
        format!("X{p}")
    }
}

/// `camelCase` with initialisms after the first word; first letter lower
/// case; keywords and predeclared names get a trailing `_`.
pub fn camel(name: &Name) -> String {
    let ws = words(name);
    let mut out = String::new();
    for (i, w) in ws.iter().enumerate() {
        if i == 0 {
            out.push_str(w);
        } else {
            out.push_str(&exported_word(w));
        }
    }
    if KEYWORDS.contains(&out.as_str()) || PREDECLARED.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// A valid lower-case package name from arbitrary text.
pub fn package_ident(text: &str) -> String {
    let mut out: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if out.is_empty() {
        out.push_str("client");
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'v');
    }
    if KEYWORDS.contains(&out.as_str()) || PREDECLARED.contains(&out.as_str()) || out == "main" {
        out.push_str("pkg");
    }
    out
}

/// A Go interpreted string literal holding `value` exactly.
pub fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            // The byte-order mark and line separators are legal in a string
            // literal but invisible: spell them out.
            '\u{feff}' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Naming for GoNaming {
    fn type_name(&self, name: &Name) -> String {
        let p = pascal(name);
        if RUNTIME_NAMES.contains(&p.as_str()) {
            format!("{p}Type")
        } else {
            p
        }
    }

    fn field_name(&self, name: &Name) -> String {
        let p = pascal(name);
        if GENERATED_METHODS.contains(&p.as_str()) {
            format!("{p}Field")
        } else {
            p
        }
    }

    fn variant_name(&self, name: &Name) -> String {
        pascal(name)
    }

    fn operation_name(&self, name: &Name) -> String {
        pascal(name)
    }

    fn param_name(&self, name: &Name) -> String {
        camel(name)
    }

    fn module_name(&self, name: &Name) -> String {
        package_ident(&name.words.join(""))
    }

    fn string_literal(&self, value: &str) -> String {
        quote(value)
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
        let r = GoNaming;
        // (input, type, field, param)
        let cases = [
            ("type", "Type", "Type", "type_"),
            ("string", "String", "String", "string_"),
            ("func", "Func", "Func", "func_"),
            ("userId", "UserID", "UserID", "userID"),
            ("id", "ID", "ID", "id"),
            ("api_urls", "APIURLs", "APIURLs", "apiURLs"),
            ("httpServer", "HTTPServer", "HTTPServer", "httpServer"),
            ("uuid", "UUID", "UUID", "uuid"),
            ("1st", "V1st", "V1st", "v1st"),
            ("fooBar", "FooBar", "FooBar", "fooBar"),
            ("-", "Minus", "Minus", "minus"),
            ("Date", "DateType", "Date", "date"),
            ("nullable", "NullableType", "Nullable", "nullable"),
            (
                "marshal_json",
                "MarshalJSON",
                "MarshalJSONField",
                "marshalJSON",
            ),
            ("écoute", "Écoute", "Écoute", "écoute"),
            ("日本", "X日本", "X日本", "日本"),
            ("ids", "IDs", "IDs", "ids"),
            ("error", "Error", "Error", "error_"),
        ];
        for (input, ty, field, param) in cases {
            assert_eq!(r.type_name(&n(input)), ty, "type {input}");
            assert_eq!(r.field_name(&n(input)), field, "field {input}");
            assert_eq!(r.param_name(&n(input)), param, "param {input}");
        }
        assert_eq!(r.variant_name(&n("in progress")), "InProgress");
        assert_eq!(r.operation_name(&n("list documents")), "ListDocuments");
        assert_eq!(r.module_name(&n("acme-client")), "acmeclient");
        assert_eq!(r.module_name(&n("type")), "typepkg");
        assert_eq!(r.module_name(&n("2fa")), "v2fa");
    }

    #[test]
    fn literals() {
        assert_eq!(quote("a\"b\n\\"), "\"a\\\"b\\n\\\\\"");
        assert_eq!(quote("tab\there"), "\"tab\\there\"");
        assert_eq!(quote("\u{1}é"), "\"\\x01é\"");
    }

    #[test]
    fn package_names() {
        assert_eq!(package_ident("acme-go"), "acmego");
        assert_eq!(package_ident("My_Pkg"), "my_pkg");
        assert_eq!(package_ident("---"), "client");
        assert_eq!(package_ident("go"), "gopkg");
    }
}
