//! [`DataclassesCodec`]: the `dataclasses` backend's [`CodecContract`], and
//! the decoder expressions models and snippets share.
//!
//! A *decoder* is a Python callable `(value, path) -> T` that turns a JSON
//! value (`json.loads` output) into a `T` and raises `_model_runtime.DecodeError`
//! naming the path of a value that does not fit. Decoders compose:
//!
//! | IR | Decoder expression |
//! |---|---|
//! | `string` / `integer` / `number` / `boolean` / `any` | `_model_runtime.decode_str` / `decode_int` / `decode_float` / `decode_bool` / `decode_any` |
//! | `bytes` | `_model_runtime.decode_bytes` (base64) |
//! | `string:date-time` / `date` / `uuid` | `_model_runtime.decode_datetime` / `decode_date` / `decode_uuid` (`decode_str` when the option maps them to `str`) |
//! | `array` / `map` / `nullable` | `_model_runtime.list_of(D)` / `dict_of(D)` / `nullable(D)` |
//! | struct, union variant | `Pet.from_json_value` |
//! | enum | `_model_runtime.str_enum(Color)` / `_model_runtime.int_enum(Priority)` |
//! | alias, tagged or untagged union | `decode_shape` (a function in its unit's module) |
//! | `[targets.types]` override | `_model_runtime.construct(T)`: `T(value)` |
//!
//! Encoding needs no type: `_model_runtime.to_json` encodes any model (its
//! `to_json_value()`), enum, date-time, date, UUID, bytes, list or dict.
//!
//! | Method | Snippet (for `value` = `body`) | Evaluates to |
//! |---|---|---|
//! | `encode_json` | `_model_runtime.encode_json(body)` | `bytes` (read-only fields are never written) |
//! | `decode_json` | `_model_runtime.decode_json(data, D)` | a `T`; raises `_model_runtime.DecodeError` (a `ValueError`) |
//! | `encode_text` | `_model_runtime.to_text(value)` | `str` (`true`/`false`, enum value, RFC 3339) |
//! | `decode_text` | `_model_runtime.decode_text(text, D)` | a `T`; raises |
//! | `form_field` | `form.file` | the field as declared (`T \| None` when optional) |
//! | `form_part` | file: `_model_runtime.to_upload(value)`; text: `_model_runtime.to_text(value)`; JSON: `_model_runtime.encode_json(value)` | see [`PartKind`] |
//! | `validate` | `_model_runtime.validate(value)` (with the `_model_runtime.Rules` of an alias's constraints) when `validation = "on"`, else `None` | the value; raises `_model_runtime.ValidationError` |
//!
//! Imports are Python lines for a module of the same package:
//! `from . import _model_runtime` and `from .models import Pet` for every model
//! name a snippet refers to.

use std::collections::BTreeSet;

use geirs_core::{FormPart, Ir, Primitive, StringFormat, TypeId, TypeKind, TypeRef};
use geirs_plugin::json_kinds::{JsonKind, JsonKinds};
use geirs_plugin::{
    Code, CodecContract, EmitCtx, PartKind, PartSnippet, Snippet, TypeExpr, Validation,
};

use super::plan::{DcPlan, NamedDecoder};
use crate::options::{DateTimeLib, PythonOptions, UuidLib};

/// `from . import _model_runtime`.
pub const RUNTIME_IMPORT: &str = "from . import _model_runtime";

/// Builds decoder expressions (see the module docs).
pub(crate) struct Decoders<'a> {
    pub plan: &'a DcPlan,
    pub datetime: DateTimeLib,
    pub uuid: UuidLib,
    /// The `[targets.types]` override of a type node, if any.
    pub overridden: &'a dyn Fn(&TypeRef) -> Option<TypeExpr>,
}

/// What a decoder expression needs besides `_model_runtime`.
#[derive(Debug, Default)]
pub(crate) struct Needs {
    /// Import lines of `[targets.types]` overrides.
    pub imports: BTreeSet<String>,
}

impl Decoders<'_> {
    /// The decoder expression of `ty`.
    pub fn expr(&self, ty: &TypeRef, needs: &mut Needs) -> Code {
        if let Some(o) = (self.overridden)(ty) {
            needs.imports.extend(o.imports);
            return Code::wrap("_model_runtime.construct(", &o.code, ")");
        }
        match ty {
            TypeRef::Primitive(p) => Code::new(self.primitive(p)),
            TypeRef::Array { items } => {
                Code::wrap("_model_runtime.list_of(", &self.expr(items, needs), ")")
            }
            TypeRef::Map { values } => {
                Code::wrap("_model_runtime.dict_of(", &self.expr(values, needs), ")")
            }
            TypeRef::Nullable { inner } => {
                Code::wrap("_model_runtime.nullable(", &self.expr(inner, needs), ")")
            }
            TypeRef::Named { id } => self.named(id),
        }
    }

    fn primitive(&self, p: &Primitive) -> &'static str {
        match p {
            Primitive::Integer { .. } => "_model_runtime.decode_int",
            Primitive::Float { .. } => "_model_runtime.decode_float",
            Primitive::Bool => "_model_runtime.decode_bool",
            Primitive::Binary => "_model_runtime.decode_bytes",
            Primitive::JsonValue => "_model_runtime.decode_any",
            Primitive::String { format } => match (format, self.datetime, self.uuid) {
                (Some(StringFormat::DateTime), DateTimeLib::Datetime, _) => {
                    "_model_runtime.decode_datetime"
                }
                (Some(StringFormat::Date), DateTimeLib::Datetime, _) => {
                    "_model_runtime.decode_date"
                }
                (Some(StringFormat::Uuid), _, UuidLib::Uuid) => "_model_runtime.decode_uuid",
                _ => "_model_runtime.decode_str",
            },
        }
    }

    fn named(&self, id: &TypeId) -> Code {
        let model = |n: String| Code::model(id, n);
        match self.plan.decoder(id) {
            NamedDecoder::Class(c) => Code::wrap("", &model(c), ".from_json_value"),
            NamedDecoder::StrEnum(c) => Code::wrap("_model_runtime.str_enum(", &model(c), ")"),
            NamedDecoder::IntEnum(c) => Code::wrap("_model_runtime.int_enum(", &model(c), ")"),
            NamedDecoder::Function(f) => model(f),
            NamedDecoder::Raw => Code::new("_model_runtime.decode_any"),
        }
    }
}

/// JSON kinds as `_model_runtime` words, space separated (empty: any): the order
/// of an untagged union is only tried on them.
pub(crate) fn kind_words(kinds: JsonKinds) -> String {
    kinds
        .names()
        .into_iter()
        .map(|k| match k {
            JsonKind::Boolean => "boolean",
            JsonKind::Integer => "integer",
            JsonKind::Number => "number",
            JsonKind::String => "string",
            JsonKind::Array => "array",
            JsonKind::Object => "object",
            JsonKind::Null => "null",
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The decoder expression of `ty` in an IR without type overrides, with
/// the default options and model names prefixed by `prefix` (`models.`):
/// what the round-trip and conformance runners evaluate.
pub fn decoder_for_ir(ir: &Ir, ty: &TypeRef, prefix: &str) -> String {
    let plan = DcPlan::from_ir(ir, &crate::PythonNaming, &|_| false);
    let d = Decoders {
        plan: &plan,
        datetime: DateTimeLib::Datetime,
        uuid: UuidLib::Uuid,
        overridden: &|_| None,
    };
    d.expr(ty, &mut Needs::default())
        .render(&|_, name| format!("{prefix}{name}"))
}

/// The `dataclasses` backend's codec.
#[derive(Debug, Clone, Copy, Default)]
pub struct DataclassesCodec;

fn snippet(code: impl Into<Code>, imports: Vec<String>, fallible: bool) -> Snippet {
    let mut s = Snippet::new(code);
    s.imports = imports;
    s.fallible = fallible;
    s
}

fn runtime_snippet(code: String, fallible: bool) -> Snippet {
    snippet(code, vec![RUNTIME_IMPORT.to_owned()], fallible)
}

/// The decoder of `ty` for a module of the package.
fn decoder(cx: &EmitCtx, ty: &TypeRef) -> (Code, Vec<String>) {
    let options = PythonOptions::resolve(cx).unwrap_or_default();
    let plan = DcPlan::new(cx);
    let overridden = |t: &TypeRef| override_of(cx, t);
    let d = Decoders {
        plan: &plan,
        datetime: options.datetime,
        uuid: options.uuid,
        overridden: &overridden,
    };
    let mut needs = Needs::default();
    let code = d.expr(ty, &mut needs);
    let mut imports = vec![RUNTIME_IMPORT.to_owned()];
    imports.extend(needs.imports);
    (code, imports)
}

/// The override of one type node (not of the types nested in it).
pub(crate) fn override_of(cx: &EmitCtx, ty: &TypeRef) -> Option<TypeExpr> {
    match ty {
        TypeRef::Named { .. } | TypeRef::Primitive(_) if cx.is_overridden(ty) => {
            Some(cx.type_expr(ty))
        }
        _ => None,
    }
}

/// `true` for types sent as a JSON part (not text) in a multipart body.
impl CodecContract for DataclassesCodec {
    fn encode_json(&self, _cx: &EmitCtx, _ty: &TypeRef, value: &str) -> Snippet {
        runtime_snippet(format!("_model_runtime.encode_json({value})"), true)
    }

    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet {
        let (d, imports) = decoder(cx, ty);
        snippet(
            Code::wrap(&format!("_model_runtime.decode_json({bytes}, "), &d, ")"),
            imports,
            true,
        )
    }

    fn encode_text(&self, _cx: &EmitCtx, _ty: &TypeRef, value: &str) -> Snippet {
        runtime_snippet(format!("_model_runtime.to_text({value})"), false)
    }

    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet {
        let (d, imports) = decoder(cx, ty);
        snippet(
            Code::wrap(&format!("_model_runtime.decode_text({text}, "), &d, ")"),
            imports,
            true,
        )
    }

    fn form_field(&self, cx: &EmitCtx, form_type: &TypeId, part: &FormPart, form: &str) -> Snippet {
        let field = match cx.ir.types.get(form_type).map(|d| &d.kind) {
            Some(TypeKind::Struct(s)) => super::plan::field_names(cx.naming(), s)
                .into_iter()
                .zip(&s.fields)
                .find(|(_, f)| f.wire_name == part.wire_name)
                .map(|(n, _)| n),
            _ => None,
        }
        .unwrap_or_else(|| crate::naming::value_name(&part.name));
        Snippet::new(format!("{form}.{field}"))
    }

    fn form_part(&self, cx: &EmitCtx, part: &FormPart, value: &str) -> PartSnippet {
        let item = geirs_plugin::client::part_item(part);
        let (kind, value) = match item {
            TypeRef::Primitive(Primitive::Binary) => (
                PartKind::File,
                runtime_snippet(format!("_model_runtime.to_upload({value})"), false),
            ),
            t if geirs_core::is_json_shaped(cx.ir, t) => (
                PartKind::Json,
                runtime_snippet(format!("_model_runtime.encode_json({value})"), true),
            ),
            _ => (
                PartKind::Text,
                runtime_snippet(format!("_model_runtime.to_text({value})"), false),
            ),
        };
        PartSnippet {
            kind,
            value,
            content_type: part.content_type.clone(),
        }
    }

    fn validate(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Option<Snippet> {
        if cx.common_options().validation != Validation::On {
            return None;
        }
        let rules =
            super::validate::rules(cx.ir, cx.naming(), ty, &geirs_core::Constraints::default());
        let code = match rules {
            Some(r) => format!("_model_runtime.validate({value}, {r})"),
            None => format!("_model_runtime.validate({value})"),
        };
        Some(runtime_snippet(code, true))
    }
}
