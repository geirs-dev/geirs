//! Codec expressions of the `plain` backend, shared by the model emitter
//! and the [`CodecContract`](geirs_plugin::CodecContract) snippets.
//!
//! - `dec(ty, v, p)`: decodes the JSON value `v` found at path `p` (both
//!   expressions) into the TypeScript value of `ty`;
//! - `dec_fn(ty)`: a `Decoder<T>` function value for `ty`;
//! - `enc(ty, v)`: the JSON value of the TypeScript value `v`;
//! - `enc_fn(ty)`: a function encoding one value, or `None` when encoding
//!   is the identity.
//!
//! Every helper they name is recorded in `imp` as an import string
//! ([`crate::imports`]).

use geirs_core::{Primitive, StringFormat, TypeId, TypeRef};
use geirs_plugin::EmitCtx;
use geirs_plugin::json_kinds::{JsonKind, JsonKinds};

use crate::fmt::Expr;
use crate::imports;
use crate::naming::{is_identifier, quote};
use crate::options::{DateTimeMode, TsOptions};

pub const CODEC: &str = "runtime/codec";
pub const BASE64: &str = "runtime/base64";
pub const FILES: &str = "runtime/files";

/// A helper of `runtime/codec.ts` (recorded as an import).
pub fn rt(name: &str, imp: &mut Vec<String>) -> String {
    imp.push(imports::src_value(name, CODEC));
    name.to_owned()
}

/// A type-only import of a `runtime/codec.ts` type.
pub fn rt_type(name: &str, imp: &mut Vec<String>) -> String {
    imp.push(imports::src_type(name, CODEC));
    name.to_owned()
}

/// The TypeScript name of a named type.
pub fn type_name(cx: &EmitCtx, id: &TypeId) -> String {
    match cx.ir.types.get(id) {
        Some(def) => cx.naming().type_name(&def.name),
        None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
    }
}

pub fn decoder_name(cx: &EmitCtx, id: &TypeId) -> String {
    format!("decode{}", type_name(cx, id))
}

pub fn encoder_name(cx: &EmitCtx, id: &TypeId) -> String {
    format!("encode{}", type_name(cx, id))
}

pub fn guard_name(cx: &EmitCtx, id: &TypeId) -> String {
    format!("is{}", type_name(cx, id))
}

/// A path expression: `path` followed by the segment of property `key`
/// (`` `${path}.name` ``, `` `${path}["a b"]` ``).
pub fn path_of(base: &str, key: &str) -> Expr {
    let seg = if is_identifier(key) {
        format!(".{key}")
    } else {
        format!("[{}]", quote(key))
    };
    let seg = seg
        .replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${");
    Expr::atom(format!("`${{{base}}}{seg}`"))
}

/// Reads wire property `key` of the object expression `o`.
pub fn read_prop(o: &str, key: &str, imp: &mut Vec<String>) -> Expr {
    if PROTOTYPE_KEYS.contains(&key) {
        return Expr::call(rt("own", imp), vec![Expr::atom(o), Expr::atom(quote(key))]);
    }
    if is_identifier(key) {
        Expr::atom(format!("{o}.{key}"))
    } else {
        Expr::atom(format!("{o}[{}]", quote(key)))
    }
}

/// The left-hand side writing wire property `key` of object `o`, or
/// `None` when it must go through `setKey` (`__proto__`).
pub fn write_prop(o: &str, key: &str) -> Option<String> {
    if key == "__proto__" {
        return None;
    }
    if is_identifier(key) {
        Some(format!("{o}.{key}"))
    } else {
        Some(format!("{o}[{}]", quote(key)))
    }
}

/// Property names `Object.prototype` has: reading them from a plain object
/// needs `own()`.
pub const PROTOTYPE_KEYS: &[&str] = &[
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "__proto__",
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
];

/// `true` when `ty` (this node) is replaced by a `[targets.types]` override.
fn overridden(cx: &EmitCtx, ty: &TypeRef) -> bool {
    match ty {
        TypeRef::Named { id } => cx.type_override(id).is_some() || cx.is_overridden(ty),
        TypeRef::Primitive(_) => cx.is_overridden(ty),
        _ => false,
    }
}

fn integer_helper(bits: u8, signed: bool) -> &'static str {
    match (bits, signed) {
        (8, true) => "asInt8",
        (16, true) => "asInt16",
        (32, true) => "asInt32",
        (8, false) => "asUint8",
        (16, false) => "asUint16",
        (32, false) => "asUint32",
        (_, false) => "asUint64",
        _ => "asInt64",
    }
}

fn primitive_decoder(opts: &TsOptions, p: &Primitive, imp: &mut Vec<String>) -> String {
    match p {
        Primitive::Integer { bits, signed } => rt(integer_helper(*bits, *signed), imp),
        Primitive::Float { .. } => rt("asNumber", imp),
        Primitive::Bool => rt("asBoolean", imp),
        Primitive::JsonValue => rt("asAny", imp),
        Primitive::Binary => {
            imp.push(imports::src_value("asBytes", BASE64));
            "asBytes".to_owned()
        }
        Primitive::String {
            format: Some(StringFormat::DateTime),
        } => match opts.datetime {
            DateTimeMode::String => rt("asDateTime", imp),
            DateTimeMode::Date => rt("asDateTimeDate", imp),
        },
        Primitive::String { .. } => rt("asString", imp),
    }
}

/// Decodes `v` (at path `p`) as `ty`.
pub fn dec(
    cx: &EmitCtx,
    opts: &TsOptions,
    ty: &TypeRef,
    v: Expr,
    p: Expr,
    imp: &mut Vec<String>,
) -> Expr {
    if overridden(cx, ty) {
        let t = cx.type_expr(ty);
        imp.extend(t.imports);
        return Expr::atom(format!("{} as {}", v.flat(), t.code));
    }
    match ty {
        TypeRef::Primitive(prim) => Expr::call(primitive_decoder(opts, prim, imp), vec![v, p]),
        TypeRef::Named { id } => {
            let name = decoder_name(cx, id);
            imp.push(imports::model_value(&name, id));
            Expr::call(name, vec![v, p])
        }
        TypeRef::Array { items } => {
            let f = dec_fn(cx, opts, items, imp);
            Expr::call(rt("asArray", imp), vec![v, p, f])
        }
        TypeRef::Map { values } => {
            let f = dec_fn(cx, opts, values, imp);
            Expr::call(rt("asRecord", imp), vec![v, p, f])
        }
        TypeRef::Nullable { inner } => {
            let f = dec_fn(cx, opts, inner, imp);
            Expr::call(rt("asNullable", imp), vec![v, p, f])
        }
    }
}

/// A `Decoder<T>` for `ty`.
pub fn dec_fn(cx: &EmitCtx, opts: &TsOptions, ty: &TypeRef, imp: &mut Vec<String>) -> Expr {
    if overridden(cx, ty) {
        let t = cx.type_expr(ty);
        imp.extend(t.imports);
        return Expr::atom(format!("(value: unknown) => value as {}", t.code));
    }
    match ty {
        TypeRef::Primitive(prim) => Expr::atom(primitive_decoder(opts, prim, imp)),
        TypeRef::Named { id } => {
            let name = decoder_name(cx, id);
            imp.push(imports::model_value(&name, id));
            Expr::atom(name)
        }
        TypeRef::Array { items } => {
            let f = dec_fn(cx, opts, items, imp);
            Expr::call(rt("arrayOf", imp), vec![f])
        }
        TypeRef::Map { values } => {
            let f = dec_fn(cx, opts, values, imp);
            Expr::call(rt("recordOf", imp), vec![f])
        }
        TypeRef::Nullable { inner } => {
            let f = dec_fn(cx, opts, inner, imp);
            Expr::call(rt("nullableOf", imp), vec![f])
        }
    }
}

/// The JSON value of `v` (of type `ty`).
pub fn enc(cx: &EmitCtx, opts: &TsOptions, ty: &TypeRef, v: Expr, imp: &mut Vec<String>) -> Expr {
    if overridden(cx, ty) {
        return v;
    }
    match ty {
        TypeRef::Primitive(Primitive::Binary) => {
            imp.push(imports::src_value("toBase64", BASE64));
            Expr::call("toBase64", vec![v])
        }
        TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::DateTime),
        }) if opts.datetime == DateTimeMode::Date => Expr::call(rt("fromDate", imp), vec![v]),
        TypeRef::Primitive(_) => v,
        TypeRef::Named { id } => {
            let name = encoder_name(cx, id);
            imp.push(imports::model_value(&name, id));
            Expr::call(name, vec![v])
        }
        TypeRef::Array { items } => match enc_fn(cx, opts, items, imp) {
            None => v,
            Some(f) => Expr::call(rt("mapArray", imp), vec![v, f]),
        },
        TypeRef::Map { values } => match enc_fn(cx, opts, values, imp) {
            None => v,
            Some(f) => Expr::call(rt("mapRecord", imp), vec![v, f]),
        },
        TypeRef::Nullable { inner } => match enc_fn(cx, opts, inner, imp) {
            None => v,
            Some(f) => Expr::call(rt("mapNullable", imp), vec![v, f]),
        },
    }
}

/// A function encoding one value of `ty`; `None` for the identity.
pub fn enc_fn(cx: &EmitCtx, opts: &TsOptions, ty: &TypeRef, imp: &mut Vec<String>) -> Option<Expr> {
    if overridden(cx, ty) {
        return None;
    }
    match ty {
        TypeRef::Primitive(Primitive::Binary) => {
            imp.push(imports::src_value("toBase64", BASE64));
            Some(Expr::atom("toBase64"))
        }
        TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::DateTime),
        }) if opts.datetime == DateTimeMode::Date => Some(Expr::atom(rt("fromDate", imp))),
        TypeRef::Primitive(_) => None,
        TypeRef::Named { id } => {
            let name = encoder_name(cx, id);
            imp.push(imports::model_value(&name, id));
            Some(Expr::atom(name))
        }
        TypeRef::Array { items } => {
            let f = enc_fn(cx, opts, items, imp)?;
            Some(Expr::call(rt("mapArrayOf", imp), vec![f]))
        }
        TypeRef::Map { values } => {
            let f = enc_fn(cx, opts, values, imp)?;
            Some(Expr::call(rt("mapRecordOf", imp), vec![f]))
        }
        TypeRef::Nullable { inner } => {
            let f = enc_fn(cx, opts, inner, imp)?;
            Some(Expr::call(rt("mapNullableOf", imp), vec![f]))
        }
    }
}

/// JSON kinds as `JSON_*` bits of `runtime/codec.ts`. `JSON_NUMBER` covers
/// whole numbers too, and "any" is every bit.
pub fn kind_bits(kinds: JsonKinds) -> u8 {
    let names = kinds.names();
    if names.is_empty() {
        return 63;
    }
    names
        .into_iter()
        .map(|k| match k {
            JsonKind::Object => 1,
            JsonKind::Array => 2,
            JsonKind::String => 4,
            JsonKind::Integer | JsonKind::Number => 8,
            JsonKind::Boolean => 16,
            JsonKind::Null => 32,
        })
        .fold(0, |bits, b| bits | b)
}

/// `JSON_OBJECT | JSON_STRING` for kind bits (imports recorded).
pub fn kinds_expr(bits: u8, imp: &mut Vec<String>) -> String {
    let names = [
        (1, "JSON_OBJECT"),
        (2, "JSON_ARRAY"),
        (4, "JSON_STRING"),
        (8, "JSON_NUMBER"),
        (16, "JSON_BOOLEAN"),
        (32, "JSON_NULL"),
    ];
    let parts: Vec<String> = names
        .iter()
        .filter(|(b, _)| bits & b != 0)
        .map(|(_, n)| rt(n, imp))
        .collect();
    if parts.is_empty() {
        "0".to_owned()
    } else {
        parts.join(" | ")
    }
}
