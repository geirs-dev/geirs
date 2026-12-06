//! `TypeRef` → Python type expression.
//!
//! | IR | Python |
//! |---|---|
//! | `integer` (any width, signed or not) | `int` |
//! | `number` | `float` |
//! | `boolean` | `bool` |
//! | `string` (no format, or `uri`, `email`, `byte`, `decimal`, `time`, `duration`, …) | `str` (`byte` stays base64 text) |
//! | `string:date-time` | `pydantic.AwareDatetime` with `pydantic2` / `datetime.datetime` with `dataclasses` (default: keeps the offset, rejects values without one) / `str` (option `datetime`) |
//! | `string:date` | `datetime.date` / `str` |
//! | `string:uuid` | `uuid.UUID` / `str` (option `uuid`) |
//! | `bytes` | `bytes` (`_model_runtime.FileInput` in form-only models, chosen by the backend) |
//! | `any` | `typing.Any` |
//! | `array` | `list[T]` |
//! | `map` | `dict[str, T]` |
//! | `nullable` (nested) | `T \| None` |
//! | `named` | the type's name (models live in `<package>.models`) |
//!
//! The models backend decides only the date-time type: `dataclasses` has no
//! pydantic, its decoder checks the offset itself.
//!
//! Standard-library and pydantic names are qualified (`typing.Any`,
//! `datetime.date`) so a field called `date` or a type called `Any` cannot
//! shadow them.

use geirs_core::{Primitive, StringFormat, TypeRef};
use geirs_plugin::{Code, EmitCtx, TypeExpr, TypeMapper};

use crate::options::{DateTimeLib, PythonOptions, UuidLib};

#[derive(Debug, Clone, Copy, Default)]
pub struct PythonTypes;

impl PythonTypes {
    /// Expression and import of a primitive (for the `pydantic2` backend).
    pub fn primitive(options: &PythonOptions, p: &Primitive) -> TypeExpr {
        Self::primitive_for(options, p, false)
    }

    /// Expression and import of a primitive; `plain_datetime` maps
    /// `date-time` to `datetime.datetime` (the `dataclasses` backend).
    pub fn primitive_for(options: &PythonOptions, p: &Primitive, plain_datetime: bool) -> TypeExpr {
        let (code, import): (&str, Option<&str>) = match p {
            Primitive::Integer { .. } => ("int", None),
            Primitive::Float { .. } => ("float", None),
            Primitive::Bool => ("bool", None),
            Primitive::Binary => ("bytes", None),
            Primitive::JsonValue => ("typing.Any", Some("import typing")),
            Primitive::String { format } => match (format, options.datetime, options.uuid) {
                (Some(StringFormat::DateTime), DateTimeLib::Datetime, _) if plain_datetime => {
                    ("datetime.datetime", Some("import datetime"))
                }
                (Some(StringFormat::DateTime), DateTimeLib::Datetime, _) => {
                    ("pydantic.AwareDatetime", Some("import pydantic"))
                }
                (Some(StringFormat::Date), DateTimeLib::Datetime, _) => {
                    ("datetime.date", Some("import datetime"))
                }
                (Some(StringFormat::Uuid), _, UuidLib::Uuid) => ("uuid.UUID", Some("import uuid")),
                _ => ("str", None),
            },
        };
        TypeExpr {
            code: code.into(),
            imports: import.map(str::to_owned).into_iter().collect(),
        }
    }
}

impl TypeMapper for PythonTypes {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr {
        let options: PythonOptions = cx.options().unwrap_or_default();
        match ty {
            TypeRef::Primitive(p) => {
                Self::primitive_for(&options, p, cx.target.models == crate::dataclasses::ID)
            }
            TypeRef::Named { id } => {
                let name = match cx.ir.types.get(id) {
                    Some(def) => cx.naming().type_name(&def.name),
                    None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
                };
                TypeExpr::new(Code::model(id, name))
            }
            TypeRef::Array { items } => cx.type_expr(items).wrapped("list[", "]"),
            TypeRef::Map { values } => cx.type_expr(values).wrapped("dict[str, ", "]"),
            TypeRef::Nullable { inner } => {
                let inner = cx.type_expr(inner);
                TypeExpr {
                    code: Code::union([inner.code, Code::new("None")]),
                    imports: inner.imports,
                }
            }
        }
    }
}
