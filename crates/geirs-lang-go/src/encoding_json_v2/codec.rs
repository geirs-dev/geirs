//! [`JsonCodec`]: the `encoding-json-v2` backend's [`CodecContract`].
//!
//! Go snippets are expressions in the generated package (a transport's
//! file lives next to the model files and `model_runtime.go`). Fallible ones are
//! calls returning `(value, error)`.
//!
//! | Method | Snippet (for `ty` = `Pet`, `value` = `body`) | Evaluates to |
//! |---|---|---|
//! | `encode_json` | `encodeJSON(body)` | `([]byte, error)` |
//! | `decode_json` | `decodeJSON[Pet](data)` | `(Pet, error)` |
//! | `encode_text` | `encodeText(value)` | `(string, error)` |
//! | `decode_text` | `decodeText[T](text)` | `(T, error)` |
//! | `form_field` | `form.File` | the field as declared (`*FileUpload` when optional) |
//! | `form_part` | file: `value` (a `FileUpload`); text: `encodeText(value)`; JSON: `encodeJSON(value)` | see [`PartKind`] |
//! | `validate` | none (`validation = "on"` is not implemented) | |
//!
//! Read-only fields are never written because the structs that have them
//! carry an explicit `MarshalJSON`.

use geirs_core::{FormPart, Primitive, TypeId, TypeKind, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartKind, PartSnippet, Snippet};

/// The `encoding-json-v2` backend's codec.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonCodec;

/// `true` for types sent as a JSON object/array part (not text).
impl CodecContract for JsonCodec {
    fn encode_json(&self, _cx: &EmitCtx, _ty: &TypeRef, value: &str) -> Snippet {
        Snippet::new(format!("encodeJSON({value})")).fallible()
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        let t = cx.type_expr(ty);
        let mut s = Snippet::new(format!("decodeJSON[{}]({bytes})", t.code)).fallible();
        s.imports = t.imports;
        s
    }

    fn encode_text(&self, _cx: &EmitCtx, _ty: &TypeRef, value: &str) -> Snippet {
        Snippet::new(format!("encodeText({value})")).fallible()
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        let t = cx.type_expr(ty);
        let mut s = Snippet::new(format!("decodeText[{}]({text})", t.code)).fallible();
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
                Snippet::new(format!("encodeJSON({value})")).fallible(),
            ),
            _ => (
                PartKind::Text,
                Snippet::new(format!("encodeText({value})")).fallible(),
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
