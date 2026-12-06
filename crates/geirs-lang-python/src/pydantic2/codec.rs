//! [`PydanticCodec`]: the pydantic backend's [`CodecContract`].
//!
//! Bytes in, bytes out: nothing here knows an HTTP library, so `httpx` can
//! send the bytes with `content=…` and `aiohttp` with `data=…`, and both
//! decode what they read (`response.content`, `await response.read()`).
//!
//! `T` is the type expression of `ty` (`Pet`, `list[Pet]`, `Shape | None`).
//! `TypeAdapter[T](T)` is written with the type argument because `pyright
//! --strict` cannot infer it when `T` is an `Annotated` alias or a union.
//!
//! | Method | Snippet (for `value` = `body`) | Evaluates to |
//! |---|---|---|
//! | `encode_json` | `TypeAdapter[T](T).dump_json(body, by_alias=True, exclude_unset=True)` | `bytes` (read-only fields are `Field(exclude=True)`) |
//! | `decode_json` | `TypeAdapter[T](T).validate_json(data)` | a `T`; raises `pydantic.ValidationError` |
//! | `encode_text` | `to_text(value)` | `str` (`true`/`false`, enum value, RFC 3339) |
//! | `decode_text` | `TypeAdapter[T](T).validate_strings(text)` | a `T`; raises |
//! | `form_field` | `form.file` | the field as declared (`T \| None` when optional) |
//! | `form_part` | file: `to_upload(value)` (a `FileUpload`); text: `to_text(value)`; JSON: `TypeAdapter[T](T).dump_json(value, …)` | see [`PartKind`] |
//! | `validate` | `TypeAdapter[T](T).validate_python(value)` when `validation = "on"` (models revalidate instances), else `None` | the value; raises |
//!
//! Imports are Python lines for the module that holds the client:
//! `from pydantic import TypeAdapter`, `from .models import Pet`,
//! `from ._model_runtime import to_text`.

use geirs_core::{FormPart, Primitive, TypeId, TypeKind, TypeRef};
use geirs_plugin::{Code, CodecContract, EmitCtx, PartKind, PartSnippet, Snippet, Validation};

use crate::naming;

/// The pydantic backend's codec.
#[derive(Debug, Clone, Copy, Default)]
pub struct PydanticCodec;

const ADAPTER_IMPORT: &str = "from pydantic import TypeAdapter";
const TO_TEXT_IMPORT: &str = "from ._model_runtime import to_text";
const TO_UPLOAD_IMPORT: &str = "from ._model_runtime import to_upload";

/// `TypeAdapter[T](T)` and its imports.
///
/// The argument of a nullable string alias is `typing.Annotated[T, None]`:
/// strict pyright reads `Alias | None` there as a `_SpecialForm` value, not
/// a type form.
fn adapter(cx: &EmitCtx, ty: &TypeRef) -> (Code, Vec<String>) {
    let t = cx.type_expr(ty);
    let mut imports = vec![ADAPTER_IMPORT.to_owned()];
    imports.extend(t.imports);
    let arg = if nullable_string_alias(cx, ty) {
        imports.push("import typing".to_owned());
        Code::wrap("typing.Annotated[", &t.code, ", None]")
    } else {
        t.code.clone()
    };
    let code = Code::concat([
        &Code::new("TypeAdapter["),
        &t.code,
        &Code::new("]("),
        &arg,
        &Code::new(")"),
    ]);
    (code, imports)
}

fn nullable_string_alias(cx: &EmitCtx, ty: &TypeRef) -> bool {
    let TypeRef::Nullable { inner } = ty else {
        return false;
    };
    let TypeRef::Named { id } = inner.as_ref() else {
        return false;
    };
    matches!(
        cx.ir.types.get(id).map(|d| &d.kind),
        Some(
            TypeKind::Alias(_)
                | TypeKind::Tuple(_)
                | TypeKind::UntaggedUnion(_)
                | TypeKind::TaggedUnion(_)
        )
    ) && super::items::string_aliases(cx).contains(id)
}

fn snippet(code: impl Into<Code>, imports: Vec<String>, fallible: bool) -> Snippet {
    let mut s = Snippet::new(code);
    s.imports = imports;
    s.fallible = fallible;
    s
}

/// `true` for types sent as a JSON object/array part (not text).
impl CodecContract for PydanticCodec {
    fn encode_json(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet {
        let (a, imports) = adapter(cx, ty);
        snippet(
            Code::wrap(
                "",
                &a,
                &format!(".dump_json({value}, by_alias=True, exclude_unset=True)"),
            ),
            imports,
            true,
        )
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        let (a, imports) = adapter(cx, ty);
        snippet(
            Code::wrap("", &a, &format!(".validate_json({bytes})")),
            imports,
            true,
        )
    }

    fn encode_text(&self, _cx: &EmitCtx, _ty: &TypeRef, value: &str) -> Snippet {
        snippet(
            format!("to_text({value})"),
            vec![TO_TEXT_IMPORT.to_owned()],
            false,
        )
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        let (a, imports) = adapter(cx, ty);
        snippet(
            Code::wrap("", &a, &format!(".validate_strings({text})")),
            imports,
            true,
        )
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
                || naming::value_name(&part.name),
                |f| cx.naming().field_name(&f.name),
            );
        Snippet::new(format!("{form}.{field}"))
    }

    fn form_part(&self, cx: &EmitCtx, part: &FormPart, value: &str) -> PartSnippet {
        let item = geirs_plugin::client::part_item(part);
        let (kind, value) = match item {
            TypeRef::Primitive(Primitive::Binary) => (
                PartKind::File,
                snippet(
                    format!("to_upload({value})"),
                    vec![TO_UPLOAD_IMPORT.to_owned()],
                    false,
                ),
            ),
            t if geirs_core::is_json_shaped(cx.ir, t) => {
                let (a, imports) = adapter(cx, t);
                (
                    PartKind::Json,
                    snippet(
                        Code::wrap(
                            "",
                            &a,
                            &format!(".dump_json({value}, by_alias=True, exclude_unset=True)"),
                        ),
                        imports,
                        true,
                    ),
                )
            }
            _ => (
                PartKind::Text,
                snippet(
                    format!("to_text({value})"),
                    vec![TO_TEXT_IMPORT.to_owned()],
                    false,
                ),
            ),
        };
        PartSnippet {
            kind,
            value,
            content_type: part.content_type.clone(),
        }
    }

    fn validate(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Option<Snippet> {
        (cx.common_options().validation == Validation::On).then(|| {
            let (a, imports) = adapter(cx, ty);
            snippet(
                Code::wrap("", &a, &format!(".validate_python({value})")),
                imports,
                true,
            )
        })
    }
}
