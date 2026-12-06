//! The schema backends' [`CodecContract`]: the `plain` snippets (the
//! models are the same), plus `validate` when `validation = "on"`.
//!
//! | Method | Snippet |
//! |---|---|
//! | `validate` | `validateBody(Pet, value)` (`zPet` with prefixed names; `validateBody(z.array(Pet), value)` for other types): throws `ValidationError` before the value is sent |
//! | everything else | as [`PlainCodec`] |

use geirs_core::{FormPart, TypeId, TypeRef};
use geirs_plugin::{CodecContract, EmitCtx, PartSnippet, Snippet, Validation};

use super::{Dialect, schema_expr};
use crate::imports;
use crate::plain::PlainCodec;

/// The codec of the `zod` and `valibot` backends.
#[derive(Debug, Clone, Copy)]
pub struct SchemaCodec(pub Dialect);

static PLAIN: PlainCodec = PlainCodec;

impl CodecContract for SchemaCodec {
    fn encode_json(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        PLAIN.encode_json(cx, ty, value)
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        PLAIN.decode_json(cx, ty, bytes)
    }

    fn encode_text(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        PLAIN.encode_text(cx, ty, value)
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        PLAIN.decode_text(cx, ty, text)
    }

    fn form_field(&self, cx: &EmitCtx, form_type: &TypeId, part: &FormPart, form: &str) -> Snippet {
        PLAIN.form_field(cx, form_type, part, form)
    }

    fn form_part(&self, cx: &EmitCtx, part: &FormPart, value: &str) -> PartSnippet {
        PLAIN.form_part(cx, part, value)
    }

    fn validate(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Option<Snippet> {
        if cx.common_options().validation != Validation::On {
            return None;
        }
        let (schema, mut imports) = schema_expr(cx, self.0, ty);
        imports.push(imports::src_value("validateBody", self.0.runtime()));
        let mut s = Snippet::new(format!("validateBody({schema}, {value})"));
        s.imports = imports;
        s.fallible = true;
        Some(s)
    }
}
