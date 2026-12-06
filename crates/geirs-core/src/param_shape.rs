//! The wire shape of a parameter type, shared by the feature scan, the
//! normalizer's checks and the plugins.

use crate::{Ir, Primitive, TypeKind, TypeRef};

/// How a parameter's value is serialized.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamShape<'a> {
    /// A scalar or an enum: its text form.
    Scalar,
    /// An array of items.
    Array(&'a TypeRef),
    /// A map or a struct: key/value pairs.
    Object,
    /// A union or any value: its JSON text.
    Json,
}

/// The shape of a parameter type: nullability and aliases are followed.
/// An alias chain longer than the number of types (a cycle) is JSON.
pub fn param_shape<'a>(ir: &'a Ir, ty: &'a TypeRef) -> ParamShape<'a> {
    param_shape_and_hops(ir, ty).0
}

/// [`param_shape`] and the number of aliases followed to reach it.
pub fn param_shape_and_hops<'a>(ir: &'a Ir, ty: &'a TypeRef) -> (ParamShape<'a>, usize) {
    let mut t = ty;
    let mut hops = 0;
    loop {
        let shape = match t {
            TypeRef::Primitive(Primitive::JsonValue) => ParamShape::Json,
            TypeRef::Primitive(_) => ParamShape::Scalar,
            TypeRef::Array { items } => ParamShape::Array(items),
            TypeRef::Map { .. } => ParamShape::Object,
            TypeRef::Nullable { inner } => {
                t = inner;
                continue;
            }
            TypeRef::Named { id } => match ir.types.get(id).map(|d| &d.kind) {
                Some(TypeKind::Alias(_)) if hops > ir.types.len() => ParamShape::Json,
                Some(TypeKind::Alias(a)) => {
                    hops += 1;
                    t = &a.target;
                    continue;
                }
                Some(TypeKind::Struct(_)) => ParamShape::Object,
                Some(TypeKind::Enum(_)) | None => ParamShape::Scalar,
                Some(
                    TypeKind::TaggedUnion(_) | TypeKind::UntaggedUnion(_) | TypeKind::Tuple(_),
                ) => ParamShape::Json,
            },
        };
        return (shape, hops);
    }
}
