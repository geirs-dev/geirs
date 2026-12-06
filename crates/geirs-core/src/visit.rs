//! Read-only traversal helpers over the IR, shared by the normalizer and
//! the plugins.

use crate::{
    BodyKind, EventData, Ir, Operation, Primitive, ResponseKind, Slot, TaggedUnionDef, TypeEdge,
    TypeId, TypeKind, TypeRef, VariantPayload,
};

/// Calls `f` on `t` and every type reference nested in it, depth first.
/// `in_collection` is `true` below an array or a map.
pub fn walk_type_ref(t: &TypeRef, f: &mut impl FnMut(&TypeRef, bool)) {
    fn go(t: &TypeRef, in_collection: bool, f: &mut impl FnMut(&TypeRef, bool)) {
        f(t, in_collection);
        match t {
            TypeRef::Array { items } => go(items, true, f),
            TypeRef::Map { values } => go(values, true, f),
            TypeRef::Nullable { inner } => go(inner, in_collection, f),
            TypeRef::Named { .. } | TypeRef::Primitive(_) => {}
        }
    }
    go(t, false, f);
}

/// `true` when `t`, or a type reference nested in it, is raw binary data.
pub fn contains_binary(t: &TypeRef) -> bool {
    let mut found = false;
    walk_type_ref(t, &mut |r, _| {
        found |= matches!(r, TypeRef::Primitive(Primitive::Binary));
    });
    found
}

/// `true` when `t` is carried as a JSON structure on the wire (an array, a
/// map, `any`, or a named struct / union), `false` for scalars and enums.
/// Aliases are followed.
pub fn is_json_shaped(ir: &Ir, t: &TypeRef) -> bool {
    fn go(ir: &Ir, t: &TypeRef, depth: usize) -> bool {
        match t {
            TypeRef::Array { .. } | TypeRef::Map { .. } => true,
            TypeRef::Primitive(Primitive::JsonValue) => true,
            TypeRef::Primitive(_) => false,
            TypeRef::Nullable { inner } => go(ir, inner, depth),
            TypeRef::Named { id } => match ir.types.get(id).map(|d| &d.kind) {
                Some(TypeKind::Enum(_)) => false,
                Some(TypeKind::Alias(a)) if depth < 32 => go(ir, &a.target, depth + 1),
                _ => true,
            },
        }
    }
    go(ir, t, 0)
}

/// The [`TypeRef`]s held directly by a type definition, with the slot
/// holding each. Union payloads that are plain ids (`Struct`, `Union`) are
/// not `TypeRef`s; use [`edges_of_type`] for the full graph.
pub fn type_refs_of_type(kind: &TypeKind) -> Vec<(Slot, &TypeRef)> {
    let mut out = Vec::new();
    match kind {
        TypeKind::Struct(s) => {
            for f in &s.fields {
                out.push((
                    Slot::Field {
                        wire_name: f.wire_name.clone(),
                    },
                    &f.ty,
                ));
            }
            if let Some(a) = &s.additional {
                out.push((Slot::Additional, a));
            }
        }
        TypeKind::Enum(_) => {}
        TypeKind::TaggedUnion(u) => {
            for v in &u.variants {
                if let VariantPayload::Value { ty } = &v.payload {
                    out.push((
                        Slot::Variant {
                            tag_value: v.tag_value.clone(),
                        },
                        ty,
                    ));
                }
            }
        }
        TypeKind::UntaggedUnion(u) => {
            for (index, v) in u.variants.iter().enumerate() {
                out.push((Slot::UntaggedVariant { index }, &v.ty));
            }
        }
        TypeKind::Alias(a) => out.push((Slot::AliasTarget, &a.target)),
        TypeKind::Tuple(t) => {
            for (index, item) in t.items.iter().enumerate() {
                out.push((Slot::TupleItem { index }, &item.ty));
            }
        }
    }
    out
}

/// Every edge from a type definition to a named type.
pub fn edges_of_type(kind: &TypeKind) -> Vec<TypeEdge> {
    let mut out = Vec::new();
    for (slot, t) in type_refs_of_type(kind) {
        walk_type_ref(t, &mut |r, in_collection| {
            if let TypeRef::Named { id } = r {
                out.push(TypeEdge {
                    slot: slot.clone(),
                    target: id.clone(),
                    through_collection: in_collection,
                });
            }
        });
    }
    if let TypeKind::TaggedUnion(TaggedUnionDef { variants, .. }) = kind {
        for v in variants {
            if let VariantPayload::Struct { id } | VariantPayload::Union { id } = &v.payload {
                out.push(TypeEdge {
                    slot: Slot::Variant {
                        tag_value: v.tag_value.clone(),
                    },
                    target: id.clone(),
                    through_collection: false,
                });
            }
        }
    }
    out
}

/// Every type reference used by an operation (parameters, body, responses,
/// response headers).
pub fn type_refs_of_operation(op: &Operation) -> Vec<&TypeRef> {
    let mut out = Vec::new();
    for p in &op.params {
        out.push(&p.ty);
    }
    if let Some(body) = &op.body {
        for c in &body.contents {
            match &c.kind {
                BodyKind::Json { ty, .. } => out.push(ty),
                BodyKind::Multipart { parts, .. } => out.extend(parts.iter().map(|p| &p.ty)),
                BodyKind::FormUrlEncoded { parts, .. } => {
                    out.extend(parts.iter().map(|p| &p.ty));
                }
                BodyKind::Binary | BodyKind::Text => {}
            }
        }
    }
    for r in &op.responses {
        for c in &r.contents {
            match &c.kind {
                ResponseKind::Json { ty, .. } => out.push(ty),
                ResponseKind::EventStream {
                    data: EventData::Json { ty, .. },
                    ..
                } => out.push(ty),
                ResponseKind::JsonLines { item, .. } => out.push(item),
                _ => {}
            }
        }
        out.extend(r.headers.iter().map(|h| &h.ty));
    }
    out
}

/// Named types an operation references directly (including multipart/form
/// schema ids).
pub fn ids_of_operation(op: &Operation) -> Vec<TypeId> {
    let mut out = Vec::new();
    for t in type_refs_of_operation(op) {
        walk_type_ref(t, &mut |r, _| {
            if let TypeRef::Named { id } = r {
                out.push(id.clone());
            }
        });
    }
    if let Some(body) = &op.body {
        for c in &body.contents {
            if let BodyKind::Multipart { id: Some(id), .. }
            | BodyKind::FormUrlEncoded { id: Some(id), .. } = &c.kind
            {
                out.push(id.clone());
            }
        }
    }
    out
}
