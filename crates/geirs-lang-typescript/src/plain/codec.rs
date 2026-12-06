//! The `plain` backend's [`CodecContract`]: TypeScript expressions.
//!
//! | Method | Snippet |
//! |---|---|
//! | `encode_json` | `JSON.stringify(encodeX(value))`: JSON **text** (a `string` is what `fetch` sends) |
//! | `decode_json` | `decodeX(parseJson(text), "$")` (throws `DecodeError`) |
//! | `encode_text` | the text form: `value` for strings and string enums, `String(value)` for numbers and booleans, `fromDate(value)` for a `Date`; other values as JSON text |
//! | `decode_text` | `asString(text, "$")`-style decoders (`Number(text)` / `text === "true"` first for numbers and booleans) |
//! | `form_field` | `form.<property>` of the form model |
//! | `form_part` | files: the `FileUpload` value; scalars: the text form; anything else: JSON text |
//! | `validate` | `None` (validation is not implemented) |
//!
//! Imports are in the syntax of [`crate::imports`] (`decodeX from
//! @model:<TypeId>`, `parseJson from @src:runtime/codec`).

use geirs_core::{FormPart, Primitive, StringFormat, TypeId, TypeKind, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind, PartSnippet, Snippet};

use super::exprs::{self, dec, enc, rt};
use crate::fmt::{Expr, parse_expr};
use crate::options::{DateTimeMode, TsOptions};

#[derive(Debug, Clone, Copy, Default)]
pub struct PlainCodec;

fn snippet(code: String, imports: Vec<String>, fallible: bool) -> Snippet {
    let mut s = Snippet::new(code);
    s.imports = imports;
    s.fallible = fallible;
    s
}

fn opts(cx: &EmitCtx) -> TsOptions {
    cx.options().unwrap_or_default()
}

/// The type after following aliases (to decide how a value is written as
/// text).
fn resolve<'a>(cx: &'a EmitCtx, ty: &'a TypeRef) -> &'a TypeRef {
    let mut t = ty;
    for _ in 0..=cx.ir.types.len() {
        match t {
            TypeRef::Named { id } => match cx.ir.types.get(id).map(|d| &d.kind) {
                Some(TypeKind::Alias(a)) if cx.type_override(id).is_none() => t = &a.target,
                _ => return t,
            },
            TypeRef::Nullable { inner } => t = inner,
            _ => return t,
        }
    }
    t
}

/// The text form of `value` of type `ty`, as an expression.
fn text_of(cx: &EmitCtx, ty: &TypeRef, value: &str, imp: &mut Vec<String>) -> String {
    let o = opts(cx);
    match resolve(cx, ty) {
        TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::DateTime),
        }) if o.datetime == DateTimeMode::Date && !cx.is_overridden(ty) => {
            format!("{}({value})", rt("fromDate", imp))
        }
        TypeRef::Primitive(Primitive::String { .. }) => value.to_owned(),
        TypeRef::Primitive(
            Primitive::Integer { .. } | Primitive::Float { .. } | Primitive::Bool,
        ) => {
            format!("String({value})")
        }
        TypeRef::Named { id } => match cx.ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Enum(e)) => match e.repr {
                geirs_core::EnumRepr::String => value.to_owned(),
                geirs_core::EnumRepr::Integer { .. } => format!("String({value})"),
            },
            _ => json_text(cx, ty, value, imp),
        },
        _ => json_text(cx, ty, value, imp),
    }
}

fn json_text(cx: &EmitCtx, ty: &TypeRef, value: &str, imp: &mut Vec<String>) -> String {
    let e = enc(cx, &opts(cx), ty, Expr::atom(value), imp);
    format!("JSON.stringify({})", e.flat())
}

impl CodecContract for PlainCodec {
    fn encode_json(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        let mut imp = Vec::new();
        let code = json_text(cx, ty, value, &mut imp);
        snippet(code, imp, false)
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        let mut imp = Vec::new();
        let parsed = Expr::call(rt("parseJson", &mut imp), vec![parse_expr(bytes)]);
        let e = dec(cx, &opts(cx), ty, parsed, Expr::atom("\"$\""), &mut imp);
        snippet(e.flat(), imp, true)
    }

    fn encode_text(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        let mut imp = Vec::new();
        let code = text_of(cx, ty, value, &mut imp);
        snippet(code, imp, false)
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        let mut imp = Vec::new();
        let raw = match resolve(cx, ty) {
            TypeRef::Primitive(Primitive::Integer { .. } | Primitive::Float { .. }) => {
                format!("Number({text})")
            }
            TypeRef::Primitive(Primitive::Bool) => format!("{text} === \"true\""),
            TypeRef::Named { id } => match cx.ir.types.get(id).map(|d| &d.kind) {
                Some(TypeKind::Enum(e))
                    if matches!(e.repr, geirs_core::EnumRepr::Integer { .. }) =>
                {
                    format!("Number({text})")
                }
                _ => text.to_owned(),
            },
            _ => text.to_owned(),
        };
        let e = dec(
            cx,
            &opts(cx),
            ty,
            Expr::atom(raw),
            Expr::atom("\"$\""),
            &mut imp,
        );
        snippet(e.flat(), imp, true)
    }

    fn form_field(&self, cx: &EmitCtx, form_type: &TypeId, part: &FormPart, form: &str) -> Snippet {
        let field = match cx.ir.types.get(form_type).map(|d| &d.kind) {
            Some(TypeKind::Struct(s)) => s
                .fields
                .iter()
                .find(|f| f.wire_name == part.wire_name)
                .map(|f| cx.naming().field_name(&f.name)),
            _ => None,
        }
        .unwrap_or_else(|| cx.naming().field_name(&part.name));
        Snippet::new(format!("{form}.{field}"))
    }

    fn form_part(&self, cx: &EmitCtx, part: &FormPart, value: &str) -> PartSnippet {
        let item = geirs_plugin::client::part_item(part);
        let mut imp = Vec::new();
        let (kind, code) = match resolve(cx, item) {
            TypeRef::Primitive(Primitive::Binary) => (PartKind::File, value.to_owned()),
            TypeRef::Primitive(_) => (PartKind::Text, text_of(cx, item, value, &mut imp)),
            TypeRef::Named { id }
                if matches!(
                    cx.ir.types.get(id).map(|d| &d.kind),
                    Some(TypeKind::Enum(_))
                ) =>
            {
                (PartKind::Text, text_of(cx, item, value, &mut imp))
            }
            _ => (PartKind::Json, json_text(cx, item, value, &mut imp)),
        };
        PartSnippet {
            kind,
            value: snippet(code, imp, false),
            content_type: part.content_type.clone(),
        }
    }

    fn validate(&self, _cx: &EmitCtx, _ty: &TypeRef, _value: &str) -> Option<Snippet> {
        None
    }
}

/// The name of the decoder of a named type (for runners and tests).
pub fn decoder_of(cx: &EmitCtx, id: &TypeId) -> String {
    exprs::decoder_name(cx, id)
}

/// The name of the encoder of a named type (for runners and tests).
pub fn encoder_of(cx: &EmitCtx, id: &TypeId) -> String {
    exprs::encoder_name(cx, id)
}
