//! The JSON object keys a type needs and keeps, which decide the variant an
//! untagged union decodes (`docs/ir.md` §7).

use std::collections::BTreeSet;

use indexmap::IndexSet;

use crate::{
    Ir, Presence, Primitive, StructDef, TagStyle, TaggedUnionDef, TypeId, TypeKind, TypeRef,
    UnionVariant, UntaggedUnionDef, VariantPayload,
};

/// The top-level keys of a JSON object that a type keeps when it decodes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KnownKeys {
    /// Every key: a map, any JSON value, or a struct with `additional`.
    All,
    /// Only these wire names, in declaration order.
    Only(IndexSet<String>),
}

/// One form of JSON object that a type decodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectShape {
    /// The object has this shape only when all of these keys are present.
    pub required: IndexSet<String>,
    pub known: KnownKeys,
}

/// The keys a shape names. The wire keys ([`WireKeys`]) describe JSON
/// objects; a backend that checks decoded values (TypeScript schemas) names
/// the keys those values have. Each method gives `(required, known)`, with
/// `known` `None` when every key is kept.
pub trait ShapeKeys {
    /// The keys of a struct.
    fn object(&self, ir: &Ir, s: &StructDef) -> (Vec<String>, Option<Vec<String>>);
    /// The key that holds the tag of an internally tagged union.
    fn internal_tag(&self, tag: &str) -> String;
    /// The keys of a variant whose keys are all at the top: every variant
    /// of `u` except an internal one with a payload.
    fn variant(&self, u: &TaggedUnionDef, v: &UnionVariant) -> (Vec<String>, Vec<String>);
    /// The keys of the unknown case of an open union.
    fn open(&self, u: &TaggedUnionDef) -> (Vec<String>, Option<Vec<String>>);
}

/// The keys of the JSON object on the wire.
#[derive(Debug, Clone, Copy, Default)]
pub struct WireKeys;

impl ShapeKeys for WireKeys {
    fn object(&self, ir: &Ir, s: &StructDef) -> (Vec<String>, Option<Vec<String>>) {
        let required = needed_keys(ir, s).map(str::to_owned).collect();
        let known = s
            .additional
            .is_none()
            .then(|| s.fields.iter().map(|f| f.wire_name.clone()).collect());
        (required, known)
    }

    fn internal_tag(&self, tag: &str) -> String {
        tag.to_owned()
    }

    fn variant(&self, u: &TaggedUnionDef, v: &UnionVariant) -> (Vec<String>, Vec<String>) {
        let keys = match (&u.style, &v.payload) {
            (TagStyle::Internal { tag }, _)
            | (TagStyle::Adjacent { tag, .. }, VariantPayload::Unit) => {
                vec![tag.clone()]
            }
            (TagStyle::Adjacent { tag, content }, _) => vec![tag.clone(), content.clone()],
            (TagStyle::External, _) => vec![v.tag_value.clone()],
        };
        (keys.clone(), keys)
    }

    fn open(&self, u: &TaggedUnionDef) -> (Vec<String>, Option<Vec<String>>) {
        match &u.style {
            TagStyle::Internal { tag } | TagStyle::Adjacent { tag, .. } => {
                (vec![tag.clone()], None)
            }
            TagStyle::External => (Vec::new(), None),
        }
    }
}

/// The [`ObjectShape`]s of `ty`, in declaration order; none for a type that is
/// never an object. Aliases and nullable wrappers are followed, and each
/// variant of a union has its own shapes.
pub fn object_shapes(ir: &Ir, ty: &TypeRef) -> Vec<ObjectShape> {
    object_shapes_with(ir, ty, &|_| false)
}

/// The [`object_shapes`] of `ty` when a target replaces some types with its
/// own (`[targets.types]`). A type that `replaced` names decodes as code the
/// generator does not see, so it knows every key and needs none.
pub fn object_shapes_with(
    ir: &Ir,
    ty: &TypeRef,
    replaced: &dyn Fn(&TypeRef) -> bool,
) -> Vec<ObjectShape> {
    object_shapes_in(ir, ty, replaced, &WireKeys)
}

/// The [`object_shapes_with`] of `ty`, with the keys that `keys` names.
pub fn object_shapes_in(
    ir: &Ir,
    ty: &TypeRef,
    replaced: &dyn Fn(&TypeRef) -> bool,
    keys: &dyn ShapeKeys,
) -> Vec<ObjectShape> {
    let mut walk = Walk {
        ir,
        replaced,
        keys,
        seen: BTreeSet::new(),
        shapes: Vec::new(),
    };
    walk.ty(ty, &Tags::new());
    walk.shapes
}

/// The [`object_shapes_with`] of each variant of an untagged union, in order.
/// `None` when at most one variant can be an object: the keys cannot decide
/// then, and a decoder keeps the first variant that fits.
///
/// A plugin calls `EmitCtx::untagged_plan`, which passes the target's
/// replaced types, so every language scores a replaced variant alike.
pub fn variant_shapes(
    ir: &Ir,
    union: &UntaggedUnionDef,
    replaced: &dyn Fn(&TypeRef) -> bool,
) -> Option<Vec<Vec<ObjectShape>>> {
    let shapes: Vec<_> = union
        .variants
        .iter()
        .map(|v| object_shapes_with(ir, &v.ty, replaced))
        .collect();
    (shapes.iter().filter(|s| !s.is_empty()).count() > 1).then_some(shapes)
}

/// The struct `ty` stands for, through aliases and nullable wrappers.
pub fn struct_behind<'a>(ir: &'a Ir, ty: &'a TypeRef) -> Option<(&'a TypeId, &'a StructDef)> {
    let mut seen = Vec::new();
    let mut ty = ty;
    loop {
        match ty {
            TypeRef::Nullable { inner } => ty = inner,
            TypeRef::Named { id } if !seen.contains(&id) => {
                seen.push(id);
                match &ir.types.get(id)?.kind {
                    TypeKind::Struct(s) => return Some((id, s)),
                    TypeKind::Alias(a) => ty = &a.target,
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
}

/// The keys of `s` that a JSON object must have to decode as it. Encoders
/// write a fixed field, but decoders do not need it. Many decoders read a
/// missing nullable key as `null`.
pub fn needed_keys<'a>(ir: &'a Ir, s: &'a StructDef) -> impl Iterator<Item = &'a str> {
    s.fields
        .iter()
        .filter(|f| {
            f.presence == Presence::Required
                && f.fixed.is_none()
                && !f.nullable
                && !aliases_nullable(ir, &f.ty)
        })
        .map(|f| f.wire_name.as_str())
}

fn aliases_nullable(ir: &Ir, ty: &TypeRef) -> bool {
    let mut seen = Vec::new();
    let mut ty = ty;
    loop {
        match ty {
            TypeRef::Nullable { .. } => return true,
            TypeRef::Named { id } if !seen.contains(&id) => {
                seen.push(id);
                match ir.types.get(id).map(|d| &d.kind) {
                    Some(TypeKind::Alias(a)) => ty = &a.target,
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
}

/// The tags of the internally tagged unions around a type, as `keys` names
/// them.
type Tags = BTreeSet<String>;

/// Collects shapes. Each type is visited once per set of outer tags, so shared
/// and recursive unions stay cheap unless many tag names nest.
struct Walk<'a> {
    ir: &'a Ir,
    replaced: &'a dyn Fn(&TypeRef) -> bool,
    keys: &'a dyn ShapeKeys,
    seen: BTreeSet<(&'a TypeId, Tags)>,
    shapes: Vec<ObjectShape>,
}

impl<'a> Walk<'a> {
    fn ty(&mut self, ty: &'a TypeRef, tags: &Tags) {
        if (self.replaced)(ty) {
            self.add(tags, Vec::new(), None);
            return;
        }
        match ty {
            TypeRef::Map { .. } | TypeRef::Primitive(Primitive::JsonValue) => {
                self.add(tags, Vec::new(), None);
            }
            TypeRef::Array { .. } | TypeRef::Primitive(_) => {}
            TypeRef::Nullable { inner } => self.ty(inner, tags),
            TypeRef::Named { id } => self.named(id, tags),
        }
    }

    fn named(&mut self, id: &'a TypeId, tags: &Tags) {
        if !self.seen.insert((id, tags.clone())) {
            return;
        }
        let ir = self.ir;
        match ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Struct(s)) => {
                let (required, known) = self.keys.object(ir, s);
                self.add(tags, required, known);
            }
            Some(TypeKind::Alias(a)) => self.ty(&a.target, tags),
            Some(TypeKind::UntaggedUnion(u)) => {
                for v in &u.variants {
                    self.ty(&v.ty, tags);
                }
            }
            Some(TypeKind::TaggedUnion(u)) => self.tagged(u, tags),
            Some(TypeKind::Enum(_) | TypeKind::Tuple(_)) | None => {}
        }
    }

    fn tagged(&mut self, u: &'a TaggedUnionDef, tags: &Tags) {
        for v in &u.variants {
            match (&u.style, &v.payload) {
                (
                    TagStyle::Internal { tag },
                    VariantPayload::Struct { id } | VariantPayload::Union { id },
                ) => {
                    let mut tags = tags.clone();
                    tags.insert(self.keys.internal_tag(tag));
                    let payload = TypeRef::Named { id: id.clone() };
                    if (self.replaced)(&payload) {
                        self.add(&tags, Vec::new(), None);
                    } else {
                        self.named(id, &tags);
                    }
                }
                _ => {
                    let (required, known) = self.keys.variant(u, v);
                    self.add(tags, required, Some(known));
                }
            }
        }
        if u.open {
            let (required, known) = self.keys.open(u);
            self.add(tags, required, known);
        }
    }

    /// Adds a shape with `tags` in front of its keys; `known` is `None` when
    /// it knows every key.
    fn add(&mut self, tags: &Tags, required: Vec<String>, known: Option<Vec<String>>) {
        let with_tags =
            |keys: Vec<String>| -> IndexSet<String> { tags.iter().cloned().chain(keys).collect() };
        let shape = ObjectShape {
            required: with_tags(required),
            known: known.map_or(KnownKeys::All, |keys| KnownKeys::Only(with_tags(keys))),
        };
        if !self.shapes.contains(&shape) {
            self.shapes.push(shape);
        }
    }
}
