//! [`JacksonCodec`]: the jackson backend's [`CodecContract`].
//!
//! | Method | Snippet (for `ty` = `Pet`, `value` = `body`) | Evaluates to |
//! |---|---|---|
//! | `encode_json` | `GeirsJson.toBytes(body.toJson())` | `byte[]` |
//! | `decode_json` | `GeirsJson.fromBytes(bytes, Pet::decodeJson)` | `Pet` (throws `JsonDecodeException`) |
//! | `encode_text` | `GeirsJson.toText(GeirsJson.encodeInt64(value))` | `String` |
//! | `decode_text` | `GeirsJson.fromText(text, GeirsJson::decodeInt64)` | the value (throws `JsonDecodeException`) |
//! | `form_field` | `form.file()` | the record component as declared (`FileUpload`, `Nullable<T>`, or `null` when absent) |
//! | `form_part` | file: `value` (a `FileUpload`, or `byte[]` in a model with a JSON codec); text: `GeirsJson.toText(…)`; JSON: `GeirsJson.toBytes(…)` | see [`PartKind`] |
//! | `validate` | always `None` (the backend does not enforce constraints) | |
//!
//! `GeirsJson` is package-private: transports live in the models' package.
//! Snippets are expressions without a trailing `;`; the fallible ones throw
//! the unchecked `JsonDecodeException`.

use geirs_core::{FormPart, Primitive, TypeId, TypeKind, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind, PartSnippet, Snippet};

use super::Exprs;

/// The jackson backend's codec.
#[derive(Debug, Clone, Copy, Default)]
pub struct JacksonCodec;

/// `true` for types sent as a JSON object/array part (not text).
impl CodecContract for JacksonCodec {
    fn encode_json(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        let x = Exprs::new(cx);
        Snippet::new(format!("GeirsJson.toBytes({})", x.enc_call(ty, value, &[])))
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        let x = Exprs::new(cx);
        Snippet::new(format!(
            "GeirsJson.fromBytes({bytes}, {})",
            x.dec_fn(ty, &[])
        ))
        .fallible()
    }

    fn encode_text(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        let x = Exprs::new(cx);
        Snippet::new(format!("GeirsJson.toText({})", x.enc_call(ty, value, &[])))
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        let x = Exprs::new(cx);
        Snippet::new(format!("GeirsJson.fromText({text}, {})", x.dec_fn(ty, &[]))).fallible()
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
        Snippet::new(format!("{form}.{field}()"))
    }

    fn form_part(&self, cx: &EmitCtx, part: &FormPart, value: &str) -> PartSnippet {
        let item = geirs_plugin::client::part_item(part);
        let x = Exprs::new(cx);
        let (kind, value) = match item {
            TypeRef::Primitive(Primitive::Binary) => (PartKind::File, Snippet::new(value)),
            t if geirs_core::is_json_shaped(cx.ir, t) => (
                PartKind::Json,
                Snippet::new(format!("GeirsJson.toBytes({})", x.enc_call(t, value, &[]))),
            ),
            t => (
                PartKind::Text,
                Snippet::new(format!("GeirsJson.toText({})", x.enc_call(t, value, &[]))),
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
