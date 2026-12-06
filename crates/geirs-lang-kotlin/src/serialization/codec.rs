//! [`SerializationCodec`]: the kotlinx-serialization backend's
//! [`CodecContract`].
//!
//! | Method | Snippet (for `ty` = `Pet`, `value` = `body`) | Evaluates to |
//! |---|---|---|
//! | `encode_json` | `defaultJson.encodeToString(Pet.serializer(), body)` | `String` (throws `SerializationException`) |
//! | `decode_json` | `defaultJson.decodeFromString(Pet.serializer(), bytes)` | `Pet` |
//! | `encode_text` | `encodeText(Pet.serializer(), value)` | `String` |
//! | `decode_text` | `decodeText(Pet.serializer(), text)` | `Pet` |
//! | `form_field` | `form.file` | the property as declared in the form model (`FileUpload`, or optional) |
//! | `form_part` | file: `value` (a `FileUpload`); text: `encodeText(…)`; JSON: `defaultJson.encodeToString(…)` | see [`PartKind`] |
//! | `validate` | always `None` (the backend does not enforce constraints) | |
//!
//! `defaultJson`, `encodeText` and `decodeText` live in `ModelRuntime.kt`; they
//! go through the model's own serializer, so enums, date-times and numbers
//! use their wire form. Each snippet carries the imports its serializer
//! expression needs in another file of the package (`ListSerializer`,
//! `nullable`, the builtin `serializer()` extensions, `JsonElement`) and
//! those of the value's type (`java.time.OffsetDateTime`, ...). Kotlin has no checked exceptions: every snippet is
//! marked fallible because each can throw `SerializationException`.

use geirs_core::{FormPart, Primitive, TypeId, TypeKind, TypeRef};
use geirs_plugin::{Code, CodecContract, EmitCtx, PartKind, PartSnippet, Snippet};

use super::Gen;

/// The kotlinx-serialization backend's codec.
#[derive(Debug, Clone, Copy, Default)]
pub struct SerializationCodec;

/// `true` for types sent as a JSON object/array part (not text).
/// The imports a serializer expression needs outside `Models.kt` (the
/// builtin serializers are extension functions or top-level functions).
fn ser_imports(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    if code.contains("ListSerializer(") {
        out.push("kotlinx.serialization.builtins.ListSerializer".to_owned());
    }
    if code.contains("MapSerializer(") {
        out.push("kotlinx.serialization.builtins.MapSerializer".to_owned());
    }
    if code.contains(".nullable") {
        out.push("kotlinx.serialization.builtins.nullable".to_owned());
    }
    let builtin = [
        "String", "Boolean", "Byte", "Short", "Int", "Long", "Float", "Double", "UByte", "UShort",
        "UInt", "ULong",
    ]
    .iter()
    .any(|p| crate::naming::has_word(code, &format!("{p}.serializer")));
    if builtin {
        out.push("kotlinx.serialization.builtins.serializer".to_owned());
    }
    if crate::naming::has_word(code, "JsonElement") {
        out.push("kotlinx.serialization.json.JsonElement".to_owned());
    }
    out
}

/// A snippet calling `code`, with the imports of its serializer and of
/// `ty`'s Kotlin type.
fn with_imports(cx: &EmitCtx, ty: &TypeRef, code: Code) -> Snippet {
    let mut s = Snippet::new(code).fallible();
    let mut imports = ser_imports(&s.code.to_string());
    for i in cx.type_expr(ty).imports {
        if !imports.contains(&i) {
            imports.push(i);
        }
    }
    s.imports = imports;
    s
}

/// The serializer expression of `ty` (as the models spell it).
fn ser(cx: &EmitCtx, ty: &TypeRef) -> Code {
    match Gen::new(cx) {
        Ok(g) => g.ser(ty, &[]),
        Err(_) => Code::wrap(
            "kotlinx.serialization.serializer<",
            &cx.type_expr(ty).code,
            ">()",
        ),
    }
}

/// `<head>(<serializer>, <args>)`.
fn call(head: &str, serializer: &Code, args: &str) -> Code {
    Code::wrap(&format!("{head}("), serializer, &format!(", {args})"))
}

impl CodecContract for SerializationCodec {
    fn encode_json(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        with_imports(
            cx,
            ty,
            call("defaultJson.encodeToString", &ser(cx, ty), value),
        )
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        with_imports(
            cx,
            ty,
            call("defaultJson.decodeFromString", &ser(cx, ty), bytes),
        )
    }

    fn encode_text(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        with_imports(cx, ty, call("encodeText", &ser(cx, ty), value))
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        with_imports(cx, ty, call("decodeText", &ser(cx, ty), text))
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
                with_imports(
                    cx,
                    t,
                    call("defaultJson.encodeToString", &ser(cx, t), value),
                ),
            ),
            t => (
                PartKind::Text,
                with_imports(cx, t, call("encodeText", &ser(cx, t), value)),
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
