//! Java expressions that turn values into Jackson trees and back, for any
//! [`TypeRef`]: the models, the codec snippets and the test runners all use
//! them, so a type is (de)serialized the same way everywhere.
//!
//! | IR | decoder (`GeirsJson.Decoder<T>`) | encoder (`GeirsJson.Encoder<T>`) |
//! |---|---|---|
//! | primitive | `GeirsJson::decodeInt64`, `GeirsJson::decodeDateTime`, … | `GeirsJson::encodeInt64`, … |
//! | named model | `Pet::decodeJson` | `Pet::toJson` |
//! | array / map | `GeirsJson.decodeList(<items>)` / `GeirsJson.decodeMap(<values>)` | `GeirsJson.encodeList(…)` / `GeirsJson.encodeMap(…)` |
//! | nullable | `GeirsJson.decodeNullable(<inner>)` (`null` ↔ JSON `null`) | `GeirsJson.encodeNullable(…)` |
//! | `[targets.types]` override `T` | `GeirsJson.decodeAs(new TypeReference<T>() {})` (Jackson data binding) | `GeirsJson.<T>encodeAs()` |

use geirs_core::{Primitive, StringFormat, TypeRef};
use geirs_plugin::EmitCtx;
use geirs_plugin::json_kinds::{JsonKind, JsonKinds};

use crate::options::{DateTimeMode, JavaOptions, UuidMode};
use crate::types::type_in;

/// The expression builder of one target.
pub struct Exprs<'c, 'a> {
    pub cx: &'c EmitCtx<'a>,
    pub opts: JavaOptions,
    /// The Java package of the generated sources.
    pub package: String,
    /// Jackson 3 or 2.
    pub flavor: super::Flavor,
}

impl std::fmt::Debug for Exprs<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Exprs")
            .field("package", &self.package)
            .finish_non_exhaustive()
    }
}

impl<'c, 'a> Exprs<'c, 'a> {
    pub fn new(cx: &'c EmitCtx<'a>) -> Self {
        let opts: JavaOptions = cx.options().unwrap_or_default();
        let package = crate::project::package_name(cx, &opts);
        Self {
            cx,
            opts,
            package,
            flavor: super::Flavor::of_cx(cx),
        }
    }

    /// The Java type of `ty` (see [`type_in`]).
    pub fn ty(&self, ty: &TypeRef, shadow: &[String]) -> String {
        type_in(self.cx, ty, shadow, &self.package)
    }

    /// `true` when `ty` itself is replaced by a `[targets.types]` override.
    fn overridden(&self, ty: &TypeRef) -> bool {
        match ty {
            TypeRef::Named { id } => self.cx.type_override(id).is_some(),
            TypeRef::Primitive(_) => self.cx.is_overridden(ty),
            _ => false,
        }
    }

    /// The suffix of the `GeirsJson` helpers of a primitive (`Int64`,
    /// `DateTime`, `String`, …).
    pub fn primitive_suffix(&self, p: &Primitive) -> &'static str {
        match p {
            Primitive::String { format } => match (format, self.opts.datetime, self.opts.uuid) {
                (Some(StringFormat::DateTime), DateTimeMode::Offset, _) => "DateTime",
                (Some(StringFormat::Date), DateTimeMode::Offset, _) => "Date",
                (Some(StringFormat::Uuid), _, UuidMode::Java) => "Uuid",
                _ => "String",
            },
            Primitive::Integer { bits, signed } => match (bits, signed) {
                (8, true) => "Int8",
                (16, true) => "Int16",
                (32, true) => "Int32",
                (8, false) => "Uint8",
                (16, false) => "Uint16",
                (32, false) => "Uint32",
                (_, false) => "Uint64",
                _ => "Int64",
            },
            Primitive::Float { bits: 32 } => "Float",
            Primitive::Float { .. } => "Double",
            Primitive::Bool => "Boolean",
            Primitive::Binary => "Bytes",
            Primitive::JsonValue => "Any",
        }
    }

    fn type_reference(&self, code: &str) -> String {
        format!("new {}<{code}>() {{}}", self.flavor.type_reference())
    }

    /// A `GeirsJson.Decoder<T>` for `ty`.
    pub fn dec_fn(&self, ty: &TypeRef, shadow: &[String]) -> String {
        if self.overridden(ty) {
            return self.override_dec(&self.ty(ty, shadow));
        }
        match ty {
            TypeRef::Primitive(p) => format!("GeirsJson::decode{}", self.primitive_suffix(p)),
            TypeRef::Named { .. } => format!("{}::decodeJson", self.ty(ty, shadow)),
            TypeRef::Array { items } => {
                format!("GeirsJson.decodeList({})", self.dec_fn(items, shadow))
            }
            TypeRef::Map { values } => {
                format!("GeirsJson.decodeMap({})", self.dec_fn(values, shadow))
            }
            TypeRef::Nullable { inner } => {
                format!("GeirsJson.decodeNullable({})", self.dec_fn(inner, shadow))
            }
        }
    }

    /// The `GeirsJson` helper suffix of an overriding type the models'
    /// runtime handles itself (`DateTime` for `java.time.OffsetDateTime`, …):
    /// those keep the models' exact wire form (a date-time keeps its offset)
    /// whatever the Jackson version, instead of going through data binding.
    pub fn override_helper(code: &str) -> Option<&'static str> {
        match code.trim() {
            "java.time.OffsetDateTime" | "OffsetDateTime" => Some("DateTime"),
            "java.time.LocalDate" | "LocalDate" => Some("Date"),
            "java.util.UUID" | "UUID" => Some("Uuid"),
            "String" | "java.lang.String" => Some("String"),
            _ => None,
        }
    }

    /// A decoder of the overriding type `code`: a runtime helper for the
    /// types it knows ([`Exprs::override_helper`]), else Jackson data
    /// binding.
    pub fn override_dec(&self, code: &str) -> String {
        match Self::override_helper(code) {
            Some(h) => format!("GeirsJson::decode{h}"),
            None => format!("GeirsJson.decodeAs({})", self.type_reference(code)),
        }
    }

    /// An encoder of the overriding type `code`.
    pub fn override_enc(&self, code: &str) -> String {
        match Self::override_helper(code) {
            Some(h) => format!("GeirsJson::encode{h}"),
            None => format!("GeirsJson.<{code}>encodeAs()"),
        }
    }

    /// An expression decoding `node` as the overriding type `code`.
    pub fn override_dec_call(&self, code: &str, node: &str, path: &str) -> String {
        match Self::override_helper(code) {
            Some(h) => format!("GeirsJson.decode{h}({node}, {path})"),
            None => format!("{}.decode({node}, {path})", self.override_dec(code)),
        }
    }

    /// An expression encoding `value` of the overriding type `code`.
    pub fn override_enc_call(&self, code: &str, value: &str) -> String {
        match Self::override_helper(code) {
            Some(h) => format!("GeirsJson.encode{h}({value})"),
            None => format!("{}.encode({value})", self.override_enc(code)),
        }
    }

    /// A `GeirsJson.Encoder<T>` for `ty`.
    pub fn enc_fn(&self, ty: &TypeRef, shadow: &[String]) -> String {
        if self.overridden(ty) {
            return self.override_enc(&self.ty(ty, shadow));
        }
        match ty {
            TypeRef::Primitive(p) => format!("GeirsJson::encode{}", self.primitive_suffix(p)),
            TypeRef::Named { .. } => format!("{}::toJson", self.ty(ty, shadow)),
            TypeRef::Array { items } => {
                format!("GeirsJson.encodeList({})", self.enc_fn(items, shadow))
            }
            TypeRef::Map { values } => {
                format!("GeirsJson.encodeMap({})", self.enc_fn(values, shadow))
            }
            TypeRef::Nullable { inner } => {
                format!("GeirsJson.encodeNullable({})", self.enc_fn(inner, shadow))
            }
        }
    }

    /// An expression decoding `node` (a `JsonNode`) as `ty`.
    pub fn dec_call(&self, ty: &TypeRef, node: &str, path: &str, shadow: &[String]) -> String {
        if self.overridden(ty) {
            return self.override_dec_call(&self.ty(ty, shadow), node, path);
        }
        match ty {
            TypeRef::Primitive(p) => format!(
                "GeirsJson.decode{}({node}, {path})",
                self.primitive_suffix(p)
            ),
            TypeRef::Named { .. } => {
                format!("{}.decodeJson({node}, {path})", self.ty(ty, shadow))
            }
            _ => format!("{}.decode({node}, {path})", self.dec_fn(ty, shadow)),
        }
    }

    /// An expression encoding `value` (of type `ty`, never `null` unless
    /// `ty` is nullable) as a `JsonNode`.
    pub fn enc_call(&self, ty: &TypeRef, value: &str, shadow: &[String]) -> String {
        if self.overridden(ty) {
            return self.override_enc_call(&self.ty(ty, shadow), value);
        }
        match ty {
            TypeRef::Primitive(p) => {
                format!("GeirsJson.encode{}({value})", self.primitive_suffix(p))
            }
            TypeRef::Named { .. } => format!("{value}.toJson()"),
            _ => format!("{}.encode({value})", self.enc_fn(ty, shadow)),
        }
    }

    /// JSON kinds as a `GeirsJson` bit mask expression
    /// (`GeirsJson.OBJECT | GeirsJson.NULL`).
    pub fn kinds_expr(&self, kinds: JsonKinds) -> String {
        let k = kind_bits(kinds);
        let names = [
            (OBJECT, "OBJECT"),
            (ARRAY, "ARRAY"),
            (STRING, "STRING"),
            (INTEGER, "INTEGER"),
            (NUMBER, "NUMBER"),
            (BOOLEAN, "BOOLEAN"),
            (NULL, "NULL"),
        ];
        let parts: Vec<String> = names
            .iter()
            .filter(|(bit, _)| k & bit != 0)
            .map(|(_, n)| format!("GeirsJson.{n}"))
            .collect();
        if parts.is_empty() {
            "0".to_owned()
        } else {
            parts.join(" | ")
        }
    }
}

/// The `GeirsJson` kind bits. `NUMBER` is a number with a fraction, so a
/// float accepts `INTEGER` too.
fn kind_bits(kinds: JsonKinds) -> u32 {
    let names = kinds.names();
    if names.is_empty() {
        return ALL;
    }
    names
        .into_iter()
        .map(|k| match k {
            JsonKind::Object => OBJECT,
            JsonKind::Array => ARRAY,
            JsonKind::String => STRING,
            JsonKind::Integer => INTEGER,
            JsonKind::Number => NUMBER | INTEGER,
            JsonKind::Boolean => BOOLEAN,
            JsonKind::Null => NULL,
        })
        .fold(0, |bits, b| bits | b)
}

const OBJECT: u32 = 1;
const ARRAY: u32 = 2;
const STRING: u32 = 4;
const INTEGER: u32 = 8;
const NUMBER: u32 = 16;
const BOOLEAN: u32 = 32;
const NULL: u32 = 64;
const ALL: u32 = 127;
