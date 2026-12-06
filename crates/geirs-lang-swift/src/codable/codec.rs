//! [`CodableCodec`]: the codable backend's [`CodecContract`].
//!
//! | Method | Snippet (for `ty` = `Pet`, `value` = `body`) | Evaluates to |
//! |---|---|---|
//! | `encode_json` | `try JSONEncoder().encode(body)` | `Data` (throws) |
//! | `decode_json` | `try JSONDecoder().decode(Pet.self, from: bytes)` | `Pet` (throws) |
//! | `encode_text` | `try encodeText(value)` | `String` (throws) |
//! | `decode_text` | `try decodeText(Pet.self, from: text)` | `Pet` (throws) |
//! | `form_field` | `form.file` | the field as declared in the form model (`FileUpload`, or optional) |
//! | `form_part` | file: `value` (a `FileUpload`); text: `try encodeText(value)`; JSON: `try JSONEncoder().encode(value)` | see [`PartKind`] |
//! | `validate` | always `None` (the backend does not enforce constraints) | |
//!
//! `encodeText` / `decodeText` are internal helpers of `ModelRuntime.swift`: they
//! go through the model's own `Codable` conformance, so enums, date-times
//! and numbers use their wire form (a `UUID` is written in lower case, as
//! RFC 4122 asks; Foundation's own encoding is upper case). Transports live in
//! the same module.

use geirs_core::{FormPart, Primitive, TypeId, TypeKind, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind, PartSnippet, Snippet};

/// The codable backend's codec.
#[derive(Debug, Clone, Copy, Default)]
pub struct CodableCodec;

/// `true` for types sent as a JSON object/array part (not text).
impl CodecContract for CodableCodec {
    fn encode_json(&self, _cx: &EmitCtx, _ty: &TypeRef, value: &str) -> Snippet {
        Snippet::new(format!("try JSONEncoder().encode({value})"))
            .fallible()
            .import("Foundation")
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        let t = cx.type_expr(ty);
        let mut s = Snippet::new(format!(
            "try JSONDecoder().decode({}.self, from: {bytes})",
            t.code
        ))
        .fallible()
        .import("Foundation");
        s.imports.extend(t.imports);
        s
    }

    fn encode_text(&self, _cx: &EmitCtx, _ty: &TypeRef, value: &str) -> Snippet {
        Snippet::new(format!("try encodeText({value})")).fallible()
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        let t = cx.type_expr(ty);
        let mut s =
            Snippet::new(format!("try decodeText({}.self, from: {text})", t.code)).fallible();
        s.imports = t.imports;
        s
    }

    fn form_field(&self, cx: &EmitCtx, form_type: &TypeId, part: &FormPart, form: &str) -> Snippet {
        let field = cx
            .ir
            .types
            .get(form_type)
            .and_then(|d| match &d.kind {
                TypeKind::Struct(s) => s.fields.iter().find(|f| f.wire_name == part.wire_name),
                _ => None,
            })
            .map_or_else(
                || cx.naming().field_name(&part.name),
                |f| cx.naming().field_name(&f.name),
            );
        Snippet::new(format!("{form}.{field}"))
    }

    fn form_part(&self, cx: &EmitCtx, part: &FormPart, value: &str) -> PartSnippet {
        let item = geirs_plugin::client::part_item(part);
        let (kind, value) = match item {
            TypeRef::Primitive(Primitive::Binary) => (PartKind::File, Snippet::new(value)),
            t if geirs_core::is_json_shaped(cx.ir, t) => (
                PartKind::Json,
                Snippet::new(format!("try JSONEncoder().encode({value})"))
                    .fallible()
                    .import("Foundation"),
            ),
            _ => (
                PartKind::Text,
                Snippet::new(format!("try encodeText({value})")).fallible(),
            ),
        };
        PartSnippet {
            kind,
            value,
            content_type: part.content_type.clone(),
        }
    }

    fn validate(&self, _cx: &EmitCtx, _ty: &TypeRef, _value: &str) -> Option<Snippet> {
        None
    }
}
