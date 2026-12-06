//! `TypeRef` → Go type.
//!
//! | IR | Go |
//! |---|---|
//! | `integer` 8/16/32/64, signed | `int8`, `int16`, `int32`, `int64` |
//! | `integer` unsigned | `uint8`, `uint16`, `uint32`, `uint64` |
//! | `number` 32 / 64 | `float32` / `float64` |
//! | `boolean` | `bool` |
//! | `string` (+ `uri`, `email`, `byte`, `decimal`, `time`, `duration`, other formats) | `string` (`byte` stays base64 text) |
//! | `string:date-time` | `time.Time` (keeps the offset: `+02:00` re-encodes as `+02:00`, UTC as `Z`) |
//! | `string:date` | `Date` (`model_runtime.go`; `"2006-01-02"` on the wire) |
//! | `string:uuid` | `string` / `uuid.UUID` from `github.com/google/uuid` (option `uuid`) |
//! | `bytes` | `[]byte` (base64 in JSON; `FileUpload` in form-only types, chosen by the backend) |
//! | `any` | `jsontext.Value` |
//! | `array` | `[]T`; `[]uint16` for `uint8` items, because `[]uint8` is `[]byte` (base64 in JSON) |
//! | `map` | `map[string]T` |
//! | `nullable` (nested) | `*T` |
//! | `named` | the type's name (models live in the package itself) |

use geirs_core::{Primitive, StringFormat, TypeKind, TypeRef};
use geirs_plugin::{Code, EmitCtx, TypeExpr, TypeMapper};

use crate::options::{GoOptions, UuidLib};

/// Import path of the optional UUID library.
pub const GOOGLE_UUID: &str = "github.com/google/uuid";

/// `ty` behind its aliases; `None` when a `[targets.types]` override
/// replaces one of them.
pub(crate) fn resolve<'a>(cx: &'a EmitCtx, ty: &'a TypeRef) -> Option<&'a TypeRef> {
    let mut ty = ty;
    loop {
        if cx.is_overridden(ty) {
            return None;
        }
        match ty {
            TypeRef::Named { id } => match cx.ir.types.get(id).map(|d| &d.kind) {
                Some(TypeKind::Alias(a)) => ty = &a.target,
                _ => return Some(ty),
            },
            _ => return Some(ty),
        }
    }
}

pub(crate) fn is_uint8(cx: &EmitCtx, ty: &TypeRef) -> bool {
    matches!(
        resolve(cx, ty),
        Some(TypeRef::Primitive(Primitive::Integer {
            bits: 8,
            signed: false
        }))
    )
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GoTypes;

impl GoTypes {
    pub fn primitive(options: &GoOptions, p: &Primitive) -> TypeExpr {
        let plain = |s: &str| TypeExpr::new(s);
        match p {
            Primitive::Integer { bits, signed } => plain(match (bits, signed) {
                (8, true) => "int8",
                (16, true) => "int16",
                (32, true) => "int32",
                (8, false) => "uint8",
                (16, false) => "uint16",
                (32, false) => "uint32",
                (_, false) => "uint64",
                _ => "int64",
            }),
            Primitive::Float { bits: 32 } => plain("float32"),
            Primitive::Float { .. } => plain("float64"),
            Primitive::Bool => plain("bool"),
            Primitive::Binary => plain("[]byte"),
            Primitive::JsonValue => TypeExpr {
                code: "jsontext.Value".into(),
                imports: vec!["encoding/json/jsontext".to_owned()],
            },
            Primitive::String { format } => match (format, options.uuid) {
                (Some(StringFormat::DateTime), _) => TypeExpr {
                    code: "time.Time".into(),
                    imports: vec!["time".to_owned()],
                },
                (Some(StringFormat::Date), _) => TypeExpr::new(Code::generated("Date")),
                (Some(StringFormat::Uuid), UuidLib::Google) => TypeExpr {
                    code: "uuid.UUID".into(),
                    imports: vec![GOOGLE_UUID.to_owned()],
                },
                _ => plain("string"),
            },
        }
    }
}

impl TypeMapper for GoTypes {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr {
        let options: GoOptions = cx.options().unwrap_or_default();
        match ty {
            TypeRef::Primitive(p) => Self::primitive(&options, p),
            TypeRef::Named { id } => {
                let name = match cx.ir.types.get(id) {
                    Some(def) => cx.naming().type_name(&def.name),
                    None => cx.naming().type_name(&geirs_core::Name::new(id.as_str())),
                };
                TypeExpr::new(Code::model(id, name))
            }
            TypeRef::Array { items } if is_uint8(cx, items) => TypeExpr::new("[]uint16"),
            TypeRef::Array { items } => cx.type_expr(items).wrapped("[]", ""),
            TypeRef::Map { values } => cx.type_expr(values).wrapped("map[string]", ""),
            TypeRef::Nullable { inner } => cx.type_expr(inner).wrapped("*", ""),
        }
    }
}
