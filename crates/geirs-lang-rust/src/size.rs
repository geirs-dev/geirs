//! A rough size estimate of generated types, to box large enum variants.
//!
//! `clippy::large_enum_variant` fires when the largest variant is 200+
//! bytes bigger than the second largest. Payloads estimated at
//! [`BOX_THRESHOLD`] bytes or more are boxed, so every unboxed variant is
//! well under the limit even when the estimate is off by a factor of ~1.5.

use std::collections::HashMap;

use geirs_core::{Ir, Primitive, StringFormat, TypeId, TypeKind, TypeRef, VariantPayload};

/// Payloads at least this big (estimated) are boxed.
pub const BOX_THRESHOLD: usize = 128;

/// Memoized size estimates for one IR.
#[derive(Debug, Default)]
pub struct Sizes {
    memo: HashMap<TypeId, usize>,
}

impl Sizes {
    pub fn of_ref(&mut self, ir: &Ir, ty: &TypeRef) -> usize {
        match ty {
            TypeRef::Primitive(p) => match p {
                Primitive::Integer { bits, .. } => usize::from(*bits / 8),
                Primitive::Float { bits } => usize::from(*bits / 8),
                Primitive::Bool => 1,
                Primitive::Binary => 24,
                Primitive::JsonValue => 32,
                Primitive::String { format } => match format {
                    Some(StringFormat::DateTime) => 16,
                    Some(StringFormat::Date) => 4,
                    Some(StringFormat::Uuid) => 16,
                    _ => 24,
                },
            },
            TypeRef::Array { .. } => 24,
            TypeRef::Map { .. } => 56,
            TypeRef::Nullable { inner } => self.of_ref(ir, inner) + 8,
            TypeRef::Named { id } => self.of_type(ir, id),
        }
    }

    pub fn of_type(&mut self, ir: &Ir, id: &TypeId) -> usize {
        if let Some(s) = self.memo.get(id) {
            return *s;
        }
        // Cycle guard: a recursive edge is boxed (pointer-sized).
        self.memo.insert(id.clone(), 8);
        let size = match ir.types.get(id).map(|d| &d.kind) {
            None => 8,
            Some(TypeKind::Struct(s)) => {
                let mut total = 0;
                for f in &s.fields {
                    total += self.of_ref(ir, &f.ty) + if f.nullable { 8 } else { 0 };
                    if f.presence == geirs_core::Presence::Optional {
                        total += 8;
                    }
                }
                if s.additional.is_some() {
                    total += 56;
                }
                total
            }
            Some(TypeKind::Enum(_)) => 32,
            Some(TypeKind::Tuple(t)) => {
                let tys: Vec<TypeRef> = t.items.iter().map(|i| i.ty.clone()).collect();
                tys.iter().map(|t| self.of_ref(ir, t)).sum()
            }
            Some(TypeKind::Alias(a)) => self.of_ref(ir, &a.target.clone()),
            Some(TypeKind::UntaggedUnion(u)) => {
                let tys: Vec<TypeRef> = u.variants.iter().map(|v| v.ty.clone()).collect();
                8 + tys.iter().map(|t| self.of_ref(ir, t)).max().unwrap_or(0)
            }
            Some(TypeKind::TaggedUnion(u)) => {
                let payloads: Vec<VariantPayload> =
                    u.variants.iter().map(|v| v.payload.clone()).collect();
                let mut max = 32; // the open `Unknown(Value)` variant
                for p in payloads {
                    let s = match p {
                        VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                            self.of_type(ir, &id)
                        }
                        VariantPayload::Value { ty } => self.of_ref(ir, &ty),
                        VariantPayload::Unit => 0,
                    };
                    // Large payloads are boxed by the backend.
                    max = max.max(if s >= BOX_THRESHOLD { 8 } else { s });
                }
                8 + max
            }
        };
        self.memo.insert(id.clone(), size);
        size
    }
}
