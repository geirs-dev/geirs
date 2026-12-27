//! The Python model plan shared by `pydantic2` and `dataclasses`. It plans
//! class and field names, shared subclasses, and the members each tagged
//! variant holds. Each backend supplies its codec, validation and rendering.

use std::collections::{BTreeMap, BTreeSet};

use geirs_core::Ir;
use geirs_core::{
    Name, StructDef, TagStyle, TaggedUnionDef, TypeId, TypeKind, TypeOrigin, TypeRef, UnionVariant,
    VariantPayload,
};
use geirs_plugin::{EmitCtx, Naming};

use crate::naming;

/// The Python and wire names of a variant member.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Member {
    pub py: String,
    pub wire: String,
}

impl Member {
    pub fn renamed(&self) -> bool {
        self.py != self.wire
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TagMember {
    pub member: Member,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum VariantBody {
    Tag(TagMember),
    Subclass {
        tag: TagMember,
        base: TypeId,
    },
    Wrapper {
        tag: TagMember,
        field: String,
        inner: TypeId,
        /// The inner union's tag when it is internally tagged.
        inner_tag: Option<String>,
    },
    Content {
        tag: TagMember,
        content: Member,
        ty: TypeRef,
    },
    Keyed {
        member: Member,
        ty: TypeRef,
    },
    Unit,
}

/// The model class of a variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VariantClass {
    /// Emitted with the union.
    Own(String),
    /// A [`SharedVariant`], emitted next to its payload.
    Shared(String),
}

/// How one variant of a tagged union is represented.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VariantPlan {
    /// `None` for a [`VariantBody::Unit`]: a string literal, no class.
    pub class: Option<VariantClass>,
    pub body: VariantBody,
}

impl VariantPlan {
    /// The class that stands for the variant, wherever it is emitted.
    pub fn class_name(&self) -> Option<&String> {
        match self.class.as_ref()? {
            VariantClass::Own(name) | VariantClass::Shared(name) => Some(name),
        }
    }

    /// The class the union emits itself.
    pub fn own_class(&self) -> Option<&String> {
        match self.class.as_ref()? {
            VariantClass::Own(name) => Some(name),
            VariantClass::Shared(_) => None,
        }
    }
}

/// The tagged subclass of a struct payload that several internally tagged
/// unions use with the same tag and value. One class serves them all, so a
/// value read through one union can be sent through another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedVariant {
    pub class: String,
    pub tag: TagMember,
    pub unions: Vec<TypeId>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnionPlan {
    pub variants: Vec<VariantPlan>,
    /// Class for unknown tags (open unions).
    pub unknown: Option<String>,
    /// The tag field for internal and adjacent unions.
    pub tag: Option<Member>,
}

#[derive(Debug, Clone)]
pub(crate) struct Plan {
    names: BTreeMap<TypeId, String>,
    unions: BTreeMap<TypeId, UnionPlan>,
    /// Payload → the shared variant classes built on it.
    shared: BTreeMap<TypeId, Vec<SharedVariant>>,
}

/// What makes two internal variants the same class.
type VariantKey = (TypeId, TagMember);

impl Plan {
    pub fn new(cx: &EmitCtx, reserved: &[&str]) -> Self {
        Self::from_ir(
            cx.ir,
            cx.naming(),
            &|id| cx.type_override(id).is_some(),
            reserved,
        )
    }

    /// The plan for `ir`. `overridden` identifies types replaced by
    /// `[targets.types]`. `reserved` lists the backend's model methods.
    pub fn from_ir(
        ir: &Ir,
        naming: &dyn Naming,
        overridden: &dyn Fn(&TypeId) -> bool,
        reserved: &[&str],
    ) -> Self {
        let names: BTreeMap<TypeId, String> = ir
            .types
            .iter()
            .map(|(id, d)| (id.clone(), naming.type_name(&d.name)))
            .collect();
        let mut taken: BTreeSet<String> = names.values().cloned().collect();

        let mut tagged = Vec::new();
        let mut uses: BTreeMap<VariantKey, Vec<TypeId>> = BTreeMap::new();
        for (id, def) in &ir.types {
            if overridden(id) {
                continue;
            }
            let TypeKind::TaggedUnion(union) = &def.kind else {
                continue;
            };
            let (tag, content) = tag_names(ir, naming, union);
            let bodies: Vec<_> = union
                .variants
                .iter()
                .map(|v| variant_body(ir, naming, tag.as_ref(), content.as_ref(), v, reserved))
                .collect();
            for body in &bodies {
                if let VariantBody::Subclass { tag, base } = body {
                    uses.entry((base.clone(), tag.clone()))
                        .or_default()
                        .push(id.clone());
                }
            }
            tagged.push((id, union, tag, bodies));
        }

        let mut unions = BTreeMap::new();
        let mut shared: BTreeMap<TypeId, Vec<SharedVariant>> = BTreeMap::new();
        let mut shared_class: BTreeMap<VariantKey, String> = BTreeMap::new();
        for (id, union, tag, bodies) in tagged {
            let union_name = names.get(id).cloned().unwrap_or_default();
            let mut variants = Vec::new();
            for (v, body) in union.variants.iter().zip(bodies) {
                let key = match &body {
                    VariantBody::Subclass { tag, base } => Some((base.clone(), tag.clone())),
                    _ => None,
                };
                let class = match key.and_then(|key| {
                    let unions = uses.get(&key).filter(|unions| unions.len() > 1)?;
                    Some((key, unions))
                }) {
                    Some((key, unions)) => {
                        let class = shared_class.entry(key).or_insert_with_key(|(base, tag)| {
                            let class = alloc(&mut taken, &shared_base(ir, &names, base));
                            shared.entry(base.clone()).or_default().push(SharedVariant {
                                class: class.clone(),
                                tag: tag.clone(),
                                unions: unions.clone(),
                            });
                            class
                        });
                        Some(VariantClass::Shared(class.clone()))
                    }
                    None if matches!(body, VariantBody::Unit) => None,
                    None => {
                        let base = format!("{union_name}{}", naming::variant_part(&v.name));
                        Some(VariantClass::Own(alloc(&mut taken, &base)))
                    }
                };
                variants.push(VariantPlan { class, body });
            }
            let unknown = union
                .open
                .then(|| alloc(&mut taken, &format!("{union_name}Unknown")));
            unions.insert(
                id.clone(),
                UnionPlan {
                    variants,
                    unknown,
                    tag,
                },
            );
        }
        Self {
            names,
            unions,
            shared,
        }
    }

    pub fn name_of(&self, id: &TypeId) -> String {
        self.names
            .get(id)
            .cloned()
            .unwrap_or_else(|| naming::type_name(&Name::new(id.as_str())))
    }

    pub fn union(&self, id: &TypeId) -> Option<&UnionPlan> {
        self.unions.get(id)
    }

    /// The shared variant classes built on payload `id`.
    pub fn shared_variants(&self, id: &TypeId) -> &[SharedVariant] {
        self.shared.get(id).map_or(&[], Vec::as_slice)
    }

    /// The classes a module that refers to `id` may import from its module.
    pub fn names_with_variants(&self, id: &TypeId) -> Vec<String> {
        let mut out = vec![self.name_of(id)];
        out.extend(self.shared_variants(id).iter().map(|v| v.class.clone()));
        out
    }
}

fn variant_body(
    ir: &Ir,
    naming: &dyn Naming,
    tag: Option<&Member>,
    content: Option<&Member>,
    variant: &UnionVariant,
    reserved: &[&str],
) -> VariantBody {
    let payload = &variant.payload;
    let payload_type = || match payload {
        VariantPayload::Struct { id } | VariantPayload::Union { id } => {
            Some(TypeRef::Named { id: id.clone() })
        }
        VariantPayload::Value { ty } => Some(ty.clone()),
        VariantPayload::Unit => None,
    };
    let Some(tag) = tag else {
        return match payload_type() {
            Some(ty) => VariantBody::Keyed {
                member: Member {
                    py: free_name(naming.field_name(&variant.name), |n| reserved.contains(&n)),
                    wire: variant.tag_value.clone(),
                },
                ty,
            },
            None => VariantBody::Unit,
        };
    };
    let tag = TagMember {
        member: tag.clone(),
        value: variant.tag_value.clone(),
    };
    if let Some(content) = content {
        return match payload_type() {
            Some(ty) => VariantBody::Content {
                tag,
                content: content.clone(),
                ty,
            },
            None => VariantBody::Tag(tag),
        };
    }
    match payload {
        VariantPayload::Unit => VariantBody::Tag(tag),
        VariantPayload::Struct { id } => VariantBody::Subclass {
            tag,
            base: id.clone(),
        },
        VariantPayload::Union { id } => {
            let inner_tag = match ir.types.get(id).map(|d| &d.kind) {
                Some(TypeKind::TaggedUnion(TaggedUnionDef {
                    style: TagStyle::Internal { tag },
                    ..
                })) => Some(tag.clone()),
                _ => None,
            };
            // The wrapper avoids the outer Python name and the inner wire
            // name. Backend method reservations apply to external members.
            let field = free_name("value".to_owned(), |n| {
                n == tag.member.py || inner_tag.as_deref() == Some(n)
            });
            VariantBody::Wrapper {
                tag,
                field,
                inner: id.clone(),
                inner_tag,
            }
        }
        // Validation rejects internal value payloads (E-UNION-PAYLOAD); an
        // unvalidated IR gets no class rather than a panic.
        VariantPayload::Value { .. } => VariantBody::Unit,
    }
}

/// `name` with trailing `_`s until `taken` no longer holds it.
pub(crate) fn free_name(mut name: String, taken: impl Fn(&str) -> bool) -> String {
    while taken(&name) {
        name.push('_');
    }
    name
}

/// The name a shared variant class starts from: the component the payload
/// was copied from (its name ends in `Payload` while the component held the
/// plain one), else the payload's own name.
fn shared_base(ir: &Ir, names: &BTreeMap<TypeId, String>, payload: &TypeId) -> String {
    let own = names.get(payload).cloned().unwrap_or_default();
    match ir.types.get(payload) {
        Some(def)
            if def.origin == TypeOrigin::Derived
                && def.source.starts_with("#/components/schemas/")
                && def.name.words.len() > 1
                && def.name.words.last().is_some_and(|w| w == "payload") =>
        {
            own.strip_suffix("Payload")
                .map_or(own.clone(), str::to_owned)
        }
        _ => own,
    }
}

/// `base`, else `base` + `Variant`, else `base` + `Variant` + a number.
fn alloc(taken: &mut BTreeSet<String>, base: &str) -> String {
    let mut name = base.to_owned();
    if taken.contains(&name) {
        name = format!("{base}Variant");
    }
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("{base}Variant{n}");
        n += 1;
    }
    taken.insert(name.clone());
    name
}

/// Python names of the tag and content fields: no payload struct of the
/// union may have a field of that name.
fn tag_names(ir: &Ir, naming: &dyn Naming, u: &TaggedUnionDef) -> (Option<Member>, Option<Member>) {
    let (tag, content) = match &u.style {
        TagStyle::Internal { tag } => (Some(tag.as_str()), None),
        TagStyle::Adjacent { tag, content } => (Some(tag.as_str()), Some(content.as_str())),
        TagStyle::External => (None, None),
    };
    let mut taken: BTreeSet<String> = BTreeSet::new();
    for v in &u.variants {
        if let VariantPayload::Struct { id } = &v.payload
            && let Some(TypeKind::Struct(s)) = ir.types.get(id).map(|d| &d.kind)
        {
            taken.extend(s.fields.iter().map(|f| naming.field_name(&f.name)));
            taken.extend(s.fields.iter().map(|f| f.wire_name.clone()));
        }
    }
    let mut pick = |wire: &str| {
        let py = free_name(naming.field_name(&Name::for_value(wire)), |n| {
            taken.contains(n)
        });
        taken.insert(py.clone());
        Member {
            py,
            wire: wire.to_owned(),
        }
    };
    (tag.map(&mut pick), content.map(pick))
}

/// The Python names of a struct's fields: the language's names, with a
/// trailing `_` for a name that another field already took, that is another
/// field's wire name, or that is in `reserved` (the methods of the backend's
/// model classes). `pydantic`'s `populate_by_name` accepts a field's name as
/// well as its alias, so a name must not be another field's wire name
/// (`fooBar` and `foo_bar` both snake to `foo_bar`).
pub(crate) fn field_names(naming: &dyn Naming, s: &StructDef, reserved: &[&str]) -> Vec<String> {
    let wires: BTreeSet<&str> = s.fields.iter().map(|f| f.wire_name.as_str()).collect();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for f in &s.fields {
        let n = free_name(naming.field_name(&f.name), |n| {
            (n != f.wire_name && wires.contains(n)) || used.contains(n) || reserved.contains(&n)
        });
        used.insert(n.clone());
        out.push(n);
    }
    out
}

/// Lines indented by one level; blank lines stay empty.
pub(crate) fn indent(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("    {l}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

    use geirs_core::{TagStyle, TypeKind, VariantPayload};
    use geirs_testkit::generate::spec_ir;

    use super::{Plan, VariantBody, VariantClass, field_names};
    use crate::PythonNaming;
    use crate::dataclasses::plan::METHODS;

    /// The field names of the struct `S` in a spec of one schema.
    fn names(properties: &str, reserved: &[&str]) -> Vec<String> {
        let ir = spec_ir(&format!(
            "openapi: 3.1.0\ninfo: {{title: t, version: '1'}}\npaths: {{}}\ncomponents:\n  schemas:\n    S:\n      type: object\n      properties: {{{properties}}}\n"
        ));
        let TypeKind::Struct(s) = &ir.types["S"].kind else {
            panic!("S is not a struct");
        };
        field_names(&PythonNaming, s, reserved)
    }

    #[test]
    fn a_name_that_is_another_fields_wire_name_gets_an_underscore() {
        let both = "fooBar: {type: string}, foo_bar: {type: string}";
        // The normalizer names the second field `foo_bar_2`.
        assert_eq!(names(both, &[]), ["foo_bar_", "foo_bar_2"]);
        let reversed = "foo_bar: {type: string}, fooBar: {type: string}";
        assert_eq!(names(reversed, &[]), ["foo_bar", "foo_bar_2"]);
    }

    #[test]
    fn a_reserved_name_gets_an_underscore() {
        let props = "label: {type: string}, title: {type: string}";
        assert_eq!(names(props, &["label"]), ["label_", "title"]);
        assert_eq!(names(props, &[]), ["label", "title"]);
    }

    const NESTED: &str =
        include_str!("../../../fixtures/specs/tagged-union-nested-allof/openapi.yaml");
    const ADJACENT: &str =
        include_str!("../../../fixtures/specs/tagged-union-adjacent/openapi.yaml");
    const EXTERNAL: &str = r"
openapi: 3.1.0
info: {title: t, version: '1'}
paths: {}
components:
  schemas:
    Result:
      x-geirs-open: true
      oneOf:
        - type: object
          required: [to_json_value]
          properties: {to_json_value: {type: string}}
        - type: object
          required: [Unknown]
          properties: {Unknown: {type: string}}
        - type: string
          enum: [Empty]
";

    #[test]
    fn wrapper_avoids_the_outer_python_name_and_inner_wire_name() {
        for (outer, inner, expected) in [
            ("category", "type", "value"),
            ("Value", "type", "value_"),
            ("Value", "value_", "value__"),
        ] {
            let mut ir = spec_ir(NESTED);
            for (id, tag) in [("EditorOperation", outer), ("TextOperation", inner)] {
                let TypeKind::TaggedUnion(union) = &mut ir.types[id].kind else {
                    panic!("expected a tagged union");
                };
                union.style = TagStyle::Internal { tag: tag.into() };
            }
            // The wrapper name is independent of the backend's reserved names.
            let plan = Plan::from_ir(&ir, &PythonNaming, &|_| false, &["value"]);
            let VariantBody::Wrapper {
                field, inner_tag, ..
            } = &plan.union(&"EditorOperation".into()).unwrap().variants[0].body
            else {
                panic!("expected a nested union wrapper");
            };
            assert_eq!(field, expected);
            assert_eq!(inner_tag.as_deref(), Some(inner));
        }
    }

    #[test]
    fn only_a_backend_that_reserves_the_external_name_gets_an_underscore() {
        let ir = spec_ir(EXTERNAL);
        for (reserved, expected) in [(&[][..], "to_json_value"), (METHODS, "to_json_value_")] {
            let plan = Plan::from_ir(&ir, &PythonNaming, &|_| false, reserved);
            let VariantBody::Keyed { member, .. } =
                &plan.union(&"Result".into()).unwrap().variants[0].body
            else {
                panic!("expected an external member");
            };
            assert_eq!(member.py, expected);
            assert_eq!(member.wire, "to_json_value");
        }
    }

    #[test]
    fn adjacent_members_report_when_the_python_name_differs_from_the_wire_name() {
        for (tag_wire, content_wire, renamed) in [("t", "c", false), ("tagName", "bodyName", true)]
        {
            let mut ir = spec_ir(ADJACENT);
            let TypeKind::TaggedUnion(union) = &mut ir.types["Message"].kind else {
                panic!("expected a tagged union");
            };
            union.style = TagStyle::Adjacent {
                tag: tag_wire.into(),
                content: content_wire.into(),
            };
            let plan = Plan::from_ir(&ir, &PythonNaming, &|_| false, &[]);
            let VariantBody::Content { tag, content, .. } =
                &plan.union(&"Message".into()).unwrap().variants[0].body
            else {
                panic!("expected adjacent content");
            };
            assert_eq!(tag.member.renamed(), renamed);
            assert_eq!(content.renamed(), renamed);
        }
    }

    #[test]
    fn a_shared_subclass_uses_the_same_tag_as_a_local_subclass() {
        let mut ir = spec_ir(NESTED);
        let id = "EditorOperation".into();
        let other_id = "OtherOperation".into();
        let mut other = ir.types[&id].clone();
        other.name = geirs_core::Name::new("OtherOperation");
        ir.types.insert(other_id, other);
        let TypeKind::TaggedUnion(union) = &ir.types[&id].kind else {
            panic!("expected a tagged union");
        };
        assert!(matches!(union.style, TagStyle::Internal { .. }));
        let index = 2;
        let VariantPayload::Struct { id: payload } = &union.variants[index].payload else {
            panic!("expected a struct payload");
        };
        let local = Plan::from_ir(
            &ir,
            &PythonNaming,
            &|id| id.as_str() == "OtherOperation",
            &[],
        );
        let shared = Plan::from_ir(&ir, &PythonNaming, &|_| false, &[]);
        let local_variant = &local.union(&id).unwrap().variants[index];
        let shared_variant = &shared.union(&id).unwrap().variants[index];
        let VariantBody::Subclass { tag, .. } = &local_variant.body else {
            panic!("expected a tagged subclass");
        };
        assert!(matches!(local_variant.class, Some(VariantClass::Own(_))));
        assert!(matches!(
            shared_variant.class,
            Some(VariantClass::Shared(_))
        ));
        assert_eq!(shared_variant.body, local_variant.body);
        assert_eq!(&shared.shared_variants(payload)[0].tag, tag);
    }

    #[test]
    fn an_external_unit_is_a_literal_without_a_class() {
        let ir = spec_ir(EXTERNAL);
        let plan = Plan::from_ir(&ir, &PythonNaming, &|_| false, &[]);
        let unit = &plan.union(&"Result".into()).unwrap().variants[2];
        assert_eq!(unit.body, VariantBody::Unit);
        assert_eq!(unit.class, None);
    }

    #[test]
    fn an_unvalidated_internal_value_payload_plans_no_class() {
        let mut ir = spec_ir(NESTED);
        let TypeKind::TaggedUnion(union) = &mut ir.types["EditorOperation"].kind else {
            panic!("expected a tagged union");
        };
        assert!(matches!(union.style, TagStyle::Internal { .. }));
        union.variants[0].payload = VariantPayload::Value {
            ty: geirs_core::TypeRef::Primitive(geirs_core::Primitive::String { format: None }),
        };
        let plan = Plan::from_ir(&ir, &PythonNaming, &|_| false, &[]);
        let variant = &plan.union(&"EditorOperation".into()).unwrap().variants[0];
        assert_eq!(variant.body, VariantBody::Unit);
        assert_eq!(variant.class, None);
    }

    #[test]
    fn an_open_union_allocates_a_distinct_unknown_class() {
        let ir = spec_ir(EXTERNAL);
        let plan = Plan::from_ir(&ir, &PythonNaming, &|_| false, &[]);
        let union = plan.union(&"Result".into()).unwrap();
        assert_eq!(
            union.variants[1].class,
            Some(VariantClass::Own("ResultUnknown".into()))
        );
        assert_eq!(union.unknown.as_deref(), Some("ResultUnknownVariant"));
    }
}
