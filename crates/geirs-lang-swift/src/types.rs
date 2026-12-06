//! `TypeRef` → Swift type.
//!
//! | IR | Swift |
//! |---|---|
//! | `integer` bits/signed | `Int8`…`Int64`, `UInt8`…`UInt64` |
//! | `number` 32 / 64 | `Float` / `Double` |
//! | `boolean` | `Bool` |
//! | `string` (no format, or `date`, `time`, `duration`, `uri`, `email`, `byte`, `decimal`, …) | `String` (`byte` stays base64 text, `date` stays `YYYY-MM-DD` text) |
//! | `string:date-time` | `DateTime` (runtime; keeps the offset; `.date` gives Foundation's `Date`) / `String` (option `datetime`) |
//! | `string:uuid` | `UUID` / `String` (option `uuid`) |
//! | `bytes` | `Data` (`FileUpload` in form-only models, chosen by the codable backend) |
//! | `any` | `AnyCodable` (runtime) |
//! | `array` | `[T]` |
//! | `map` | `[String: T]` |
//! | `nullable` (nested) | `T?` |
//! | `named` | the type's name; a deprecated type is reached through its deprecated `typealias` (see [`crate::codable`]) |

use geirs_core::{Primitive, StringFormat, TypeRef};
use geirs_plugin::{Code, EmitCtx, TypeExpr, TypeMapper};

use crate::options::{DateTimeMode, SwiftOptions, UuidMode};

#[derive(Debug, Clone, Copy, Default)]
pub struct SwiftTypes;

impl SwiftTypes {
    pub fn primitive(options: &SwiftOptions, p: &Primitive) -> &'static str {
        match p {
            Primitive::Integer { bits, signed } => match (bits, signed) {
                (8, true) => "Int8",
                (16, true) => "Int16",
                (32, true) => "Int32",
                (8, false) => "UInt8",
                (16, false) => "UInt16",
                (32, false) => "UInt32",
                (_, false) => "UInt64",
                _ => "Int64",
            },
            Primitive::Float { bits: 32 } => "Float",
            Primitive::Float { .. } => "Double",
            Primitive::Bool => "Bool",
            Primitive::Binary => "Data",
            Primitive::JsonValue => "AnyCodable",
            Primitive::String { format } => match (format, options.datetime, options.uuid) {
                (Some(StringFormat::DateTime), DateTimeMode::Offset, _) => "DateTime",
                (Some(StringFormat::Uuid), _, UuidMode::Foundation) => "UUID",
                _ => "String",
            },
        }
    }

    /// The imports a primitive needs (`Foundation` for `Data`, `UUID`).
    pub fn primitive_imports(options: &SwiftOptions, p: &Primitive) -> &'static [&'static str] {
        match Self::primitive(options, p) {
            "Data" | "UUID" => &["Foundation"],
            _ => &[],
        }
    }
}

impl TypeMapper for SwiftTypes {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr {
        let options: SwiftOptions = cx.options().unwrap_or_default();
        match ty {
            TypeRef::Primitive(p) => TypeExpr {
                code: Self::primitive(&options, p).into(),
                imports: Self::primitive_imports(&options, p)
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect(),
            },
            TypeRef::Named { id } => {
                let name = match cx.ir.types.get(id) {
                    Some(def) => cx.naming().type_name(&def.name),
                    None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
                };
                TypeExpr::new(Code::model(id, name))
            }
            TypeRef::Array { items } => cx.type_expr(items).wrapped("[", "]"),
            TypeRef::Map { values } => cx.type_expr(values).wrapped("[String: ", "]"),
            TypeRef::Nullable { inner } => cx.type_expr(inner).wrapped("", "?"),
        }
    }
}
