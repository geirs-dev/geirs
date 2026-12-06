//! `TypeRef` → Java type.
//!
//! | IR | Java |
//! |---|---|
//! | `integer` 8/16/32/64 signed | `Byte` / `Short` / `Integer` / `Long` (`byte` … `long` for a required, non-nullable field or parameter) |
//! | `integer` unsigned 8/16/32/64 | `Short` / `Integer` / `Long` / `Long` (the next wider signed type; a `uint64` above `Long.MAX_VALUE` is a decode error) |
//! | `number` 32 / 64 | `Float` / `Double` |
//! | `boolean` | `Boolean` |
//! | `string` (no format, `time`, `duration`, `uri`, `email`, `byte`, `decimal`, …) | `String` (`byte` stays base64 text) |
//! | `string:date-time` | `java.time.OffsetDateTime` (keeps the offset) / `String` (option `datetime`) |
//! | `string:date` | `java.time.LocalDate` / `String` (option `datetime`) |
//! | `string:uuid` | `java.util.UUID` / `String` (option `uuid`) |
//! | `bytes` | `byte[]` (`FileUpload` in form-only models, chosen by the model backend) |
//! | `any` | `tools.jackson.databind.JsonNode` (`com.fasterxml.jackson.databind.JsonNode` with `jackson = "2"`) |
//! | `array` | `java.util.List<T>` |
//! | `map` | `java.util.Map<String, T>` (insertion order kept) |
//! | `nullable` (nested) | `T` (elements may be `null`) |
//! | `named` | the type's name |
//!
//! The mapper returns reference types (they are valid in every position,
//! generic arguments included); [`unboxed`] gives the primitive for a
//! position that is never `null`.

use geirs_core::{Primitive, StringFormat, TypeRef};
use geirs_plugin::{Code, EmitCtx, TypeExpr, TypeMapper};

use crate::options::{DateTimeMode, JavaOptions, UuidMode};

#[derive(Debug, Clone, Copy, Default)]
pub struct JavaTypes;

impl JavaTypes {
    /// The (reference) type of a primitive.
    pub fn primitive(options: &JavaOptions, p: &Primitive) -> &'static str {
        match p {
            Primitive::Integer { bits, signed } => match (bits, signed) {
                (8, true) => "Byte",
                (16, true) | (8, false) => "Short",
                (32, true) | (16, false) => "Integer",
                _ => "Long",
            },
            Primitive::Float { bits: 32 } => "Float",
            Primitive::Float { .. } => "Double",
            Primitive::Bool => "Boolean",
            Primitive::Binary => "byte[]",
            Primitive::JsonValue => "JsonNode",
            Primitive::String { format } => match (format, options.datetime, options.uuid) {
                (Some(StringFormat::DateTime), DateTimeMode::Offset, _) => {
                    "java.time.OffsetDateTime"
                }
                (Some(StringFormat::Date), DateTimeMode::Offset, _) => "java.time.LocalDate",
                (Some(StringFormat::Uuid), _, UuidMode::Java) => "java.util.UUID",
                _ => "String",
            },
        }
    }
}

/// The primitive type of a boxed one (`Long` → `long`), else `ty`.
pub fn unboxed(ty: &str) -> &str {
    match ty {
        "Byte" => "byte",
        "Short" => "short",
        "Integer" => "int",
        "Long" => "long",
        "Float" => "float",
        "Double" => "double",
        "Boolean" => "boolean",
        other => other,
    }
}

/// `true` for a Java primitive type name.
pub fn is_primitive(ty: &str) -> bool {
    matches!(
        ty,
        "byte" | "short" | "int" | "long" | "float" | "double" | "boolean"
    )
}

/// The Java type of `ty` with named types in `shadow` written fully
/// qualified (`<package>.Name`): inside a class whose nested types (a
/// union's variant records, a `Builder`) would otherwise hide them.
/// `[targets.types]` overrides apply as in [`EmitCtx::type_expr`] (only
/// named and primitive references can be overridden).
pub fn type_in(cx: &EmitCtx, ty: &TypeRef, shadow: &[String], package: &str) -> String {
    match ty {
        TypeRef::Named { id } if cx.type_override(id).is_none() => {
            let name = cx.type_expr(ty).code.to_string();
            if shadow.contains(&name) {
                format!("{package}.{name}")
            } else {
                name
            }
        }
        TypeRef::Array { items } => {
            format!("java.util.List<{}>", type_in(cx, items, shadow, package))
        }
        TypeRef::Map { values } => format!(
            "java.util.Map<String, {}>",
            type_in(cx, values, shadow, package)
        ),
        TypeRef::Nullable { inner } => type_in(cx, inner, shadow, package),
        _ => cx.type_expr(ty).code.to_string(),
    }
}

fn list_of(cx: &EmitCtx, items: &TypeRef) -> TypeExpr {
    cx.type_expr(items).wrapped("java.util.List<", ">")
}

fn map_of(cx: &EmitCtx, values: &TypeRef) -> TypeExpr {
    cx.type_expr(values).wrapped("java.util.Map<String, ", ">")
}

impl TypeMapper for JavaTypes {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr {
        let options: JavaOptions = cx.options().unwrap_or_default();
        match ty {
            // `any` is the model library's tree type: Jackson 3 or 2.
            TypeRef::Primitive(Primitive::JsonValue) => {
                TypeExpr::new(crate::jackson::Flavor::of_cx(cx).json_node())
            }
            TypeRef::Primitive(p) => TypeExpr::new(Self::primitive(&options, p)),
            TypeRef::Named { id } => {
                let name = match cx.ir.types.get(id) {
                    Some(def) => cx.naming().type_name(&def.name),
                    None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
                };
                TypeExpr::new(Code::model(id, name))
            }
            TypeRef::Array { items } => list_of(cx, items),
            TypeRef::Map { values } => map_of(cx, values),
            TypeRef::Nullable { inner } => cx.type_expr(inner),
        }
    }
}
