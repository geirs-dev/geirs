//! TypeScript naming.
//!
//! | Rule | Example |
//! |---|---|
//! | types, enum members, union variants: `PascalCase` | `block object` → `BlockObject` |
//! | fields, parameters, functions: `camelCase` | `page size` → `pageSize` |
//! | modules (file stems): `camelCase` | `block object` → `blockObject` (`models/blockObject.ts`) |
//! | first word starts with a digit (or a character that cannot start an identifier) | prefix `v` / `V`: `1st` → `v1st` / `V1st` |
//! | function named like a reserved word or a runtime helper of the generated code | trailing `_`: `delete` → `delete_`, `sendRequest` → `sendRequest_` |
//! | type named like a global or a runtime export (`Date`, `Error`, `Record`, `Headers`, `ApiError`, `Client`, …) | suffix `Model`: `Date` → `DateModel` |
//! | module stem that is `index` or a Windows device name (`con`, `nul`, …) | trailing `_` |
//! | property names (fields, parameters) | never escaped: TypeScript accepts reserved words as property names |
//! | string literal | a JSON string (`"a\"b"`), line and paragraph separators escaped |
//!
//! Escaping can make two names equal (`Date` → `DateModel` next to a
//! schema named `DateModel`); the emitters report that as
//! `E-NAME-COLLISION`.

use geirs_core::Name;
use geirs_plugin::Naming;

/// Words that cannot be the name of a binding (function, variable) in an
/// ES module: ECMAScript reserved words, strict-mode reserved words,
/// `await` (module code), `arguments`, `eval`, and the literals.
pub const RESERVED: &[&str] = &[
    "arguments",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "eval",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// `PascalCase` names a model type must not take: globals the generated
/// code (or a user of it) refers to, TypeScript's utility types, and the
/// public names of the generated runtime. A type with one of these names
/// gets the suffix `Model`.
pub const RESERVED_TYPES: &[&str] = &[
    // ECMAScript and TypeScript globals.
    "AbortController",
    "AbortSignal",
    "Array",
    "ArrayBuffer",
    "Awaited",
    "BigInt",
    "Blob",
    "BodyInit",
    "Boolean",
    "DOMException",
    "DataView",
    "Date",
    "Error",
    "Exclude",
    "Extract",
    "File",
    "FormData",
    "Function",
    "Headers",
    "HeadersInit",
    "Infinity",
    "Intl",
    "Iterable",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "NonNullable",
    "Number",
    "Object",
    "Omit",
    "Parameters",
    "Partial",
    "Pick",
    "Promise",
    "PromiseLike",
    "Proxy",
    "RangeError",
    "Readonly",
    "Record",
    "Reflect",
    "RegExp",
    "Request",
    "RequestCredentials",
    "RequestInit",
    "Required",
    "Response",
    "ReturnType",
    "Set",
    "String",
    "Symbol",
    "SyntaxError",
    "TextDecoder",
    "TextEncoder",
    "TypeError",
    "URL",
    "URLSearchParams",
    "Uint8Array",
    "WeakMap",
    "WeakSet",
    // Public names of the generated runtime.
    "ApiClient",
    "ApiError",
    "BasicCredential",
    "Client",
    "ClientConfig",
    "Credential",
    "Credentials",
    "DecodeError",
    "Decoder",
    "EventDecoder",
    "EventKind",
    "EventStream",
    "FileUpload",
    "JsonLines",
    "LineDecoder",
    "Mutable",
    "NamedFile",
    "RawResponse",
    "RequestError",
    "RequestOptions",
    "RequestSpec",
    "Scheme",
    "SseEvent",
    "StreamDecodeError",
    "Style",
    "ValidationError",
    "ValidationIssue",
];

/// Runtime helpers the generated operation modules import by name: an
/// operation function with one of these names gets a trailing `_`.
pub const RUNTIME_FUNCTIONS: &[&str] = &[
    "bytesBody",
    "cookieArray",
    "cookieObject",
    "createApiClient",
    "createClient",
    "errorBody",
    "eventStream",
    "eventValue",
    "fileText",
    "formBody",
    "formFile",
    "formJson",
    "formText",
    "headerArray",
    "headerObject",
    "jsonItems",
    "jsonLines",
    "jsonPairs",
    "parseJson",
    "pathArray",
    "pathObject",
    "pathScalar",
    "queryArray",
    "queryObject",
    "queryScalar",
    "responseText",
    "sendRequest",
    "v",
    "validateBody",
    "z",
];

/// Module stems that cannot be used as file names: the barrels' `index`
/// and the Windows device names.
pub(crate) const RESERVED_MODULES: &[&str] = &[
    "aux", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "con", "index",
    "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9", "nul", "prn",
];

/// The TypeScript naming rules (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct TsNaming;

/// `true` when `s` can start an identifier as it is.
fn starts_ok(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
}

/// `PascalCase`, prefixed with `V` when the first word does not start with
/// a letter.
pub fn pascal(name: &Name) -> String {
    let s = name.pascal();
    if s.is_empty() {
        return "V".to_owned();
    }
    if starts_ok(&s) { s } else { format!("V{s}") }
}

/// `camelCase`, prefixed with `v` when the first word does not start with
/// a letter.
pub fn camel(name: &Name) -> String {
    let s = name.camel();
    if s.is_empty() {
        return "v".to_owned();
    }
    if starts_ok(&s) {
        s
    } else {
        let mut words = vec!["v".to_owned()];
        words.extend(name.words.iter().cloned());
        Name::from_words(name.original.clone(), words).camel()
    }
}

/// `true` when `s` is a valid identifier name (`IdentifierName`, ASCII
/// approximation plus Unicode letters): property names that are not need
/// quotes.
pub fn is_identifier(s: &str) -> bool {
    starts_ok(s)
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// A property key in an object literal or type: the name itself when it
/// is an identifier, else a string literal.
pub fn property_key(s: &str) -> String {
    if is_identifier(s) {
        s.to_owned()
    } else {
        quote(s)
    }
}

/// A string literal as Biome writes it: double quotes, unless the value
/// holds more double than single quotes (then single quotes, which need
/// fewer escapes).
pub fn quote(value: &str) -> String {
    let doubles = value.matches('"').count();
    let singles = value.matches('\'').count();
    let q = if doubles > singles { '\'' } else { '"' };
    let mut out = String::with_capacity(value.len() + 2);
    out.push(q);
    for c in value.chars() {
        match c {
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

impl Naming for TsNaming {
    fn type_name(&self, name: &Name) -> String {
        let s = pascal(name);
        if RESERVED_TYPES.contains(&s.as_str()) {
            format!("{s}Model")
        } else {
            s
        }
    }

    fn field_name(&self, name: &Name) -> String {
        camel(name)
    }

    fn variant_name(&self, name: &Name) -> String {
        pascal(name)
    }

    fn operation_name(&self, name: &Name) -> String {
        let s = camel(name);
        if RESERVED.contains(&s.as_str()) || RUNTIME_FUNCTIONS.contains(&s.as_str()) {
            format!("{s}_")
        } else {
            s
        }
    }

    fn param_name(&self, name: &Name) -> String {
        camel(name)
    }

    fn module_name(&self, name: &Name) -> String {
        let s = camel(name);
        if RESERVED_MODULES.contains(&s.to_lowercase().as_str()) {
            format!("{s}_")
        } else {
            s
        }
    }

    fn string_literal(&self, value: &str) -> String {
        quote(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table() {
        let n = TsNaming;
        let cases: &[(&str, &str, &str, &str, &str)] = &[
            // input, type, field, operation, module
            (
                "block_object",
                "BlockObject",
                "blockObject",
                "blockObject",
                "blockObject",
            ),
            (
                "HTTPServer",
                "HttpServer",
                "httpServer",
                "httpServer",
                "httpServer",
            ),
            ("1st", "V1st", "v1st", "v1st", "v1st"),
            ("delete", "Delete", "delete", "delete_", "delete"),
            ("default", "Default", "default", "default_", "default"),
            ("Date", "DateModel", "date", "date", "date"),
            ("error", "ErrorModel", "error", "error", "error"),
            (
                "api_error",
                "ApiErrorModel",
                "apiError",
                "apiError",
                "apiError",
            ),
            (
                "send_request",
                "SendRequest",
                "sendRequest",
                "sendRequest_",
                "sendRequest",
            ),
            ("index", "Index", "index", "index", "index_"),
            ("CON", "Con", "con", "con", "con_"),
            ("écoute", "Écoute", "écoute", "écoute", "écoute"),
            ("type", "Type", "type", "type", "type"),
        ];
        for (input, ty, field, op, module) in cases {
            let name = Name::new(*input);
            assert_eq!(n.type_name(&name), *ty, "type {input}");
            assert_eq!(n.field_name(&name), *field, "field {input}");
            assert_eq!(n.operation_name(&name), *op, "operation {input}");
            assert_eq!(n.module_name(&name), *module, "module {input}");
        }
        assert_eq!(n.variant_name(&Name::for_value("-")), "Minus");
        assert_eq!(n.variant_name(&Name::for_value("2")), "V2");
        assert_eq!(
            n.string_literal("a'b\\\n\u{2028}\u{1}"),
            "\"a'b\\\\\\n\\u2028\\u0001\""
        );
        // More double than single quotes: single quotes (as Biome writes it).
        assert_eq!(n.string_literal("a\"b"), "'a\"b'");
        assert_eq!(n.string_literal("a\"b'c"), "\"a\\\"b'c\"");
    }

    #[test]
    fn property_keys() {
        assert_eq!(property_key("name"), "name");
        assert_eq!(property_key("$ref"), "$ref");
        assert_eq!(property_key("a-b"), "\"a-b\"");
        assert_eq!(property_key("1x"), "\"1x\"");
        assert_eq!(property_key(""), "\"\"");
    }
}
