//! [`SerdeCodec`]: the serde backend's [`CodecContract`].
//!
//! | Method | Snippet (for `ty` = `Pet`, `value` = `body`) | Evaluates to |
//! |---|---|---|
//! | `encode_json` | `serde_json::to_vec(&body)` | `Result<Vec<u8>, serde_json::Error>` |
//! | `decode_json` | `serde_json::from_slice::<Pet>(&bytes)` | `Result<Pet, serde_json::Error>` |
//! | `encode_text` | `crate::model_runtime::to_text(&value)` | `Result<String, serde_json::Error>` |
//! | `decode_text` | `crate::model_runtime::from_text::<T>(&text)` | `Result<T, serde_json::Error>` |
//!
//! `value` is an expression of the type itself (a place, not a reference):
//! the snippets borrow it.
//! | `form_field` | `&form.file` | `&T` as declared in the form model (`&Option<T>` when optional) |
//! | `form_part` | file: `value` (a `&model_runtime::FileUpload`); text: `crate::model_runtime::to_text(value)`; JSON: `serde_json::to_vec(value)` | see [`PartKind`] |
//! | `validate` | `crate::model_runtime::Validate::validate(&body)` (validation on) | `Result<(), model_runtime::ValidationError>` |
//!
//! With `datetime = "time"`, values whose type holds a date or date-time
//! outside a struct (`Vec<OffsetDateTime>` as a body, a `date-time` query
//! parameter) go through `crate::model_runtime::timefmt::{Ser, De}` so they use
//! RFC 3339: the `time` crate's own serde format is not RFC 3339.

use geirs_core::{FormPart, Primitive, TypeId, TypeKind, TypeRef};
use geirs_plugin::{Code, CodecContract, EmitCtx, PartKind, PartSnippet, Snippet, Validation};

use super::Gen;

/// The serde backend's codec.
#[derive(Debug, Clone, Copy, Default)]
pub struct SerdeCodec;

fn time_aware(cx: &EmitCtx, ty: &TypeRef) -> bool {
    Gen::new(cx).is_ok_and(|g| g.contains_time(ty))
}

/// `true` for types sent as a JSON object/array part (not text).
impl CodecContract for SerdeCodec {
    fn encode_json(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        if time_aware(cx, ty) {
            Snippet::new(format!(
                "serde_json::to_vec(&crate::model_runtime::timefmt::Ser(&{value}))"
            ))
            .fallible()
        } else {
            Snippet::new(format!("serde_json::to_vec(&{value})")).fallible()
        }
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        let t = cx.type_expr(ty);
        let s = if time_aware(cx, ty) {
            Snippet::new(Code::wrap(
                "serde_json::from_slice::<crate::model_runtime::timefmt::De<",
                &t.code,
                &format!(">>(&{bytes}).map(|v| v.0)"),
            ))
        } else {
            Snippet::new(Code::wrap(
                "serde_json::from_slice::<",
                &t.code,
                &format!(">(&{bytes})"),
            ))
        };
        let mut s = s.fallible();
        s.imports = t.imports;
        s
    }

    fn encode_text(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        if time_aware(cx, ty) {
            Snippet::new(format!(
                "crate::model_runtime::to_text(&crate::model_runtime::timefmt::Ser(&{value}))"
            ))
            .fallible()
        } else {
            Snippet::new(format!("crate::model_runtime::to_text(&{value})")).fallible()
        }
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        let t = cx.type_expr(ty);
        let s = if time_aware(cx, ty) {
            Snippet::new(Code::wrap(
                "crate::model_runtime::from_text::<crate::model_runtime::timefmt::De<",
                &t.code,
                &format!(">>(&{text}).map(|v| v.0)"),
            ))
        } else {
            Snippet::new(Code::wrap(
                "crate::model_runtime::from_text::<",
                &t.code,
                &format!(">(&{text})"),
            ))
        };
        let mut s = s.fallible();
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
        Snippet::new(format!("&{form}.{field}"))
    }

    fn form_part(&self, cx: &EmitCtx, part: &FormPart, value: &str) -> PartSnippet {
        let item = geirs_plugin::client::part_item(part);
        let (kind, value) = match item {
            TypeRef::Primitive(Primitive::Binary) => (PartKind::File, Snippet::new(value)),
            t if geirs_core::is_json_shaped(cx.ir, t) => (
                PartKind::Json,
                Snippet::new(format!("serde_json::to_vec({value})")).fallible(),
            ),
            _ => (
                PartKind::Text,
                Snippet::new(format!("crate::model_runtime::to_text({value})")).fallible(),
            ),
        };
        PartSnippet {
            kind,
            value,
            content_type: part.content_type.clone(),
        }
    }

    fn validate(&self, cx: &EmitCtx, _ty: &TypeRef, value: &str) -> Option<Snippet> {
        (cx.common_options().validation == Validation::On).then(|| {
            Snippet::new(format!(
                "crate::model_runtime::Validate::validate(&{value})"
            ))
            .fallible()
        })
    }
}
