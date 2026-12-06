//! `TypeRef` → TypeScript type.
//!
//! | IR | TypeScript |
//! |---|---|
//! | `integer` (any width, signed or not) | `number` (decoders check `Number.isInteger` and the width's range; 64-bit values must be safe integers) |
//! | `number` 32 / 64 | `number` |
//! | `boolean` | `boolean` |
//! | `string` (+ `date`, `time`, `duration`, `uuid`, `uri`, `email`, `byte`, `decimal`, other formats) | `string` (`byte` stays base64 text) |
//! | `string:date-time` | `string` (default; offset kept) / `Date` (`datetime = "date"`) |
//! | `bytes` | `Uint8Array` (base64 in JSON); `FileUpload` in form-only models (chosen by the backend) |
//! | `any` | `unknown` |
//! | `array` | `T[]` (`(A \| B)[]` for unions) |
//! | `map` | `Record<string, T>` |
//! | `nullable` (nested) | `T \| null` |
//! | `named` | the type's name, imported from its model module |
//!
//! Imports use the TypeScript plugins' syntax (see [`crate::imports`]):
//! `type <Name> from @model:<TypeId>`.

use geirs_core::{Primitive, StringFormat, TypeRef};
use geirs_plugin::{Code, EmitCtx, TypeExpr, TypeMapper};

use crate::imports;
use crate::options::{DateTimeMode, TsOptions};

#[derive(Debug, Clone, Copy, Default)]
pub struct TsTypes;

impl TsTypes {
    pub fn primitive(options: &TsOptions, p: &Primitive) -> TypeExpr {
        TypeExpr::new(match p {
            Primitive::Integer { .. } | Primitive::Float { .. } => "number",
            Primitive::Bool => "boolean",
            Primitive::Binary => "Uint8Array",
            Primitive::JsonValue => "unknown",
            Primitive::String {
                format: Some(StringFormat::DateTime),
            } if options.datetime == DateTimeMode::Date => "Date",
            Primitive::String { .. } => "string",
        })
    }
}

/// `T | null`, or `unknown` itself (`unknown | null` is redundant).
pub fn or_null(code: &Code) -> Code {
    add_member(code, "null")
}

/// `T | undefined`, or `unknown` itself.
pub fn or_undefined(code: &Code) -> Code {
    add_member(code, "undefined")
}

fn add_member(code: &Code, member: &str) -> Code {
    if *code == "unknown" {
        code.clone()
    } else {
        Code::union([code.clone(), Code::new(member)])
    }
}

/// `true` when `code` is a union or intersection at its top level (so it
/// needs parentheses as an array item). A union built by the mapper is
/// structural; one written in a `[targets.types]` override is text.
pub fn needs_parens(code: &Code) -> bool {
    code.is_union() || has_top_level_operator(&code.to_string())
}

fn has_top_level_operator(code: &str) -> bool {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut prev = ' ';
    for c in code.chars() {
        if in_str {
            if c == '"' && prev != '\\' {
                in_str = false;
            }
            prev = c;
            continue;
        }
        match c {
            '"' => in_str = true,
            '(' | '<' | '{' | '[' => depth += 1,
            ')' | '>' | '}' | ']' => depth -= 1,
            '|' | '&' if depth == 0 => return true,
            _ => {}
        }
        prev = c;
    }
    false
}

impl TypeMapper for TsTypes {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr {
        let options: TsOptions = cx.options().unwrap_or_default();
        match ty {
            TypeRef::Primitive(p) => Self::primitive(&options, p),
            TypeRef::Named { id } => {
                let name = match cx.ir.types.get(id) {
                    Some(def) => cx.naming().type_name(&def.name),
                    None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
                };
                TypeExpr {
                    imports: vec![imports::model_type(&name, id)],
                    code: Code::model(id, name),
                }
            }
            TypeRef::Array { items } => {
                let inner = cx.type_expr(items);
                if needs_parens(&inner.code) {
                    inner.wrapped("(", ")[]")
                } else {
                    inner.wrapped("", "[]")
                }
            }
            TypeRef::Map { values } => cx.type_expr(values).wrapped("Record<string, ", ">"),
            TypeRef::Nullable { inner } => {
                let inner = cx.type_expr(inner);
                TypeExpr {
                    code: or_null(&inner.code),
                    imports: inner.imports,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use geirs_plugin::Code;

    use super::{needs_parens, or_null};

    #[test]
    fn parens() {
        assert!(needs_parens(&or_null(&Code::new("A"))));
        assert!(!needs_parens(&Code::new("Record<string, A | null>")));
        assert!(!needs_parens(&Code::new("\"a|b\"")));
        assert!(needs_parens(&Code::new("A | B")));
        assert!(needs_parens(&Code::new("{ a: 1 } & B")));
    }
}
