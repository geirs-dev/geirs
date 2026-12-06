//! `TypeRef` → Kotlin type.
//!
//! | IR | Kotlin |
//! |---|---|
//! | `integer` bits/signed | `Byte`, `Short`, `Int`, `Long`; `UByte`, `UShort`, `UInt`, `ULong` |
//! | `number` 32 / 64 | `Float` / `Double` |
//! | `boolean` | `Boolean` |
//! | `string` (no format, or `date`, `time`, `duration`, `uri`, `email`, `byte`, `decimal`, …) | `String` (`byte` stays base64 text, `date` stays `YYYY-MM-DD` text) |
//! | `string:date-time` | `java.time.OffsetDateTime` (keeps the offset) / `String` (option `datetime`) |
//! | `string:uuid` | `java.util.UUID` / `String` (option `uuid`) |
//! | `bytes` | `ByteArray` (base64 in JSON; `FileUpload` in form-only models, chosen by the backend) |
//! | `any` | `kotlinx.serialization.json.JsonElement` |
//! | `array` | `List<T>` |
//! | `map` | `Map<String, T>` |
//! | `nullable` (nested) | `T?` |
//! | `named` | the type's name |

use geirs_core::{Primitive, StringFormat, TypeRef};
use geirs_plugin::{Code, EmitCtx, TypeExpr, TypeMapper};

use crate::options::{DateTimeMode, KotlinOptions, UuidMode};

#[derive(Debug, Clone, Copy, Default)]
pub struct KotlinTypes;

impl KotlinTypes {
    pub fn primitive(options: &KotlinOptions, p: &Primitive) -> &'static str {
        match p {
            Primitive::Integer { bits, signed } => match (bits, signed) {
                (8, true) => "Byte",
                (16, true) => "Short",
                (32, true) => "Int",
                (8, false) => "UByte",
                (16, false) => "UShort",
                (32, false) => "UInt",
                (_, false) => "ULong",
                _ => "Long",
            },
            Primitive::Float { bits: 32 } => "Float",
            Primitive::Float { .. } => "Double",
            Primitive::Bool => "Boolean",
            Primitive::Binary => "ByteArray",
            Primitive::JsonValue => "JsonElement",
            Primitive::String { format } => match (format, options.datetime, options.uuid) {
                (Some(StringFormat::DateTime), DateTimeMode::Offset, _) => "OffsetDateTime",
                (Some(StringFormat::Uuid), _, UuidMode::Java) => "UUID",
                _ => "String",
            },
        }
    }

    /// The Kotlin type of `ty` inside a declaration whose nested classes
    /// are named `scope` (`[targets.types]` overrides applied): a spec type
    /// with one of those names is qualified with `package`.
    pub fn render_in(
        cx: &EmitCtx,
        options: &KotlinOptions,
        package: &str,
        ty: &TypeRef,
        scope: &[String],
    ) -> String {
        if cx.is_overridden(ty) {
            return cx.type_expr(ty).code.to_string();
        }
        match ty {
            TypeRef::Primitive(p) => Self::primitive(options, p).to_owned(),
            TypeRef::Named { id } => {
                let name = match cx.ir.types.get(id) {
                    Some(def) => cx.naming().type_name(&def.name),
                    None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
                };
                if scope.contains(&name) {
                    format!("{package}.{name}")
                } else {
                    name
                }
            }
            TypeRef::Array { items } => {
                format!(
                    "List<{}>",
                    Self::render_in(cx, options, package, items, scope)
                )
            }
            TypeRef::Map { values } => format!(
                "Map<String, {}>",
                Self::render_in(cx, options, package, values, scope)
            ),
            TypeRef::Nullable { inner } => {
                format!("{}?", Self::render_in(cx, options, package, inner, scope))
            }
        }
    }

    /// The import a primitive needs.
    pub fn primitive_import(options: &KotlinOptions, p: &Primitive) -> Option<&'static str> {
        match Self::primitive(options, p) {
            "OffsetDateTime" => Some("java.time.OffsetDateTime"),
            "UUID" => Some("java.util.UUID"),
            "JsonElement" => Some("kotlinx.serialization.json.JsonElement"),
            _ => None,
        }
    }
}

impl TypeMapper for KotlinTypes {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr {
        let options: KotlinOptions = cx.options().unwrap_or_default();
        match ty {
            TypeRef::Primitive(p) => TypeExpr {
                code: Self::primitive(&options, p).into(),
                imports: Self::primitive_import(&options, p)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            },
            TypeRef::Named { id } => {
                let name = match cx.ir.types.get(id) {
                    Some(def) => cx.naming().type_name(&def.name),
                    None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
                };
                TypeExpr::new(Code::model(id, name))
            }
            TypeRef::Array { items } => cx.type_expr(items).wrapped("List<", ">"),
            TypeRef::Map { values } => cx.type_expr(values).wrapped("Map<String, ", ">"),
            TypeRef::Nullable { inner } => cx.type_expr(inner).wrapped("", "?"),
        }
    }
}
