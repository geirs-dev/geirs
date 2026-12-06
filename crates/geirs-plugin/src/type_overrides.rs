//! `[targets.types]`: replace the target type of a format, a named type or
//! one spec location.
//!
//! Keys (checked in this order when mapping a type):
//!
//! | Key | Matches |
//! |---|---|
//! | `#/components/schemas/Foo/properties/bar` (a JSON pointer) | the field or parameter whose `source` is that pointer (its value type; presence wrapping still applies) |
//! | `Foo` (a `TypeId`) | every `Named { id: "Foo" }`; the model backend does **not** emit `Foo` |
//! | `string:date-time`, `integer:int64`, `integer:uint32`, `number:float`, `number:double` | primitives with that type and format |
//! | `string`, `integer`, `number`, `boolean`, `any`, `bytes` | primitives of that type with no more specific match |
//!
//! A key that matches nothing in the IR is `E-TYPE-OVERRIDE-UNKNOWN`.

use geirs_config::TypeOverride;
use geirs_core::diag::codes;
use geirs_core::{
    Diagnostics, Ir, Primitive, TypeId, TypeKind, TypeRef, type_refs_of_operation,
    type_refs_of_type, walk_type_ref,
};
use indexmap::IndexMap;

use crate::TypeExpr;

/// The parsed `[targets.types]` table of one target.
#[derive(Debug, Clone, Default)]
pub struct TypeOverrides {
    by_pointer: IndexMap<String, TypeOverride>,
    by_type: IndexMap<String, TypeOverride>,
    by_primitive: IndexMap<String, TypeOverride>,
}

/// The override keys a primitive answers to, most specific first.
pub(crate) fn primitive_keys(p: &Primitive) -> Vec<String> {
    match p {
        Primitive::String { format } => {
            let mut v = Vec::new();
            if let Some(f) = format {
                v.push(format!("string:{}", f.as_str()));
            }
            v.push("string".into());
            v
        }
        Primitive::Integer { bits, signed } => vec![
            format!("integer:{}int{bits}", if *signed { "" } else { "u" }),
            "integer".into(),
        ],
        Primitive::Float { bits } => vec![
            format!("number:{}", if *bits == 32 { "float" } else { "double" }),
            "number".into(),
        ],
        Primitive::Bool => vec!["boolean".into()],
        Primitive::Binary => vec!["bytes".into()],
        Primitive::JsonValue => vec!["any".into()],
    }
}

impl TypeOverrides {
    /// Parses and checks the table against the IR. Unknown keys raise
    /// `E-TYPE-OVERRIDE-UNKNOWN`.
    pub fn new(table: &IndexMap<String, TypeOverride>, ir: &Ir, diags: &mut Diagnostics) -> Self {
        let mut me = Self::default();
        let primitives = used_primitive_keys(ir);
        for (key, value) in table {
            let found = if key.starts_with("#/") {
                me.by_pointer.insert(key.clone(), value.clone());
                pointer_exists(ir, key)
            } else if ir.types.contains_key(key.as_str()) {
                me.by_type.insert(key.clone(), value.clone());
                true
            } else {
                me.by_primitive.insert(key.clone(), value.clone());
                primitives.iter().any(|k| k == key)
            };
            if !found {
                diags.push(
                    geirs_core::Diagnostic::new(
                        codes::E_TYPE_OVERRIDE_UNKNOWN,
                        None,
                        format!("`[targets.types]` key `{key}` matches nothing in the IR"),
                    )
                    .with_hint(
                        "keys are a type id (`Foo`), `<type>[:<format>]` (`string:date-time`) or a JSON pointer to a field or parameter",
                    ),
                );
            }
        }
        me
    }

    /// The override replacing the named type `id`, if any.
    pub fn for_type(&self, id: &TypeId) -> Option<&TypeOverride> {
        self.by_type.get(id.as_str())
    }

    /// The override for one spec location (field/param/part `source`).
    pub fn for_pointer(&self, pointer: &str) -> Option<&TypeOverride> {
        self.by_pointer.get(pointer)
    }

    /// The override for a type reference itself (named or primitive).
    pub fn for_type_ref(&self, ty: &TypeRef) -> Option<&TypeOverride> {
        match ty {
            TypeRef::Named { id } => self.for_type(id),
            TypeRef::Primitive(p) => primitive_keys(p)
                .iter()
                .find_map(|k| self.by_primitive.get(k)),
            _ => None,
        }
    }

    pub fn to_expr(o: &TypeOverride) -> TypeExpr {
        TypeExpr {
            code: o.ty.clone().into(),
            imports: o.import.to_vec(),
        }
    }
}

fn pointer_exists(ir: &Ir, p: &str) -> bool {
    ir.types.values().any(|d| match &d.kind {
        TypeKind::Struct(s) => s.fields.iter().any(|f| f.source == p),
        _ => false,
    }) || ir
        .operations
        .iter()
        .any(|o| o.params.iter().any(|x| x.source == p))
}

fn used_primitive_keys(ir: &Ir) -> Vec<String> {
    let mut keys = Vec::new();
    let mut visit = |t: &TypeRef| {
        walk_type_ref(t, &mut |r, _| {
            if let TypeRef::Primitive(p) = r {
                for k in primitive_keys(p) {
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                }
            }
        });
    };
    for d in ir.types.values() {
        for (_, t) in type_refs_of_type(&d.kind) {
            visit(t);
        }
    }
    for o in &ir.operations {
        for t in type_refs_of_operation(o) {
            visit(t);
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use geirs_core::StringFormat;

    #[test]
    fn primitive_key_order() {
        assert_eq!(
            primitive_keys(&Primitive::String {
                format: Some(StringFormat::DateTime)
            }),
            ["string:date-time", "string"]
        );
        assert_eq!(
            primitive_keys(&Primitive::Integer {
                bits: 32,
                signed: false
            }),
            ["integer:uint32", "integer"]
        );
    }
}
