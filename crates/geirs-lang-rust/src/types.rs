//! `TypeRef` → Rust type.
//!
//! | IR | Rust |
//! |---|---|
//! | `integer` bits/signed | `i8`…`i64`, `u8`…`u64` |
//! | `number` 32 / 64 | `f32` / `f64` |
//! | `boolean` | `bool` |
//! | `string` (no format, or `uri`, `email`, `byte`, `decimal`, …) | `String` (`byte` stays base64 text) |
//! | `string:date-time` | `chrono::DateTime<chrono::FixedOffset>` (default) / `chrono::DateTime<chrono::Utc>` (`chrono-utc`) / `time::OffsetDateTime` / `String` (option `datetime`) |
//! | `string:date` | `chrono::NaiveDate` / `time::Date` / `String` |
//! | `string:uuid` | `uuid::Uuid` / `String` (option `uuid`) |
//! | `bytes` | `Vec<u8>` (`model_runtime::FileUpload` in form-only types, chosen by the serde backend) |
//! | `any` | `serde_json::Value` |
//! | `array` | `Vec<T>` |
//! | `map` | `std::collections::BTreeMap<String, T>` / `indexmap::IndexMap<String, T>` (option `map`) |
//! | `nullable` (nested) | `Option<T>` |
//! | `named` | the type's name (models live in `crate::models`) |
//!
//! Paths are fully qualified so generated files need no `use` lines.

use geirs_core::{Primitive, StringFormat, TypeRef};
use geirs_plugin::{Code, EmitCtx, TypeExpr, TypeMapper};

use crate::options::{DateTimeLib, MapType, RustOptions, UuidLib};

#[derive(Debug, Clone, Copy, Default)]
pub struct RustTypes;

impl RustTypes {
    pub fn primitive(options: &RustOptions, p: &Primitive) -> &'static str {
        match p {
            Primitive::Integer { bits, signed } => match (bits, signed) {
                (8, true) => "i8",
                (16, true) => "i16",
                (32, true) => "i32",
                (8, false) => "u8",
                (16, false) => "u16",
                (32, false) => "u32",
                (_, false) => "u64",
                _ => "i64",
            },
            Primitive::Float { bits: 32 } => "f32",
            Primitive::Float { .. } => "f64",
            Primitive::Bool => "bool",
            Primitive::Binary => "Vec<u8>",
            Primitive::JsonValue => "serde_json::Value",
            Primitive::String { format } => match (format, options.datetime, options.uuid) {
                (Some(StringFormat::DateTime), DateTimeLib::Chrono, _) => {
                    "chrono::DateTime<chrono::FixedOffset>"
                }
                (Some(StringFormat::DateTime), DateTimeLib::ChronoUtc, _) => {
                    "chrono::DateTime<chrono::Utc>"
                }
                (Some(StringFormat::DateTime), DateTimeLib::Time, _) => "time::OffsetDateTime",
                (Some(StringFormat::Date), DateTimeLib::Chrono | DateTimeLib::ChronoUtc, _) => {
                    "chrono::NaiveDate"
                }
                (Some(StringFormat::Date), DateTimeLib::Time, _) => "time::Date",
                (Some(StringFormat::Uuid), _, UuidLib::Uuid) => "uuid::Uuid",
                _ => "String",
            },
        }
    }
}

impl TypeMapper for RustTypes {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr {
        let options: RustOptions = cx.options().unwrap_or_default();
        match ty {
            TypeRef::Primitive(p) => TypeExpr::new(Self::primitive(&options, p)),
            TypeRef::Named { id } => {
                let name = match cx.ir.types.get(id) {
                    Some(def) => cx.naming().type_name(&def.name),
                    None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
                };
                TypeExpr::new(Code::model(id, name))
            }
            TypeRef::Array { items } => cx.type_expr(items).wrapped("Vec<", ">"),
            TypeRef::Map { values } => {
                let map = match options.map {
                    MapType::Btreemap => "std::collections::BTreeMap",
                    MapType::Indexmap => "indexmap::IndexMap",
                };
                cx.type_expr(values)
                    .wrapped(&format!("{map}<String, "), ">")
            }
            TypeRef::Nullable { inner } => cx.type_expr(inner).wrapped("Option<", ">"),
        }
    }
}
