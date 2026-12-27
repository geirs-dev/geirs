//! Python naming: `snake_case` values, `PascalCase` types and variants,
//! `UPPER_SNAKE_CASE` enum members, a trailing `_` for reserved words.
//!
//! | Rule | Example |
//! |---|---|
//! | fields, params, functions, modules: `snake_case` | `block id` → `block_id` |
//! | types, variants: `PascalCase` | `block object` → `BlockObject` |
//! | enum members: `UPPER_SNAKE_CASE` ([`enum_member`]) | `in progress` → `IN_PROGRESS` |
//! | fields: keyword, builtin the class body uses, imported module name or `BaseModel` attribute | `from` → `from_`, `list` → `list_`, `copy` → `copy_`, but `id` and `type` stay |
//! | params, functions, modules: the same, and every other builtin or soft keyword (ruff `A001`, `A002`) | `id` → `id_`, `type` → `type_` |
//! | type name that is a keyword, constant or builtin exception | `None` → `NoneModel`, `Warning` → `WarningModel` (a `_` suffix would break CapWords) |
//! | first word starts with a digit | prefix `v` / `V`: `1st` → `v1st` / `V1st` / `V1ST` |
//!
//! The pydantic backend adds `Field(alias="…")` whenever the identifier
//! differs from the wire name.

use geirs_core::Name;
use geirs_plugin::Naming;

/// Hard keywords (`keyword.kwlist`, Python 3.13).
pub const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// Soft keywords (`keyword.softkwlist`) and `_`.
pub const SOFT_KEYWORDS: &[&str] = &["_", "case", "match", "type"];

/// Lower-case builtins: a parameter, function or module must not shadow one.
pub const BUILTINS: &[&str] = &[
    "abs",
    "aiter",
    "all",
    "anext",
    "any",
    "ascii",
    "bin",
    "bool",
    "breakpoint",
    "bytearray",
    "bytes",
    "callable",
    "chr",
    "classmethod",
    "compile",
    "complex",
    "copyright",
    "credits",
    "delattr",
    "dict",
    "dir",
    "divmod",
    "enumerate",
    "eval",
    "exec",
    "exit",
    "filter",
    "float",
    "format",
    "frozenset",
    "getattr",
    "globals",
    "hasattr",
    "hash",
    "help",
    "hex",
    "id",
    "input",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "license",
    "list",
    "locals",
    "map",
    "max",
    "memoryview",
    "min",
    "next",
    "object",
    "oct",
    "open",
    "ord",
    "pow",
    "print",
    "property",
    "quit",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "slice",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "vars",
    "zip",
];

/// The builtins that annotations and decorators use. A class body resolves
/// them, so after a field named `list`, `tags: list[int]` means the field.
pub const CLASS_BODY_BUILTINS: &[&str] = &[
    "bool",
    "bytearray",
    "bytes",
    "classmethod",
    "complex",
    "dict",
    "float",
    "frozenset",
    "int",
    "list",
    "memoryview",
    "object",
    "property",
    "set",
    "staticmethod",
    "str",
    "tuple",
];

/// Modules the generated code refers to by name. A type from
/// `[targets.types]` may still import `datetime` without the alias.
pub const MODULES: &[&str] = &[
    "annotations",
    "dataclasses",
    "datetime",
    "dt",
    "enum",
    "pydantic",
    "typing",
    "typing_extensions",
    "uuid",
];

/// Attributes of `pydantic.BaseModel` a field must not shadow.
pub const BASE_MODEL_ATTRS: &[&str] = &[
    "construct",
    "copy",
    "dict",
    "from_orm",
    "json",
    "model_computed_fields",
    "model_config",
    "model_construct",
    "model_copy",
    "model_dump",
    "model_dump_json",
    "model_extra",
    "model_fields",
    "model_fields_set",
    "model_json_schema",
    "model_parametrized_name",
    "model_post_init",
    "model_rebuild",
    "model_validate",
    "model_validate_json",
    "model_validate_strings",
    "parse_file",
    "parse_obj",
    "parse_raw",
    "schema",
    "schema_json",
    "update_forward_refs",
    "validate",
];

/// Type names that are keywords, constants or builtin exceptions (a class
/// of that name would shadow the builtin).
const TYPE_RESERVED: &[&str] = &[
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "BaseException",
    "BaseExceptionGroup",
    "BlockingIOError",
    "BrokenPipeError",
    "BufferError",
    "BytesWarning",
    "ChildProcessError",
    "ConnectionAbortedError",
    "ConnectionError",
    "ConnectionRefusedError",
    "ConnectionResetError",
    "DeprecationWarning",
    "EOFError",
    "Ellipsis",
    "EncodingWarning",
    "EnvironmentError",
    "Exception",
    "ExceptionGroup",
    "False",
    "FileExistsError",
    "FileNotFoundError",
    "FloatingPointError",
    "FutureWarning",
    "GeneratorExit",
    "IOError",
    "ImportError",
    "ImportWarning",
    "IndentationError",
    "IndexError",
    "InterruptedError",
    "IsADirectoryError",
    "KeyError",
    "KeyboardInterrupt",
    "LookupError",
    "MemoryError",
    "ModuleNotFoundError",
    "NameError",
    "None",
    "NotADirectoryError",
    "NotImplemented",
    "NotImplementedError",
    "OSError",
    "OverflowError",
    "PendingDeprecationWarning",
    "PermissionError",
    "ProcessLookupError",
    "PythonFinalizationError",
    "RecursionError",
    "ReferenceError",
    "ResourceWarning",
    "RuntimeError",
    "RuntimeWarning",
    "StopAsyncIteration",
    "StopIteration",
    "SyntaxError",
    "SyntaxWarning",
    "SystemError",
    "SystemExit",
    "TabError",
    "TimeoutError",
    "True",
    "TypeError",
    "UnboundLocalError",
    "UnicodeDecodeError",
    "UnicodeEncodeError",
    "UnicodeError",
    "UnicodeTranslateError",
    "UnicodeWarning",
    "UserWarning",
    "ValueError",
    "Warning",
    "WindowsError",
    "ZeroDivisionError",
];

/// The Python naming rules (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct PythonNaming;

fn digit_prefixed(name: &Name, prefix: &str) -> Name {
    let starts_with_digit = name
        .words
        .first()
        .and_then(|w| w.chars().next())
        .is_some_and(|c| c.is_ascii_digit());
    if starts_with_digit {
        let mut words = name.words.clone();
        words[0] = format!("{prefix}{}", words[0]);
        Name::from_words(name.original.clone(), words)
    } else {
        name.clone()
    }
}

/// `true` for an identifier a parameter, function or module must not use.
pub fn is_reserved(ident: &str) -> bool {
    is_reserved_field(ident) || SOFT_KEYWORDS.contains(&ident) || BUILTINS.contains(&ident)
}

/// `true` for an identifier a field must not use.
pub fn is_reserved_field(ident: &str) -> bool {
    KEYWORDS.contains(&ident)
        || ident == "_"
        || CLASS_BODY_BUILTINS.contains(&ident)
        || MODULES.contains(&ident)
        || BASE_MODEL_ATTRS.contains(&ident)
        || AMBIGUOUS_VALUES.contains(&ident)
}

/// Value names pycodestyle calls ambiguous (ruff `E741`, `E743`): `l`
/// (`I` and `O` cannot come out of `snake_case`).
const AMBIGUOUS_VALUES: &[&str] = &["l"];

/// Class names pycodestyle calls ambiguous (ruff `E742`).
const AMBIGUOUS_TYPES: &[&str] = &["I", "O"];

/// A parameter, function or module: `snake_case`, reserved words get a
/// trailing `_`.
pub fn value_name(name: &Name) -> String {
    escaped(name, is_reserved)
}

/// A field: like [`value_name`], but a builtin that a class body does not use
/// stays as it is (`id`, `type`).
pub fn field_name(name: &Name) -> String {
    escaped(name, is_reserved_field)
}

fn escaped(name: &Name, reserved: fn(&str) -> bool) -> String {
    let s = digit_prefixed(name, "v").snake();
    if reserved(&s) { format!("{s}_") } else { s }
}

/// A type identifier: `PascalCase`.
pub fn type_name(name: &Name) -> String {
    let p = variant_part(name);
    if TYPE_RESERVED.contains(&p.as_str()) || AMBIGUOUS_TYPES.contains(&p.as_str()) {
        format!("{p}Model")
    } else {
        p
    }
}

/// `PascalCase` without escaping: the part of a compound name
/// (`ShapeNone`).
pub fn variant_part(name: &Name) -> String {
    digit_prefixed(name, "V").pascal()
}

/// An enum member: `UPPER_SNAKE_CASE` (never a keyword, never a method of
/// `str` or `int`).
pub fn enum_member(name: &Name) -> String {
    digit_prefixed(name, "V").screaming_snake()
}

impl Naming for PythonNaming {
    fn type_name(&self, name: &Name) -> String {
        type_name(name)
    }

    fn field_name(&self, name: &Name) -> String {
        field_name(name)
    }

    fn variant_name(&self, name: &Name) -> String {
        type_name(name)
    }

    fn operation_name(&self, name: &Name) -> String {
        value_name(name)
    }

    fn param_name(&self, name: &Name) -> String {
        value_name(name)
    }

    fn module_name(&self, name: &Name) -> String {
        value_name(name)
    }

    fn string_literal(&self, value: &str) -> String {
        let mut out = String::with_capacity(value.len() + 2);
        out.push('"');
        for c in value.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                    out.push_str(&format!("\\u{:04x}", c as u32));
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
        let p = PythonNaming;
        // (input, value, type, enum member)
        let cases = [
            ("type", "type_", "Type", "TYPE"),
            ("id", "id_", "Id", "ID"),
            ("list", "list_", "List", "LIST"),
            ("from", "from_", "From", "FROM"),
            ("class", "class_", "Class", "CLASS"),
            ("None", "none", "NoneModel", "NONE"),
            ("True", "true", "TrueModel", "TRUE"),
            ("Warning", "warning", "WarningModel", "WARNING"),
            ("print", "print_", "Print", "PRINT"),
            ("copy", "copy_", "Copy", "COPY"),
            ("schema", "schema_", "Schema", "SCHEMA"),
            ("datetime", "datetime_", "Datetime", "DATETIME"),
            ("typing", "typing_", "Typing", "TYPING"),
            ("model_dump", "model_dump_", "ModelDump", "MODEL_DUMP"),
            ("1st", "v1st", "V1st", "V1ST"),
            ("fooBar", "foo_bar", "FooBar", "FOO_BAR"),
            ("count", "count", "Count", "COUNT"),
            ("-", "minus", "Minus", "MINUS"),
            ("écoute", "écoute", "Écoute", "ÉCOUTE"),
            // ruff E741/E742/E743: `l`, `I` and `O` are ambiguous names.
            ("l", "l_", "L", "L"),
            ("I", "i", "IModel", "I"),
            ("o", "o", "OModel", "O"),
        ];
        for (input, value, ty, member) in cases {
            assert_eq!(p.param_name(&n(input)), value, "param {input}");
            assert_eq!(p.type_name(&n(input)), ty, "type {input}");
            assert_eq!(enum_member(&n(input)), member, "member {input}");
        }
        assert_eq!(p.variant_name(&n("None")), "NoneModel");
        assert_eq!(variant_part(&n("None")), "None");
        assert_eq!(p.string_literal("a\"b\n\\"), "\"a\\\"b\\n\\\\\"");
        assert_eq!(p.string_literal("\u{1}é"), "\"\\u0001é\"");
    }

    #[test]
    fn fields_keep_the_builtins_a_class_body_does_not_use() {
        let p = PythonNaming;
        for word in ["id", "type", "match", "format", "hash", "input", "max"] {
            assert_eq!(p.field_name(&n(word)), word);
            assert_eq!(p.param_name(&n(word)), format!("{word}_"));
        }
        for word in [
            "list", "str", "from", "class", "copy", "schema", "datetime", "l",
        ] {
            assert_eq!(p.field_name(&n(word)), format!("{word}_"));
        }
    }

    #[test]
    fn every_reserved_word_is_escaped() {
        for w in KEYWORDS
            .iter()
            .chain(SOFT_KEYWORDS)
            .chain(BUILTINS)
            .chain(MODULES)
            .chain(BASE_MODEL_ATTRS)
        {
            let name = Name::for_value(*w);
            let value = value_name(&name);
            assert!(!is_reserved(&value), "{w} -> {value}");
            let field = field_name(&name);
            assert!(!is_reserved_field(&field), "{w} -> {field}");
        }
    }
}
