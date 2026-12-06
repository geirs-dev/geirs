//! Pass 3: `allOf`.
//!
//! - **Single-member wrapper** (`allOf: [$ref]`, possibly next to
//!   annotations or `nullable`): replaced by the member. utoipa emits this to
//!   attach a description or nullability to a reference.
//! - **Union variant** `allOf: [$ref → union, {tag}]` inside a `oneOf`: handled
//!   by pass 4 (a nested-union variant); this module only provides the
//!   [`Composite`] view it reads.
//! - **Union plus properties** `allOf: [$ref → internally tagged union,
//!   {props}]` anywhere else: *distributed*, giving a union with the same tag
//!   whose variants carry the union variant's fields plus `props`
//!   (`I-ALLOF-DISTRIBUTED`).
//! - **Anything else**: flattened into one struct. Members are followed
//!   through `$ref`s and nested `allOf`s; properties keep member order;
//!   `required` is the union. A property defined twice must be the same
//!   schema (ignoring annotations), or a plain `string` narrowed by an
//!   `enum`/`const`; otherwise `E-ALLOF-CONFLICT`. Annotations merge, `false`
//!   members are `E-SCHEMA-FALSE` and non-object members are
//!   `E-ALLOF-NON-OBJECT` (ADR `normalize-allof-merge`).
//! - **Polymorphic subtype** (a component whose top-level `allOf` names a
//!   component with a `discriminator` and no `oneOf`/`anyOf`): flattened into
//!   a struct even when it is the only member, so it never aliases the
//!   union its base becomes (see [`crate::unions::inherited`]).

use std::collections::HashSet;

use geirs_core::diag::codes;
use geirs_core::{
    Field, StructDef, TagStyle, TaggedUnionDef, TypeKind, TypeOrigin, TypeRef, UnionVariant,
    VariantPayload,
};
use geirs_openapi::{AdditionalProperties, Document, Schema, SchemaType, pointer};
use indexmap::IndexMap;
use serde_json::Value;

use crate::context::Ctx;
use crate::hoist::join;
use crate::lower::{self, Shape};
use crate::nullable::{fold, merge_wrapper};
use crate::resolve;

/// Object-level keywords gathered from one or more schemas.
#[derive(Debug, Clone, Default)]
pub(crate) struct ObjectParts {
    pub pointer: String,
    /// Property schemas (each keeps its own pointer), in order.
    pub props: IndexMap<String, Schema>,
    pub required: Vec<String>,
    pub additional: Option<AdditionalProperties>,
}

impl ObjectParts {
    pub fn from_schema(s: &Schema) -> Self {
        Self {
            pointer: s.pointer.clone(),
            props: s.properties.clone(),
            required: s.required.clone(),
            additional: s.additional_properties.clone(),
        }
    }

    pub fn is_required(&self, name: &str) -> bool {
        self.required.iter().any(|r| r == name)
    }
}

/// A property defined differently by two members.
#[derive(Debug, Clone)]
pub(crate) struct Conflict {
    pub prop: String,
    pub first: String,
    pub second: String,
}

/// Everything an `allOf` (or a single schema) contributes, members followed
/// through `$ref`s.
#[derive(Debug, Clone, Default)]
pub(crate) struct Composite {
    /// Every object property from every member.
    pub all: ObjectParts,
    /// Only the properties written inline (not behind a `$ref`).
    pub inline: ObjectParts,
    /// Top-level `$ref`s (not nested behind another `$ref`) to object
    /// schemas, as `(canonical pointer, component name)`.
    pub struct_refs: Vec<(String, Option<String>)>,
    /// Union members (`oneOf`/`anyOf` with several non-null members),
    /// resolved.
    pub unions: Vec<Schema>,
    /// Pointers of members that are not objects.
    pub non_objects: Vec<String>,
    /// Pointers of `false` members, which match no value.
    pub never: Vec<String>,
    pub conflicts: Vec<Conflict>,
    /// A member said `nullable` (e.g. `allOf: [$ref, {nullable: true}]`).
    pub nullable: bool,
}

/// A `discriminator` without `oneOf`/`anyOf`: the base of an `allOf`
/// hierarchy, turned into a union of its subtypes by pass 4.
/// `x-geirs-inherit: false` opts out: the schema stays a plain struct.
pub(crate) fn is_polymorphic_base(s: &Schema) -> bool {
    s.discriminator.is_some()
        && s.one_of.is_none()
        && s.any_of.is_none()
        && s.extension_bool("x-geirs-inherit") != Some(false)
}

/// "Component `child` extends component `parent`", from a top-level `allOf`
/// member (or, in 3.1, from `$ref` with sibling keywords).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubtypeEdge {
    /// Component name of the parent.
    pub parent: String,
    /// Pointer of the `allOf` member (or of the schema, for `$ref`
    /// siblings) that names the parent.
    pub pointer: String,
}

/// Every subtype edge of the document: child component name → its parents,
/// in `components/schemas` order and then member order. A component that is
/// a pure `$ref` alias of another is not a subtype of it.
pub(crate) fn subtype_edges(doc: &Document) -> IndexMap<String, Vec<SubtypeEdge>> {
    let component_of = |reference: &str| -> Option<String> {
        let target = doc.resolve_schema_ref(reference).ok()?;
        let name = Document::component_name(&target)?;
        doc.components.schemas.contains_key(&name).then_some(name)
    };
    let mut out: IndexMap<String, Vec<SubtypeEdge>> = IndexMap::new();
    for (child, schema) in &doc.components.schemas {
        let mut edges = Vec::new();
        if let Some(reference) = &schema.reference
            && schema.has_structure_besides_ref()
            && let Some(parent) = component_of(reference)
        {
            edges.push(SubtypeEdge {
                parent,
                pointer: pointer::child(&schema.pointer, "$ref"),
            });
        }
        for m in schema.all_of.iter().flatten() {
            if let Some(reference) = &m.reference
                && let Some(parent) = component_of(reference)
            {
                edges.push(SubtypeEdge {
                    parent,
                    pointer: m.pointer.clone(),
                });
            }
        }
        if !edges.is_empty() {
            out.insert(child.clone(), edges);
        }
    }
    out
}

/// Builds the composite view of `s`.
pub(crate) fn composite(ctx: &mut Ctx<'_>, s: &Schema) -> Composite {
    let mut out = Composite {
        all: ObjectParts {
            pointer: s.pointer.clone(),
            ..ObjectParts::default()
        },
        inline: ObjectParts {
            pointer: s.pointer.clone(),
            ..ObjectParts::default()
        },
        ..Composite::default()
    };
    let mut seen = HashSet::new();
    collect(ctx, s, false, &mut out, &mut seen);
    out
}

fn collect(
    ctx: &mut Ctx<'_>,
    s: &Schema,
    behind_ref: bool,
    out: &mut Composite,
    seen: &mut HashSet<String>,
) {
    let folded = fold(ctx, s);
    out.nullable |= folded.nullable && !behind_ref;
    let s = unwrap_single(ctx, folded.schema);
    crate::keywords::report(ctx, &s);
    let s = if s.pattern_properties.is_empty() && s.unevaluated_properties.is_none() {
        s
    } else {
        crate::keywords::open_keywords(ctx, &s)
    };
    if s.boolean == Some(false) {
        out.never.push(s.pointer.clone());
        return;
    }
    if s.boolean == Some(true) || (s.is_empty() && s.reference.is_none()) {
        return;
    }
    if let Some(r) = s.reference.as_ref().and(resolve::resolve(ctx, &s)) {
        if !seen.insert(r.pointer.clone()) {
            return;
        }
        let folded_target = fold(ctx, &r.schema).schema;
        let target = unwrap_single(ctx, folded_target);
        let is_union = is_union(&target);
        if !behind_ref && !is_union && looks_like_object_or_ref(&target) {
            out.struct_refs
                .push((r.pointer.clone(), r.component.clone()));
        }
        collect(ctx, &r.schema, true, out, seen);
        seen.remove(&r.pointer);
    }
    if let Some(members) = &s.all_of {
        for m in members {
            collect(ctx, m, behind_ref, out, seen);
        }
    }
    if is_union(&s) {
        out.unions.push(s.clone());
    }
    let is_object = s.types.is_empty() || s.types == [SchemaType::Object];
    if !is_object {
        out.non_objects.push(s.pointer.clone());
        return;
    }
    if s.enum_values.is_some()
        || s.const_value.is_some()
        || s.items.is_some()
        || s.prefix_items.is_some()
    {
        out.non_objects.push(s.pointer.clone());
        return;
    }
    for (name, ps) in &s.properties {
        add_prop(ctx, &mut out.all, name, ps, &mut out.conflicts);
        if !behind_ref {
            let mut ignore = Vec::new();
            add_prop(ctx, &mut out.inline, name, ps, &mut ignore);
        }
    }
    for r in &s.required {
        if !out.all.required.contains(r) {
            out.all.required.push(r.clone());
        }
        if !behind_ref && !out.inline.required.contains(r) {
            out.inline.required.push(r.clone());
        }
    }
    if let Some(ap) = &s.additional_properties {
        match (&out.all.additional, ap) {
            (None, _) | (Some(AdditionalProperties::Bool(true)), _) => {
                out.all.additional = Some(ap.clone())
            }
            (Some(AdditionalProperties::Bool(false)), _) | (_, AdditionalProperties::Bool(_)) => {}
            (Some(AdditionalProperties::Schema(a)), AdditionalProperties::Schema(b)) => {
                if !same_schema(ctx, a, b) {
                    out.conflicts.push(Conflict {
                        prop: "additionalProperties".to_owned(),
                        first: a.pointer.clone(),
                        second: b.pointer.clone(),
                    });
                }
            }
        }
        if !behind_ref {
            out.inline.additional = Some(ap.clone());
        }
    }
}

/// A `oneOf`/`anyOf` with a single member and nothing else is that member.
pub(crate) fn unwrap_single(ctx: &mut Ctx<'_>, mut s: Schema) -> Schema {
    loop {
        let only = [&s.one_of, &s.any_of]
            .into_iter()
            .flatten()
            .find(|m| m.len() == 1)
            .map(|m| m[0].clone());
        let Some(member) = only else { return s };
        let alone = s.reference.is_none()
            && s.types.is_empty()
            && s.properties.is_empty()
            && s.all_of.is_none()
            && (s.one_of.is_none() || s.any_of.is_none());
        if !alone {
            return s;
        }
        s = fold(ctx, &merge_wrapper(&s, member)).schema;
    }
}

pub(crate) fn is_union(s: &Schema) -> bool {
    s.one_of.as_ref().is_some_and(|m| m.len() > 1) || s.any_of.as_ref().is_some_and(|m| m.len() > 1)
}

fn looks_like_object_or_ref(s: &Schema) -> bool {
    resolve::is_pure_ref(s) || looks_like_object(s)
}

fn looks_like_object(s: &Schema) -> bool {
    s.types == [SchemaType::Object]
        || (s.types.is_empty()
            && (!s.properties.is_empty() || s.all_of.is_some() || s.has_open_keywords()))
}

fn add_prop(
    ctx: &mut Ctx<'_>,
    parts: &mut ObjectParts,
    name: &str,
    schema: &Schema,
    conflicts: &mut Vec<Conflict>,
) {
    match parts.props.get(name) {
        None => {
            parts.props.insert(name.to_owned(), schema.clone());
        }
        Some(existing) => {
            if (existing.read_only && schema.write_only)
                || (existing.write_only && schema.read_only)
            {
                conflicts.push(Conflict {
                    prop: name.to_owned(),
                    first: existing.pointer.clone(),
                    second: schema.pointer.clone(),
                });
            }
            if same_schema(ctx, existing, schema) {
                let merged = merge_annotations(existing, existing, schema);
                parts.props.insert(name.to_owned(), merged);
            } else if is_plain_string(existing) && is_string_const(schema) {
                let merged = merge_annotations(schema, existing, schema);
                parts.props.insert(name.to_owned(), merged);
            } else if is_plain_string(schema) && is_string_const(existing) {
                let merged = merge_annotations(existing, existing, schema);
                parts.props.insert(name.to_owned(), merged);
            } else {
                conflicts.push(Conflict {
                    prop: name.to_owned(),
                    first: existing.pointer.clone(),
                    second: schema.pointer.clone(),
                });
                // The later definition wins (it is the more specific one in
                // the usual base-then-extension order).
                parts.props.insert(name.to_owned(), schema.clone());
            }
        }
    }
}

/// `structure` with the annotations of two definitions of one property:
/// flags are OR-ed, the later description, title and default win, examples
/// are concatenated and extensions merge per key.
fn merge_annotations(structure: &Schema, earlier: &Schema, later: &Schema) -> Schema {
    let mut out = structure.clone();
    out.title = later.title.clone().or_else(|| earlier.title.clone());
    out.description = later
        .description
        .clone()
        .or_else(|| earlier.description.clone());
    out.default = later.default.clone().or_else(|| earlier.default.clone());
    out.deprecated = earlier.deprecated || later.deprecated;
    out.read_only = earlier.read_only || later.read_only;
    out.write_only = earlier.write_only || later.write_only;
    out.examples = earlier
        .examples
        .iter()
        .chain(&later.examples)
        .cloned()
        .collect();
    out.extensions = earlier.extensions.clone();
    for (k, v) in &later.extensions {
        out.extensions.insert(k.clone(), v.clone());
    }
    out
}

fn is_plain_string(s: &Schema) -> bool {
    s.types == [SchemaType::String]
        && s.enum_values.is_none()
        && s.const_value.is_none()
        && s.reference.is_none()
}

fn is_string_const(s: &Schema) -> bool {
    match (&s.enum_values, &s.const_value) {
        (Some(v), _) => !v.is_empty() && v.iter().all(Value::is_string),
        (None, Some(c)) => c.is_string(),
        _ => false,
    }
}

/// Two schemas are the same if their raw JSON matches once annotations are
/// removed.
pub(crate) fn same_schema(ctx: &Ctx<'_>, a: &Schema, b: &Schema) -> bool {
    if a.pointer == b.pointer {
        return true;
    }
    match (ctx.doc.raw_at(&a.pointer), ctx.doc.raw_at(&b.pointer)) {
        (Some(x), Some(y)) => strip(x) == strip(y),
        _ => false,
    }
}

fn strip(v: &Value) -> Value {
    const ANNOTATIONS: &[&str] = &[
        "description",
        "title",
        "example",
        "examples",
        "deprecated",
        "readOnly",
        "writeOnly",
        "default",
        "externalDocs",
    ];
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(k, _)| !ANNOTATIONS.contains(&k.as_str()) && !k.starts_with("x-"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Lowers a schema with `allOf` (pass 3).
pub(crate) fn lower_all_of(ctx: &mut Ctx<'_>, s: &Schema, name_words: &[String]) -> (Shape, bool) {
    let members = s.all_of.clone().unwrap_or_default();
    for m in &members {
        crate::keywords::report(ctx, m);
    }
    let own_structure = !s.properties.is_empty()
        || s.has_open_keywords()
        || !s.required.is_empty()
        || s.one_of.is_some()
        || s.any_of.is_some()
        || s.reference.is_some()
        || !s.types.iter().all(|t| *t == SchemaType::Object);
    let structural: Vec<&Schema> = members.iter().filter(|m| !annotation_only(m)).collect();
    if structural.len() == 1 && !own_structure && !ctx.hierarchy.extends_base(&s.pointer) {
        // Single-member wrapper: the member, with the wrapper's annotations.
        let extra_nullable = members.iter().any(|m| annotation_only(m) && m.nullable);
        let member = merge_wrapper(s, structural[0].clone());
        let folded = fold(ctx, &member);
        if folded.null_only {
            return (Shape::Ref(TypeRef::json_value()), true);
        }
        let (shape, nullable) = lower::lower_core(ctx, &folded.schema, name_words);
        return (shape, nullable || folded.nullable || extra_nullable);
    }
    let comp = composite(ctx, s);
    for p in &comp.non_objects {
        ctx.diags.emit(
            codes::E_ALLOF_NON_OBJECT,
            p,
            "`allOf` members must be object schemas to be merged",
        );
    }
    for p in &comp.never {
        ctx.diags.emit(
            codes::E_SCHEMA_FALSE,
            p,
            "the `false` schema matches no value",
        );
    }
    if !comp.non_objects.is_empty() || !comp.never.is_empty() {
        return (Shape::Ref(TypeRef::json_value()), comp.nullable);
    }
    report_conflicts(ctx, &comp.conflicts, None);
    let shape = match comp.unions.len() {
        0 => Shape::Def(TypeKind::Struct(lower::lower_struct(
            ctx, &comp.all, name_words, None,
        ))),
        1 => distribute(ctx, s, &comp, name_words),
        _ => {
            ctx.diags.emit(
                codes::E_ALLOF_UNION,
                &s.pointer,
                "an `allOf` with more than one union member cannot be expressed",
            );
            Shape::Ref(TypeRef::json_value())
        }
    };
    (shape, comp.nullable)
}

fn annotation_only(s: &Schema) -> bool {
    s.reference.is_none()
        && s.types.is_empty()
        && s.properties.is_empty()
        && s.required.is_empty()
        && !s.has_open_keywords()
        && s.items.is_none()
        && s.prefix_items.is_none()
        && s.all_of.is_none()
        && s.one_of.is_none()
        && s.any_of.is_none()
        && s.enum_values.is_none()
        && s.const_value.is_none()
        && s.boolean != Some(false)
}

pub(crate) fn report_conflicts(ctx: &mut Ctx<'_>, conflicts: &[Conflict], except: Option<&str>) {
    for c in conflicts {
        if Some(c.prop.as_str()) == except {
            continue;
        }
        ctx.diags.emit_hint(
            codes::E_ALLOF_CONFLICT,
            &c.second,
            format!(
                "property `{}` is also defined at {} with a different schema",
                c.prop, c.first
            ),
            "make both definitions identical, or narrow a plain string with an enum",
        );
    }
}

/// `allOf: [union, {props}]` → a union whose variants gain `props`.
fn distribute(ctx: &mut Ctx<'_>, s: &Schema, comp: &Composite, name_words: &[String]) -> Shape {
    let union_schema = comp.unions[0].clone();
    let union_words = join(name_words, &["base".to_owned()]);
    let union_ty = lower::lower_use(ctx, &union_schema, &union_words).ty;
    let kind = match &union_ty {
        TypeRef::Named { id } => ctx.kind_of(id),
        _ => None,
    };
    let Some(TypeKind::TaggedUnion(TaggedUnionDef {
        style: style @ TagStyle::Internal { .. },
        variants,
        open,
    })) = kind
    else {
        ctx.diags.emit_hint(
            codes::E_ALLOF_UNION,
            &s.pointer,
            "`allOf` combines a union with other members, but the union is not internally tagged",
            "only internally tagged unions can be extended with extra properties",
        );
        return Shape::Ref(TypeRef::json_value());
    };
    let TagStyle::Internal { tag } = &style else {
        return Shape::Ref(TypeRef::json_value());
    };
    let extras = lower::lower_struct(ctx, &comp.all, name_words, Some(tag.as_str())).fields;
    if comp.all.props.contains_key(tag) {
        ctx.diags.emit(
            codes::E_ALLOF_UNION,
            &s.pointer,
            format!("`allOf` redefines the union tag `{tag}`"),
        );
    }
    ctx.diags.emit(
        codes::I_ALLOF_DISTRIBUTED,
        &s.pointer,
        format!(
            "`allOf` of a union and {} extra propert{}: each variant gets the extra properties",
            extras.len(),
            if extras.len() == 1 { "y" } else { "ies" }
        ),
    );
    let mut out = Vec::new();
    for v in variants {
        let base_fields: Vec<Field> = match &v.payload {
            VariantPayload::Unit => Vec::new(),
            VariantPayload::Struct { id } => match ctx.kind_of(id) {
                Some(TypeKind::Struct(st)) => st.fields,
                _ => Vec::new(),
            },
            VariantPayload::Union { .. } | VariantPayload::Value { .. } => {
                ctx.diags.emit(
                    codes::E_ALLOF_UNION,
                    &s.pointer,
                    format!(
                        "variant `{}` has a payload that cannot be extended with properties",
                        v.tag_value
                    ),
                );
                continue;
            }
        };
        let payload = if base_fields.is_empty() && extras.is_empty() {
            VariantPayload::Unit
        } else {
            let mut fields = base_fields;
            for e in &extras {
                if let Some(existing) = fields.iter().find(|f| f.wire_name == e.wire_name) {
                    if existing.ty != e.ty {
                        ctx.diags.emit(
                            codes::E_ALLOF_CONFLICT,
                            &e.source,
                            format!(
                                "property `{}` is also defined by variant `{}` with a different type",
                                e.wire_name, v.tag_value
                            ),
                        );
                    }
                    continue;
                }
                fields.push(e.clone());
            }
            let id = ctx.add_variant_payload(
                &join(name_words, &v.name.words),
                &s.pointer,
                v.doc.clone(),
                false,
                TypeOrigin::Derived,
                TypeKind::Struct(StructDef {
                    fields,
                    additional: None,
                }),
            );
            VariantPayload::Struct { id }
        };
        out.push(UnionVariant { payload, ..v });
    }
    Shape::Def(TypeKind::TaggedUnion(TaggedUnionDef {
        style,
        variants: out,
        open,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use geirs_openapi::load_bytes;

    fn run(schemas: &str, name: &str) -> (Shape, Vec<String>) {
        let spec = format!(
            r#"{{"openapi":"3.1.0","info":{{"title":"t","version":"1"}},"paths":{{}},"components":{{"schemas":{schemas}}}}}"#
        );
        let doc = load_bytes(spec.as_bytes(), None).document.unwrap();
        let mut ctx = Ctx::new(&doc);
        let s = doc.components.schemas[name].clone();
        let (shape, _) = lower_all_of(&mut ctx, &s, &["x".to_owned()]);
        (shape, ctx.diags.iter().map(|d| d.code.clone()).collect())
    }

    #[test]
    fn single_ref_wrapper_is_the_ref() {
        let (shape, diags) = run(
            r##"{"A":{"type":"object","properties":{"a":{"type":"string"}}},
                "W":{"allOf":[{"$ref":"#/components/schemas/A"}],"description":"d"}}"##,
            "W",
        );
        assert!(diags.is_empty());
        assert!(matches!(shape, Shape::Ref(TypeRef::Named { id }) if id.0 == "A"));
    }

    #[test]
    fn flattens_members_in_order() {
        let (shape, diags) = run(
            r##"{"A":{"type":"object","required":["a"],"properties":{"a":{"type":"string"}}},
                "B":{"allOf":[{"$ref":"#/components/schemas/A"},{"type":"object","required":["b"],"properties":{"b":{"type":"integer"}}}]}}"##,
            "B",
        );
        assert!(diags.is_empty(), "{diags:?}");
        let Shape::Def(TypeKind::Struct(s)) = shape else {
            panic!()
        };
        let names: Vec<_> = s.fields.iter().map(|f| f.wire_name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        assert!(
            s.fields
                .iter()
                .all(|f| f.presence == geirs_core::Presence::Required)
        );
    }

    #[test]
    fn conflicts_are_errors_but_narrowing_is_not() {
        let (_, diags) = run(
            r##"{"B":{"allOf":[{"properties":{"a":{"type":"string"}}},{"properties":{"a":{"type":"integer"}}}]}}"##,
            "B",
        );
        assert_eq!(diags, ["E-ALLOF-CONFLICT"]);
        let (_, diags) = run(
            r##"{"B":{"allOf":[{"properties":{"a":{"type":"string"}}},{"properties":{"a":{"type":"string","enum":["x"]}}}]}}"##,
            "B",
        );
        assert!(diags.is_empty());
    }

    #[test]
    fn non_object_members_are_errors() {
        let (_, diags) = run(
            r##"{"B":{"allOf":[{"type":"string"},{"properties":{"a":{}}}]}}"##,
            "B",
        );
        assert_eq!(diags, ["E-ALLOF-NON-OBJECT"]);
    }

    #[test]
    fn redeclared_property_merges_annotations() {
        let (shape, diags) = run(
            r##"{"A":{"type":"object","properties":{"id":{"type":"string","description":"old"}}},
                "B":{"allOf":[{"$ref":"#/components/schemas/A"},{"properties":{"id":{"type":"string","readOnly":true,"description":"new"}}}]}}"##,
            "B",
        );
        assert!(diags.is_empty(), "{diags:?}");
        let Shape::Def(TypeKind::Struct(s)) = shape else {
            panic!()
        };
        assert!(s.fields[0].read_only);
        assert_eq!(s.fields[0].doc.description.as_deref(), Some("new"));
    }

    #[test]
    fn read_only_and_write_only_members_conflict() {
        let (_, diags) = run(
            r##"{"B":{"allOf":[{"properties":{"a":{"type":"string","readOnly":true}}},{"properties":{"a":{"type":"string","writeOnly":true}}}]}}"##,
            "B",
        );
        assert_eq!(diags, ["E-ALLOF-CONFLICT"]);
    }

    #[test]
    fn false_member_is_an_error() {
        let (shape, diags) = run(
            r##"{"B":{"allOf":[{"properties":{"a":{"type":"string"}}},false]}}"##,
            "B",
        );
        assert_eq!(diags, ["E-SCHEMA-FALSE"]);
        assert!(matches!(shape, Shape::Ref(_)));
    }

    #[test]
    fn required_next_to_ref_flattens() {
        let spec = r##"{"openapi":"3.1.0","info":{"title":"t","version":"1"},"paths":{},"components":{"schemas":{
            "A":{"type":"object","properties":{"id":{"type":"string"}}},
            "B":{"$ref":"#/components/schemas/A","required":["id"]}}}}"##;
        let doc = load_bytes(spec.as_bytes(), None).document.unwrap();
        let mut ctx = Ctx::new(&doc);
        let s = doc.components.schemas["B"].clone();
        let (shape, _) = lower::lower_core(&mut ctx, &s, &["b".to_owned()]);
        let Shape::Def(TypeKind::Struct(st)) = shape else {
            panic!()
        };
        assert_eq!(st.fields[0].presence, geirs_core::Presence::Required);
    }
}
