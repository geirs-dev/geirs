//! Pass 4: union classification.
//!
//! A `oneOf`/`anyOf` that still has several members after nullability
//! folding is classified; the first rule that matches wins:
//!
//! 1. **Explicit discriminator** (`discriminator.propertyName`): internally
//!    tagged. Tag values come from `mapping`, else from the variant's
//!    single-value `enum`/`const` for the property, else from the component
//!    name of a `$ref` variant.
//! 2. **Inferred internal**: every variant is an object (inline, `$ref`, or
//!    `allOf`), and some property is required in every variant with a
//!    single-value string `enum`/`const`, the values all distinct. The first
//!    such property (in the first variant's order) is the tag. A variant
//!    written `allOf: [$ref → union, {tag}]` gets a nested-union payload.
//!    *Adjacent refinement:* if every variant has only the tag plus one
//!    property with a shared name `c`, and at least one `c` is not an object,
//!    the union is adjacently tagged `{tag, content: c}` instead (internal
//!    tagging cannot carry a non-object payload).
//! 3. **External**: every variant is an object with exactly one required
//!    property and nothing else (or a bare single-string `enum`, a unit
//!    variant), and the property names differ: `{"Variant": payload}`.
//! 4. **Enum**: every variant is a single string constant.
//! 5. **Untagged** otherwise, with `W-UNION-UNTAGGED`.
//!
//! Unions are closed (`open: false`) unless the schema says
//! `x-geirs-open: true` (ADR `ir-closed-enums-and-unions`).
//!
//! A component with a `discriminator` and *no* `oneOf`/`anyOf` is the base of
//! an `allOf` hierarchy ([`inherited`]): it becomes the same kind of union
//! (internally tagged, flat variants), whose members are the components that
//! extend it with `allOf`, found transitively, plus the targets of its
//! `mapping`. The base itself is a member only when its `mapping` names it,
//! or when it extends another polymorphic base. Tag values follow the
//! explicit rule (mapping, then single-value `enum`/`const`, then component
//! name), with the mappings of the other polymorphic bases of the hierarchy
//! that use the same property filling in what the base's own mapping lacks.
//! The subtypes stay ordinary flattened structs.

use geirs_core::diag::codes;
use geirs_core::{
    Doc, EnumDef, EnumRepr, EnumValue, EnumVariant, Name, Primitive, TagStyle, TaggedUnionDef,
    TypeKind, TypeOrigin, TypeRef, UnionVariant, UntaggedUnionDef, UntaggedVariant, VariantPayload,
};
use geirs_openapi::{Document, Schema, SchemaType, pointer};
use indexmap::IndexMap;
use serde_json::Value;
use std::collections::HashMap;

use crate::allof::{self, Composite};
use crate::context::Ctx;
use crate::hierarchy::mapping_target;
use crate::hoist::{ScopeNames, join, words};
use crate::lower::{self, Shape, Use, doc_of};
use crate::nullable::{fold, merge_wrapper};
use crate::report::UnionClass;
use crate::resolve;

#[derive(Debug, Clone)]
enum ViewKind {
    /// An object variant (inline, `$ref`, or `allOf` of objects).
    Object {
        comp: Box<Composite>,
        via_all_of: bool,
    },
    /// `allOf: [$ref → union, {tag}]` or a `$ref` to a union.
    Union {
        target: Box<Schema>,
        comp: Box<Composite>,
    },
    /// A component that is itself a polymorphic base, as a member of
    /// another (or its own) inherited union: its payload is a copy of its
    /// fields, never the union it also defines.
    Inherited {
        comp: Box<Composite>,
    },
    /// A bare single string constant.
    Const(String),
    Other,
}

#[derive(Debug, Clone)]
struct View {
    member: Schema,
    kind: ViewKind,
}

impl View {
    fn comp(&self) -> Option<&Composite> {
        match &self.kind {
            ViewKind::Object { comp, .. }
            | ViewKind::Union { comp, .. }
            | ViewKind::Inherited { comp } => Some(comp),
            _ => None,
        }
    }

    /// Required properties with a single string value, inline definitions
    /// first.
    fn consts(&self, ctx: &mut Ctx<'_>) -> IndexMap<String, String> {
        let mut out = IndexMap::new();
        let Some(comp) = self.comp() else {
            return out;
        };
        let comp = comp.clone();
        for parts in [&comp.inline, &comp.all] {
            for (name, ps) in &parts.props {
                if out.contains_key(name) {
                    continue;
                }
                if !(comp.all.is_required(name) || comp.inline.is_required(name)) {
                    continue;
                }
                if let Some(v) = const_of(ctx, ps) {
                    out.insert(name.clone(), v);
                }
            }
        }
        out
    }
}

/// The single string value a schema allows, following `$ref`s.
fn const_of(ctx: &mut Ctx<'_>, s: &Schema) -> Option<String> {
    let s = fold(ctx, s).schema;
    if let Some(Value::String(c)) = &s.const_value {
        return Some(c.clone());
    }
    if let Some(values) = &s.enum_values
        && let [Value::String(v)] = values.as_slice()
    {
        return Some(v.clone());
    }
    if resolve::is_pure_ref(&s) {
        let target = resolve::deref_chain(ctx, &s)?;
        return const_of(ctx, &target);
    }
    None
}

fn view(ctx: &mut Ctx<'_>, m: &Schema) -> View {
    let ms = fold(ctx, m).schema;
    let member = m.clone();
    let is_string_like = ms.types.is_empty() || ms.types == [SchemaType::String];
    if ms.properties.is_empty() && ms.reference.is_none() && ms.all_of.is_none() && is_string_like {
        let single = match (&ms.enum_values, &ms.const_value) {
            (Some(v), _) => match v.as_slice() {
                [Value::String(s)] => Some(s.clone()),
                _ => None,
            },
            (None, Some(Value::String(s))) => Some(s.clone()),
            _ => None,
        };
        if let Some(s) = single {
            return View {
                member,
                kind: ViewKind::Const(s),
            };
        }
    }
    let objectish = ms.reference.is_some()
        || ms.all_of.is_some()
        || !ms.properties.is_empty()
        || ms.types == [SchemaType::Object];
    if !objectish {
        return View {
            member,
            kind: ViewKind::Other,
        };
    }
    let comp = allof::composite(ctx, &ms);
    if !comp.non_objects.is_empty() || !comp.never.is_empty() || comp.unions.len() > 1 {
        return View {
            member,
            kind: ViewKind::Other,
        };
    }
    let kind = if let Some(target) = comp.unions.first() {
        ViewKind::Union {
            target: Box::new(target.clone()),
            comp: Box::new(comp),
        }
    } else {
        ViewKind::Object {
            comp: Box::new(comp),
            via_all_of: ms.all_of.is_some(),
        }
    };
    View { member, kind }
}

/// Classifies a union schema (pass 4) and builds its definition.
pub(crate) fn classify(ctx: &mut Ctx<'_>, core: &Schema, name_words: &[String]) -> (Shape, bool) {
    let members = core
        .one_of
        .clone()
        .or_else(|| core.any_of.clone())
        .unwrap_or_default();
    for m in &members {
        crate::keywords::report_untyped_member(ctx, m);
    }
    if members.len() == 1 {
        let member = merge_wrapper(core, members[0].clone());
        let folded = fold(ctx, &member);
        let (shape, n) = lower::lower_core(ctx, &folded.schema, name_words);
        return (shape, n || folded.nullable);
    }
    let open = core.extension_bool("x-geirs-open").unwrap_or(false);
    let views: Vec<View> = members.iter().map(|m| view(ctx, m)).collect();

    if let Some(d) = &core.discriminator {
        let tag = d.property_name.clone();
        let via_all_of = views.iter().any(|v| {
            matches!(
                v.kind,
                ViewKind::Union { .. }
                    | ViewKind::Object {
                        via_all_of: true,
                        ..
                    }
            )
        });
        let class = if via_all_of {
            UnionClass::InternalAllOf { tag: tag.clone() }
        } else {
            UnionClass::InternalExplicit { tag: tag.clone() }
        };
        record(ctx, core, class);
        let values = explicit_values(ctx, core, &views, &tag);
        return (
            internal(ctx, core, &views, &tag, values, name_words, open),
            false,
        );
    }

    let all_objects = views
        .iter()
        .all(|v| matches!(v.kind, ViewKind::Object { .. } | ViewKind::Union { .. }));
    if all_objects && let Some(tag) = infer_tag(ctx, &views) {
        if let Some(content) = adjacent_content(ctx, &views, &tag) {
            record(
                ctx,
                core,
                UnionClass::Adjacent {
                    tag: tag.clone(),
                    content: content.clone(),
                },
            );
            return (
                adjacent(ctx, core, &views, &tag, &content, name_words, open),
                false,
            );
        }
        let via_all_of = views.iter().any(|v| {
            matches!(
                v.kind,
                ViewKind::Union { .. }
                    | ViewKind::Object {
                        via_all_of: true,
                        ..
                    }
            )
        });
        let class = if via_all_of {
            UnionClass::InternalAllOf { tag: tag.clone() }
        } else {
            UnionClass::InternalInferred { tag: tag.clone() }
        };
        record(ctx, core, class);
        let mut values = Vec::new();
        for v in &views {
            let consts = v.consts(ctx);
            values.push(vec![consts.get(&tag).cloned().unwrap_or_default()]);
        }
        return (
            internal(ctx, core, &views, &tag, values, name_words, open),
            false,
        );
    }

    if is_external(&views) {
        record(ctx, core, UnionClass::External);
        return (external(ctx, core, &views, name_words, open), false);
    }

    if views.iter().all(|v| matches!(v.kind, ViewKind::Const(_))) {
        record(ctx, core, UnionClass::Enum);
        let mut variants = Vec::new();
        let mut scope = ScopeNames::default();
        for v in &views {
            let ViewKind::Const(value) = &v.kind else {
                continue;
            };
            let name = scope.unique(
                Name::for_value(value.as_str()),
                &v.member.pointer,
                "enum variant",
                &mut ctx.diags,
            );
            variants.push(EnumVariant {
                value: EnumValue::String(value.clone()),
                name,
                doc: doc_of(&fold(ctx, &v.member).schema),
            });
        }
        return (
            Shape::Def(TypeKind::Enum(EnumDef {
                repr: EnumRepr::String,
                variants,
                open,
            })),
            false,
        );
    }

    record(ctx, core, UnionClass::Untagged);
    ctx.diags.emit_hint(
        codes::W_UNION_UNTAGGED,
        &core.pointer,
        "no tag could be inferred for this union; it is emitted as an untagged union",
        "add a `discriminator`, or give every variant a required property with a distinct single-value `enum`",
    );
    let mut variants = Vec::new();
    let mut scope = ScopeNames::default();
    for (i, m) in members.iter().enumerate() {
        let hint = join(name_words, &["variant".to_owned(), (i + 1).to_string()]);
        let u = lower::lower_use(ctx, m, &hint);
        let base = match &u.ty {
            TypeRef::Named { id } => Name::from_words(id.0.clone(), lower::type_words(ctx, id)),
            TypeRef::Array { .. } => Name::new("array"),
            TypeRef::Map { .. } => Name::new("map"),
            TypeRef::Nullable { .. } => Name::new("value"),
            TypeRef::Primitive(p) => Name::new(primitive_word(p)),
        };
        let name = scope.unique(base, &m.pointer, "variant", &mut ctx.diags);
        variants.push(UntaggedVariant {
            name,
            ty: u.nested(),
        });
    }
    (
        Shape::Def(TypeKind::UntaggedUnion(UntaggedUnionDef { variants })),
        false,
    )
}

/// Components that extend a `discriminator` + `oneOf`/`anyOf` component with
/// `allOf` are not part of its union unless listed.
pub(crate) fn warn_unlisted_children(ctx: &mut Ctx<'_>, core: &Schema) {
    if core.discriminator.is_none() {
        return;
    }
    let members = core
        .one_of
        .as_deref()
        .or(core.any_of.as_deref())
        .unwrap_or_default();
    let Some(name) = Document::component_name(&core.pointer) else {
        return;
    };
    let listed: Vec<String> = members
        .iter()
        .filter_map(|m| m.reference.as_deref())
        .filter_map(|r| pointer::parse_ref(r).ok())
        .filter_map(|p| Document::component_name(&p))
        .collect();
    let missing: Vec<String> = ctx
        .hierarchy
        .descendants(&name)
        .into_iter()
        .filter(|c| !listed.contains(c))
        .collect();
    if missing.is_empty() {
        return;
    }
    let keyword = if core.one_of.is_some() {
        "oneOf"
    } else {
        "anyOf"
    };
    let many = missing.len() > 1;
    ctx.diags.emit_hint(
        codes::W_UNION_SUBTYPE_UNLISTED,
        &core.pointer,
        format!(
            "{} extend{} `{name}` with `allOf` but {} not listed in its `{keyword}`; {} left out of the union",
            missing
                .iter()
                .map(|c| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", "),
            if many { "" } else { "s" },
            if many { "are" } else { "is" },
            if many { "they are" } else { "it is" },
        ),
        format!("list the missing components in the `{keyword}` of `{name}`"),
    );
}

fn primitive_word(p: &geirs_core::Primitive) -> &'static str {
    use geirs_core::Primitive::*;
    match p {
        String { .. } => "string",
        Integer { .. } => "integer",
        Float { .. } => "number",
        Bool => "bool",
        Binary => "bytes",
        JsonValue => "any",
    }
}

fn record(ctx: &mut Ctx<'_>, core: &Schema, class: UnionClass) {
    ctx.report
        .unions
        .entry(core.pointer.clone())
        .or_insert(class);
}

fn infer_tag(ctx: &mut Ctx<'_>, views: &[View]) -> Option<String> {
    let consts: Vec<IndexMap<String, String>> = views.iter().map(|v| v.consts(ctx)).collect();
    let first = consts.first()?;
    'candidates: for candidate in first.keys() {
        let mut seen = Vec::new();
        for c in &consts {
            match c.get(candidate) {
                Some(v) if !seen.contains(v) => seen.push(v.clone()),
                _ => continue 'candidates,
            }
        }
        return Some(candidate.clone());
    }
    None
}

/// The shared content property if the union is adjacently tagged.
fn adjacent_content(ctx: &mut Ctx<'_>, views: &[View], tag: &str) -> Option<String> {
    let mut content: Option<String> = None;
    let mut any_non_object = false;
    for v in views {
        let ViewKind::Object { comp, .. } = &v.kind else {
            return None;
        };
        if !comp.struct_refs.is_empty() {
            return None;
        }
        let others: Vec<&String> = comp.all.props.keys().filter(|k| *k != tag).collect();
        match others.as_slice() {
            [] => {}
            [c] => {
                if content.as_ref().is_some_and(|x| x != *c) {
                    return None;
                }
                content = Some((*c).clone());
                if !object_like(ctx, &comp.all.props[*c]) {
                    any_non_object = true;
                }
            }
            _ => return None,
        }
    }
    if any_non_object { content } else { None }
}

/// Would this schema lower to a struct (or union) rather than a value?
fn object_like(ctx: &mut Ctx<'_>, s: &Schema) -> bool {
    let s = fold(ctx, s).schema;
    let target = if resolve::is_pure_ref(&s) {
        match resolve::deref_chain(ctx, &s) {
            Some(t) => fold(ctx, &t).schema,
            None => return false,
        }
    } else {
        s
    };
    !target.properties.is_empty()
        || target.all_of.is_some()
        || allof::is_union(&target)
        || (target.types == [SchemaType::Object] && !target.has_open_keywords())
}

fn is_external(views: &[View]) -> bool {
    let mut keys = Vec::new();
    let mut any_object = false;
    for v in views {
        let key = match &v.kind {
            ViewKind::Object { comp, .. } => {
                let props: Vec<&String> = comp.all.props.keys().collect();
                match props.as_slice() {
                    [k] if comp.all.is_required(k) => {
                        any_object = true;
                        (*k).clone()
                    }
                    _ => return false,
                }
            }
            ViewKind::Const(c) => c.clone(),
            _ => return false,
        };
        if keys.contains(&key) {
            return false;
        }
        keys.push(key);
    }
    any_object
}

/// The component a `mapping` target names.
fn mapping_component(target: &str) -> Option<String> {
    mapping_target(target)
        .as_deref()
        .and_then(Document::component_name)
}

/// Tag values for each view under an explicit discriminator.
fn explicit_values(
    ctx: &mut Ctx<'_>,
    core: &Schema,
    views: &[View],
    tag: &str,
) -> Vec<Vec<String>> {
    let Some(d) = &core.discriminator else {
        return Vec::new();
    };
    let mapping: Vec<(String, Option<String>)> = d
        .mapping
        .iter()
        .map(|(value, target)| (value.clone(), mapping_target(target)))
        .collect();
    let own = mapping.len();
    assign_values(ctx, &mapping, own, &d.pointer, views, tag)
}

/// Tag values from `mapping` (value, target), then the variant's single-value
/// `enum`/`const`, then its component name. The first `own` mapping entries
/// are the discriminator's own: those that match no variant are reported at
/// `pointer`.
fn assign_values(
    ctx: &mut Ctx<'_>,
    mapping: &[(String, Option<String>)],
    own: usize,
    pointer: &str,
    views: &[View],
    tag: &str,
) -> Vec<Vec<String>> {
    let mut used = vec![false; mapping.len()];
    let mut out = Vec::new();
    for v in views {
        let target = v
            .member
            .reference
            .as_deref()
            .filter(|_| resolve::is_pure_ref(&v.member))
            .and_then(|r| pointer::parse_ref(r).ok());
        let mut values = Vec::new();
        if let Some(t) = &target {
            for (i, (value, m)) in mapping.iter().enumerate() {
                if m.as_ref() == Some(t) {
                    values.push(value.clone());
                    used[i] = true;
                }
            }
        }
        if values.is_empty()
            && let Some(c) = v.consts(ctx).get(tag)
        {
            values.push(c.clone());
        }
        if values.is_empty()
            && let Some(name) = target.as_deref().and_then(Document::component_name)
        {
            values.push(name);
        }
        if values.is_empty() {
            ctx.diags.emit(
                codes::E_DISCRIMINATOR_INVALID,
                &v.member.pointer,
                format!("cannot determine the `{tag}` value of this variant (no mapping, no single-value enum, not a component `$ref`)"),
            );
            values.push(String::new());
        }
        out.push(values);
    }
    for (i, (value, target)) in mapping.iter().enumerate().take(own) {
        if !used[i] {
            ctx.diags.emit(
                codes::E_DISCRIMINATOR_INVALID,
                pointer,
                format!(
                    "mapping `{value}` → `{}` does not match any `oneOf`/`anyOf` variant",
                    target.as_deref().unwrap_or("?")
                ),
            );
        }
    }
    out
}

/// Pass 4 for a component with a `discriminator` and no `oneOf`/`anyOf`: a
/// union of the components that extend it with `allOf`. `None` (after an
/// `E-DISCRIMINATOR-INVALID`) when there is no member at all; the caller then
/// lowers the schema as a plain struct.
pub(crate) fn inherited(
    ctx: &mut Ctx<'_>,
    name: &str,
    core: &Schema,
    name_words: &[String],
) -> Option<(Shape, bool)> {
    let d = core.discriminator.clone()?;
    let tag = d.property_name.clone();
    let descendants = ctx.hierarchy.descendants(name);

    // Members, and the pointer each is reported at.
    let mut pointers: HashMap<String, String> = HashMap::new();
    for child in &descendants {
        if let Some(e) = ctx.hierarchy.edge_into(child, name, &descendants) {
            pointers.insert(child.clone(), e.pointer.clone());
        }
    }
    let mapped = |value: &str| pointer::child(&pointer::child(&d.pointer, "mapping"), value);
    for (value, target) in &d.mapping {
        if let Some(comp) = mapping_component(target)
            && ctx.doc.components.schemas.contains_key(&comp)
        {
            pointers.entry(comp).or_insert_with(|| mapped(value));
        }
    }
    if !pointers.contains_key(name)
        && let Some(e) = ctx.hierarchy.edge_to_base(name)
    {
        pointers.insert(name.to_owned(), e.pointer.clone());
    }
    let members: Vec<(String, String)> = ctx
        .components
        .keys()
        .filter(|c| {
            pointers.contains_key(c.as_str())
                && ctx
                    .doc
                    .components
                    .schemas
                    .get(c.as_str())
                    .is_none_or(|s| s.extension_bool("x-geirs-ignore") != Some(true))
        })
        .map(|c| (c.clone(), pointers[c].clone()))
        .collect();
    if members.is_empty() {
        ctx.diags.emit_hint(
            codes::E_DISCRIMINATOR_INVALID,
            &core.pointer,
            format!(
                "`{name}` has a `discriminator` but no `oneOf`/`anyOf`, and no component schema extends it with `allOf`"
            ),
            format!(
                "add `allOf: [{{$ref: '#/components/schemas/{name}'}}, …]` subtypes or a `oneOf`"
            ),
        );
        return None;
    }

    let mut views = Vec::new();
    for (comp, ptr) in &members {
        let mut member = Schema {
            pointer: ptr.clone(),
            reference: Some(pointer::child("#/components/schemas", comp).replace('%', "%25")),
            ..Schema::default()
        };
        if let Some(n) = ctx
            .doc
            .components
            .schemas
            .get(comp)
            .and_then(|t| t.extensions.get("x-geirs-name"))
        {
            member
                .extensions
                .insert("x-geirs-name".to_owned(), n.clone());
        }
        let mut v = view(ctx, &member);
        if ctx.hierarchy.is_base(comp)
            && let ViewKind::Object { comp: c, .. } = v.kind
        {
            v.kind = ViewKind::Inherited { comp: c };
        }
        views.push(v);
    }

    let member_names: Vec<String> = members.iter().map(|(c, _)| c.clone()).collect();
    let mapping = ctx
        .hierarchy
        .effective_mapping(ctx.doc, name, &d, &member_names);
    let own = d.mapping.len();

    record(
        ctx,
        core,
        UnionClass::InternalInherited { tag: tag.clone() },
    );
    ctx.diags.emit(
        codes::I_UNION_INHERITED,
        &core.pointer,
        format!(
            "`{name}` has a `discriminator` but no `oneOf`/`anyOf`; its variants are the component schemas that extend it: {}",
            members
                .iter()
                .map(|(c, _)| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    let values = assign_values(ctx, &mapping, own, &d.pointer, &views, &tag);
    let open = core.extension_bool("x-geirs-open").unwrap_or(false);
    Some((
        internal(ctx, core, &views, &tag, values, name_words, open),
        false,
    ))
}

/// Builds an internally tagged union. `values[i]` lists the tag values of
/// view `i` (several when a discriminator mapping repeats a schema).
fn internal(
    ctx: &mut Ctx<'_>,
    core: &Schema,
    views: &[View],
    tag: &str,
    values: Vec<Vec<String>>,
    name_words: &[String],
    open: bool,
) -> Shape {
    let mut variants = Vec::new();
    let mut scope = ScopeNames::default();
    let mut seen_values: Vec<String> = Vec::new();
    for (v, vals) in views.iter().zip(values) {
        if let Some(comp) = member_component(v) {
            ctx.hierarchy.record_use(&comp, tag, &vals);
        }
        // A discriminator mapping may give one schema several tag values;
        // they share one payload.
        let mut shared: Option<VariantPayload> = None;
        for value in vals {
            if seen_values.contains(&value) {
                ctx.diags.emit(
                    codes::E_DISCRIMINATOR_INVALID,
                    &v.member.pointer,
                    format!("tag value `{value}` is used by more than one variant"),
                );
                continue;
            }
            seen_values.push(value.clone());
            let base = variant_name(v, &value);
            let name = scope.unique(base, &v.member.pointer, "variant", &mut ctx.diags);
            let payload = match &shared {
                Some(p) => p.clone(),
                None => {
                    let p = internal_payload(ctx, v, tag, &value, &join(name_words, &name.words));
                    shared = Some(p.clone());
                    p
                }
            };
            variants.push(UnionVariant {
                tag_value: value,
                name,
                payload,
                doc: doc_of(&fold(ctx, &v.member).schema),
            });
        }
    }
    let _ = core;
    Shape::Def(TypeKind::TaggedUnion(TaggedUnionDef {
        style: TagStyle::Internal {
            tag: tag.to_owned(),
        },
        variants,
        open,
    }))
}

/// The component a variant refers to as a struct, if it is one.
fn member_component(v: &View) -> Option<String> {
    if !matches!(v.kind, ViewKind::Object { .. } | ViewKind::Inherited { .. })
        || !resolve::is_pure_ref(&v.member)
    {
        return None;
    }
    v.member
        .reference
        .as_deref()
        .and_then(|r| pointer::parse_ref(r).ok())
        .as_deref()
        .and_then(Document::component_name)
}

/// Sets [`geirs_core::Field::fixed`] on the tag field of every component
/// struct that all its internally tagged unions give the same single tag
/// value (ADR `normalize-fixed-tag-fields`).
pub(crate) fn apply_fixed(ctx: &mut Ctx<'_>) {
    for (comp, tag, value) in ctx.hierarchy.agreed_tags() {
        let Some(id) = ctx.component_id(&comp) else {
            continue;
        };
        let Some(TypeKind::Struct(st)) = ctx.types.get_mut(&id).map(|d| &mut d.kind) else {
            continue;
        };
        let Some(field) = st.fields.iter_mut().find(|f| f.wire_name == tag) else {
            continue;
        };
        if matches!(
            field.ty,
            TypeRef::Primitive(Primitive::String { format: None })
        ) && !field.nullable
        {
            field.fixed = Some(serde_json::Value::String(value));
        }
    }
}

fn variant_name(v: &View, value: &str) -> Name {
    match v.member.extension_str("x-geirs-name") {
        Some(n) => Name::for_value(n),
        None => Name::for_value(value),
    }
}

fn internal_payload(
    ctx: &mut Ctx<'_>,
    v: &View,
    tag: &str,
    value: &str,
    payload_words: &[String],
) -> VariantPayload {
    match &v.kind {
        ViewKind::Object { comp, .. } => {
            allof::report_conflicts(ctx, &comp.conflicts, Some(tag));
            let inline_extra = comp.inline.props.keys().any(|k| k != tag);
            if let [(ptr, component)] = comp.struct_refs.as_slice()
                && !inline_extra
            {
                return ref_payload(ctx, v, ptr, component.as_deref(), tag, value, payload_words);
            }
            let has_fields =
                comp.all.props.keys().any(|k| k != tag) || comp.all.additional.is_some();
            if !has_fields {
                return VariantPayload::Unit;
            }
            let st = lower::lower_struct(ctx, &comp.all, payload_words, Some(tag));
            let origin = if comp.struct_refs.is_empty() {
                TypeOrigin::Hoisted
            } else {
                TypeOrigin::Derived
            };
            let member = fold(ctx, &v.member).schema;
            let id = ctx.add_variant_payload(
                payload_words,
                &v.member.pointer,
                Doc::default(),
                member.deprecated,
                origin,
                TypeKind::Struct(st),
            );
            VariantPayload::Struct { id }
        }
        ViewKind::Union { target, comp } => {
            if comp.inline.props.keys().any(|k| k != tag) || !comp.struct_refs.is_empty() {
                ctx.diags.emit(
                    codes::E_UNION_NESTED_INVALID,
                    &v.member.pointer,
                    "a nested-union variant may only add the tag property to the inner union",
                );
            }
            let u = lower::lower_use(ctx, target, payload_words);
            let TypeRef::Named { id } = u.ty else {
                return VariantPayload::Unit;
            };
            // A tag that an enclosing union reuses is reported on the final
            // IR (`hierarchy::check_nested_tags`): here the inner union may
            // still be in progress.
            match ctx.kind_of(&id) {
                Some(TypeKind::TaggedUnion(TaggedUnionDef {
                    style: TagStyle::Internal { .. },
                    ..
                }))
                | None => {}
                Some(_) => ctx.diags.emit(
                    codes::E_UNION_NESTED_INVALID,
                    &v.member.pointer,
                    format!("the nested union `{id}` is not internally tagged, so its fields cannot sit beside the outer tag"),
                ),
            }
            VariantPayload::Union { id }
        }
        ViewKind::Inherited { comp } => {
            allof::report_conflicts(ctx, &comp.conflicts, Some(tag));
            if comp.all.props.contains_key(tag) {
                ctx.diags.emit(
                    codes::I_UNION_TAG_FIELD_STRIPPED,
                    &v.member.pointer,
                    format!(
                        "`{}` declares the tag property `{tag}`; the variant payload is a copy without it",
                        v.member.reference.as_deref().unwrap_or("?")
                    ),
                );
            }
            let has_fields =
                comp.all.props.keys().any(|k| k != tag) || comp.all.additional.is_some();
            if !has_fields {
                return VariantPayload::Unit;
            }
            let st = lower::lower_struct(ctx, &comp.all, payload_words, Some(tag));
            let id = ctx.add_variant_payload(
                payload_words,
                &v.member.pointer,
                Doc::default(),
                false,
                TypeOrigin::Derived,
                TypeKind::Struct(st),
            );
            VariantPayload::Struct { id }
        }
        ViewKind::Const(_) | ViewKind::Other => {
            ctx.diags.emit(
                codes::E_UNION_PAYLOAD,
                &v.member.pointer,
                "an internally tagged variant must be an object",
            );
            VariantPayload::Unit
        }
    }
}

/// Payload of a variant that is (essentially) a `$ref` to an object schema.
fn ref_payload(
    ctx: &mut Ctx<'_>,
    v: &View,
    ptr: &str,
    component: Option<&str>,
    tag: &str,
    value: &str,
    payload_words: &[String],
) -> VariantPayload {
    let Some(target) = ctx.schema_at(ptr) else {
        return VariantPayload::Unit;
    };
    let target_comp = allof::composite(ctx, &target);
    if let Some(tag_schema) = target_comp.all.props.get(tag).cloned() {
        let compatible = match const_of(ctx, &tag_schema) {
            Some(c) => c == value,
            None => {
                let f = fold(ctx, &tag_schema).schema;
                match &f.enum_values {
                    Some(vals) => vals.iter().any(|x| x.as_str() == Some(value)),
                    None => f.types == [SchemaType::String] && f.reference.is_none(),
                }
            }
        };
        if compatible {
            ctx.diags.emit(
                codes::I_UNION_TAG_FIELD_STRIPPED,
                &v.member.pointer,
                format!("`{ptr}` declares the tag property `{tag}`; the variant payload is a copy without it"),
            );
        } else {
            ctx.diags.emit_hint(
                codes::W_UNION_TAG_SHADOWS_FIELD,
                &v.member.pointer,
                format!(
                    "`{ptr}` has its own property `{tag}` with other values, but the union tag `{tag}` (= \"{value}\") occupies that key on the wire; the property is dropped from this variant"
                ),
                "rename the property or the tag in the source types; both cannot be sent",
            );
        }
        if let Some(id) = ctx.hierarchy.shared_copy(ptr, tag) {
            return VariantPayload::Struct { id: id.clone() };
        }
        let words = component
            .and_then(|c| ctx.components.get(c))
            .map_or_else(|| payload_words.to_vec(), |c| c.name.words.clone());
        let st = lower::lower_struct(ctx, &target_comp.all, &words, Some(tag));
        let names: Vec<&str> = component.into_iter().collect();
        let doc = lower::doc_named(&target, &names);
        let id = ctx.add_stripped_payload(&words, ptr, doc, TypeKind::Struct(st));
        ctx.hierarchy.remember_copy(ptr, tag, id.clone());
        return VariantPayload::Struct { id };
    }
    let id = match component.and_then(|c| ctx.component_id(c)) {
        Some(id) => id,
        None => match lower::lower_use(ctx, &target, payload_words).ty {
            TypeRef::Named { id } => id,
            _ => return VariantPayload::Unit,
        },
    };
    match ctx.kind_of(&id) {
        Some(TypeKind::Struct(_)) | None => VariantPayload::Struct { id },
        Some(_) => {
            ctx.diags.emit(
                codes::E_UNION_PAYLOAD,
                &v.member.pointer,
                format!(
                    "variant `{value}` refers to `{id}`, which is not an object with properties"
                ),
            );
            VariantPayload::Struct { id }
        }
    }
}

/// External or adjacent payload from a lowered value.
pub(crate) fn value_payload(ctx: &mut Ctx<'_>, u: Use) -> VariantPayload {
    if u.nullable {
        return VariantPayload::Value { ty: u.nested() };
    }
    if let TypeRef::Named { id } = &u.ty {
        match ctx.kind_of(id) {
            Some(TypeKind::Struct(_)) => return VariantPayload::Struct { id: id.clone() },
            Some(TypeKind::TaggedUnion(_)) => return VariantPayload::Union { id: id.clone() },
            _ => {}
        }
    }
    VariantPayload::Value { ty: u.ty }
}

fn external(
    ctx: &mut Ctx<'_>,
    core: &Schema,
    views: &[View],
    name_words: &[String],
    open: bool,
) -> Shape {
    let mut variants = Vec::new();
    let mut scope = ScopeNames::default();
    for v in views {
        let (tag_value, payload) = match &v.kind {
            ViewKind::Const(c) => (c.clone(), None),
            ViewKind::Object { comp, .. } => {
                let Some((key, ps)) = comp.all.props.first() else {
                    continue;
                };
                (key.clone(), Some(ps.clone()))
            }
            _ => continue,
        };
        let name = scope.unique(
            variant_name(v, &tag_value),
            &v.member.pointer,
            "variant",
            &mut ctx.diags,
        );
        let payload = match payload {
            None => VariantPayload::Unit,
            Some(ps) => {
                let u = lower::lower_use(ctx, &ps, &join(name_words, &words(&tag_value)));
                value_payload(ctx, u)
            }
        };
        variants.push(UnionVariant {
            tag_value,
            name,
            payload,
            doc: doc_of(&fold(ctx, &v.member).schema),
        });
    }
    let _ = core;
    Shape::Def(TypeKind::TaggedUnion(TaggedUnionDef {
        style: TagStyle::External,
        variants,
        open,
    }))
}

fn adjacent(
    ctx: &mut Ctx<'_>,
    core: &Schema,
    views: &[View],
    tag: &str,
    content: &str,
    name_words: &[String],
    open: bool,
) -> Shape {
    let mut variants = Vec::new();
    let mut scope = ScopeNames::default();
    for v in views {
        let value = v.consts(ctx).get(tag).cloned().unwrap_or_default();
        let ViewKind::Object { comp, .. } = &v.kind else {
            continue;
        };
        let name = scope.unique(
            variant_name(v, &value),
            &v.member.pointer,
            "variant",
            &mut ctx.diags,
        );
        let payload = match comp.all.props.get(content) {
            None => VariantPayload::Unit,
            Some(ps) => {
                let u = lower::lower_use(ctx, &ps.clone(), &join(name_words, &name.words));
                value_payload(ctx, u)
            }
        };
        variants.push(UnionVariant {
            tag_value: value,
            name,
            payload,
            doc: doc_of(&fold(ctx, &v.member).schema),
        });
    }
    let _ = core;
    Shape::Def(TypeKind::TaggedUnion(TaggedUnionDef {
        style: TagStyle::Adjacent {
            tag: tag.to_owned(),
            content: content.to_owned(),
        },
        variants,
        open,
    }))
}

#[cfg(test)]
mod tests {
    use crate::report::UnionClass;
    use crate::test_util::{codes, run, schemas};
    use geirs_core::{TagStyle, TypeKind, VariantPayload};

    fn class(spec: &str, name: &str) -> (UnionClass, crate::Output) {
        let out = run(&schemas(spec));
        let c = out.report.unions[&format!("#/components/schemas/{name}")].clone();
        (c, out)
    }

    #[test]
    fn inferred_internal_picks_first_distinct_const() {
        let (c, out) = class(
            "    U:\n      oneOf:\n        - {type: object, required: [k, t], properties: {k: {const: same}, t: {const: a}}}\n        - {type: object, required: [k, t], properties: {k: {const: same}, t: {const: b}, x: {type: string}}}\n",
            "U",
        );
        assert_eq!(c, UnionClass::InternalInferred { tag: "t".into() });
        let TypeKind::TaggedUnion(u) = &out.ir.types["U"].kind else {
            panic!()
        };
        // `k` is not the tag, so it stays a field of the payloads.
        assert!(matches!(
            &u.variants[0].payload,
            VariantPayload::Struct { .. }
        ));
    }

    #[test]
    fn adjacent_needs_a_non_object_content() {
        let spec = "    U:\n      oneOf:\n        - {type: object, required: [t, c], properties: {t: {const: a}, c: {type: string}}}\n        - {type: object, required: [t, c], properties: {t: {const: b}, c: {type: object, properties: {x: {type: string}}}}}\n";
        let (c, _) = class(spec, "U");
        assert_eq!(
            c,
            UnionClass::Adjacent {
                tag: "t".into(),
                content: "c".into()
            }
        );
        let spec = "    U:\n      oneOf:\n        - {type: object, required: [t, c], properties: {t: {const: a}, c: {type: object, properties: {y: {type: string}}}}}\n        - {type: object, required: [t, c], properties: {t: {const: b}, c: {type: object, properties: {x: {type: string}}}}}\n";
        let (c, _) = class(spec, "U");
        assert_eq!(c, UnionClass::InternalInferred { tag: "t".into() });
    }

    #[test]
    fn external_and_unit_variants() {
        let (c, out) = class(
            "    E:\n      oneOf:\n        - {type: object, required: [A], properties: {A: {type: integer}}}\n        - {type: string, enum: [B]}\n",
            "E",
        );
        assert_eq!(c, UnionClass::External);
        let TypeKind::TaggedUnion(u) = &out.ir.types["E"].kind else {
            panic!()
        };
        assert_eq!(u.style, TagStyle::External);
        assert_eq!(u.variants[1].payload, VariantPayload::Unit);
    }

    #[test]
    fn untagged_warns() {
        let (c, out) = class(
            "    U:\n      oneOf: [{type: string}, {type: integer}]\n",
            "U",
        );
        assert_eq!(c, UnionClass::Untagged);
        assert_eq!(codes(&out), ["W-UNION-UNTAGGED"]);
    }

    #[test]
    fn explicit_discriminator_wins_over_inference() {
        let (c, _) = class(
            "    U:\n      discriminator: {propertyName: k}\n      oneOf:\n        - {type: object, required: [k, t], properties: {k: {const: x}, t: {const: a}}}\n        - {type: object, required: [k, t], properties: {k: {const: y}, t: {const: b}}}\n",
            "U",
        );
        assert_eq!(c, UnionClass::InternalExplicit { tag: "k".into() });
    }

    #[test]
    fn open_by_default_closed_on_request() {
        let out = run(&schemas(
            "    U:\n      x-geirs-open: false\n      oneOf:\n        - {type: object, required: [t], properties: {t: {const: a}}}\n        - {type: object, required: [t], properties: {t: {const: b}}}\n",
        ));
        let TypeKind::TaggedUnion(u) = &out.ir.types["U"].kind else {
            panic!()
        };
        assert!(!u.open);
    }

    // ---- allOf polymorphism (`inherited`) ----

    const PET: &str = "    Pet:
      type: object
      required: [petType]
      properties: {petType: {type: string}, name: {type: string}}
      discriminator: {propertyName: petType}
";

    fn extends(name: &str, parent: &str, props: &str) -> String {
        format!(
            "    {name}:\n      allOf:\n        - $ref: '#/components/schemas/{parent}'\n        - type: object\n          properties: {{{props}}}\n"
        )
    }

    fn union<'a>(out: &'a crate::Output, name: &str) -> &'a geirs_core::TaggedUnionDef {
        let TypeKind::TaggedUnion(u) = &out.ir.types[name].kind else {
            panic!("{name} is not a union: {:?}", out.ir.types[name].kind)
        };
        u
    }

    fn values(u: &geirs_core::TaggedUnionDef) -> Vec<&str> {
        u.variants.iter().map(|v| v.tag_value.as_str()).collect()
    }

    fn fields(out: &crate::Output, id: &geirs_core::TypeId) -> Vec<String> {
        let TypeKind::Struct(st) = &out.ir.types[id].kind else {
            panic!("{id} is not a struct")
        };
        st.fields.iter().map(|f| f.wire_name.clone()).collect()
    }

    #[test]
    fn inherited_class_order_and_abstract_root() {
        let spec = format!(
            "{PET}{}{}{}",
            extends("Cat", "Pet", "indoor: {type: boolean}"),
            extends("Dog", "Pet", "bark: {type: string}"),
            "    Lizard:\n      allOf: [{$ref: '#/components/schemas/Pet'}]\n"
        );
        let (c, out) = class(&spec, "Pet");
        assert_eq!(
            c,
            UnionClass::InternalInherited {
                tag: "petType".into()
            }
        );
        let u = union(&out, "Pet");
        assert_eq!(
            u.style,
            TagStyle::Internal {
                tag: "petType".into()
            }
        );
        assert!(!u.open);
        // Abstract root: no `Pet` variant. Components order, names as values.
        assert_eq!(values(u), ["Cat", "Dog", "Lizard"]);
        assert!(codes(&out).contains(&"I-UNION-INHERITED"));
        assert!(!codes(&out).contains(&"E-DISCRIMINATOR-INVALID"));
    }

    #[test]
    fn inherited_mapping_beats_const_beats_name() {
        let spec = "    Pet:
      type: object
      required: [petType]
      properties: {petType: {type: string}}
      discriminator:
        propertyName: petType
        mapping: {woof: Dog, kitty: Cat, tom: Cat}
    Cat:
      allOf: [{$ref: '#/components/schemas/Pet'}, {type: object, properties: {indoor: {type: boolean}}}]
    Dog:
      allOf:
        - $ref: '#/components/schemas/Pet'
        - {type: object, required: [petType], properties: {petType: {enum: [hound]}}}
    Fish:
      allOf:
        - $ref: '#/components/schemas/Pet'
        - {type: object, required: [petType], properties: {petType: {enum: [trout]}}}
    Newt:
      allOf: [{$ref: '#/components/schemas/Pet'}, {type: object, properties: {tail: {type: boolean}}}]
";
        let out = run(&schemas(spec));
        let u = union(&out, "Pet");
        // Cat has two mapped values and one shared payload.
        assert_eq!(values(u), ["kitty", "tom", "woof", "trout", "Newt"]);
        assert_eq!(u.variants[0].payload, u.variants[1].payload);
        assert!(matches!(
            u.variants[0].payload,
            VariantPayload::Struct { .. }
        ));
    }

    #[test]
    fn inherited_payload_is_a_derived_copy_without_the_tag() {
        let spec = format!("{PET}{}", extends("Cat", "Pet", "indoor: {type: boolean}"));
        let out = run(&schemas(&spec));
        let u = union(&out, "Pet");
        let VariantPayload::Struct { id } = &u.variants[0].payload else {
            panic!()
        };
        assert_eq!(id.as_str(), "CatPayload");
        assert_eq!(out.ir.types[id].origin, geirs_core::TypeOrigin::Derived);
        assert_eq!(fields(&out, id), ["name", "indoor"]);
        // The subtype stays a normal struct, tag included.
        let TypeKind::Struct(st) = &out.ir.types["Cat"].kind else {
            panic!()
        };
        assert_eq!(
            st.fields
                .iter()
                .map(|f| f.wire_name.as_str())
                .collect::<Vec<_>>(),
            ["petType", "name", "indoor"]
        );
        assert!(codes(&out).contains(&"I-UNION-TAG-FIELD-STRIPPED"));
    }

    #[test]
    fn unions_share_the_tagless_copy_of_a_component() {
        let variant = "          oneOf: [{$ref: '#/components/schemas/Weekly'}, {$ref: '#/components/schemas/Daily'}]\n          discriminator: {propertyName: type}\n";
        let spec = format!(
            "    Weekly:
      title: Weekly
      description: Every week.
      type: object
      required: [type]
      properties: {{type: {{type: string, const: weekly}}, day: {{type: integer}}}}
    Daily:
      type: object
      required: [type]
      properties: {{type: {{type: string, const: daily}}}}
    Read:
      type: object
      properties:
        recurring:
{variant}    Patch:
      type: object
      properties:
        recurring:
{variant}"
        );
        let out = run(&schemas(&spec));
        let payloads: Vec<_> = out
            .ir
            .types
            .values()
            .filter_map(|d| match &d.kind {
                TypeKind::TaggedUnion(u) => Some(u.variants[0].payload.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(payloads.len(), 2);
        assert_eq!(payloads[0], payloads[1]);
        let VariantPayload::Struct { id } = &payloads[0] else {
            panic!()
        };
        assert_eq!(id.as_str(), "WeeklyPayload");
        assert_eq!(fields(&out, id), ["day"]);
        let doc = &out.ir.types[id].doc;
        assert_eq!(doc.summary, None);
        assert_eq!(doc.description.as_deref(), Some("Every week."));
    }

    const HIERARCHY: &str = "    Pet:
      type: object
      required: [petType]
      properties: {petType: {type: string}, name: {type: string}}
      discriminator:
        propertyName: petType
        mapping: {cat: Cat, dog: Dog}
    Cat:
      allOf: [{$ref: '#/components/schemas/Pet'}, {type: object, properties: {indoor: {type: boolean}}}]
    Dog:
      allOf: [{$ref: '#/components/schemas/Pet'}, {type: object, properties: {bark: {type: string}}}]
      discriminator: {propertyName: petType}
    Puppy:
      allOf: [{$ref: '#/components/schemas/Dog'}, {type: object, properties: {ageWeeks: {type: integer}}}]
";

    #[test]
    fn inherited_nested_hierarchy_shares_the_ancestor_mapping() {
        let out = run(&schemas(HIERARCHY));
        let pet = union(&out, "Pet");
        assert_eq!(values(pet), ["cat", "dog", "Puppy"]);
        // Dog is a member of Pet's union with a copy of its fields, never
        // a payload pointing at the `Dog` union.
        let VariantPayload::Struct { id } = &pet.variants[1].payload else {
            panic!()
        };
        assert_ne!(id.as_str(), "Dog");
        assert_eq!(fields(&out, id), ["name", "bark"]);
        let dog = union(&out, "Dog");
        // The intermediate node is concrete and uses Pet's `dog` value.
        assert_eq!(values(dog), ["dog", "Puppy"]);
        let VariantPayload::Struct { id } = &dog.variants[0].payload else {
            panic!()
        };
        assert_eq!(fields(&out, id), ["name", "bark"]);
        assert!(matches!(out.ir.types["Puppy"].kind, TypeKind::Struct(_)));
        assert!(!codes(&out).contains(&"E-DISCRIMINATOR-INVALID"));
    }

    #[test]
    fn inherited_mapped_root_is_a_variant_of_itself() {
        let spec = "    Vehicle:
      type: object
      required: [kind]
      properties: {kind: {type: string}, wheels: {type: integer}}
      discriminator: {propertyName: kind, mapping: {vehicle: Vehicle, car: Car}}
    Car:
      allOf: [{$ref: '#/components/schemas/Vehicle'}, {type: object, properties: {doors: {type: integer}}}]
    Bare:
      type: object
      required: [kind]
      properties: {kind: {type: string}}
      discriminator: {propertyName: kind, mapping: {bare: Bare}}
";
        let out = run(&schemas(spec));
        let u = union(&out, "Vehicle");
        assert_eq!(values(u), ["vehicle", "car"]);
        let VariantPayload::Struct { id } = &u.variants[0].payload else {
            panic!()
        };
        assert_ne!(id.as_str(), "Vehicle");
        assert_eq!(fields(&out, id), ["wheels"]);
        // No fields left besides the tag: a unit variant.
        assert_eq!(
            union(&out, "Bare").variants[0].payload,
            VariantPayload::Unit
        );
    }

    #[test]
    fn inherited_single_member_subtype_is_a_struct() {
        let spec =
            format!("{PET}    Lizard:\n      allOf: [{{$ref: '#/components/schemas/Pet'}}]\n");
        let out = run(&schemas(&spec));
        assert!(matches!(out.ir.types["Lizard"].kind, TypeKind::Struct(_)));
        assert_eq!(values(union(&out, "Pet")), ["Lizard"]);
        // An inline annotation wrapper around the base stays a reference to
        // the union.
        let spec = format!(
            "{PET}    Holder:\n      type: object\n      properties:\n        pet:\n          description: x\n          allOf: [{{$ref: '#/components/schemas/Pet'}}]\n{}",
            extends("Cat", "Pet", "indoor: {type: boolean}")
        );
        let out = run(&schemas(&spec));
        let TypeKind::Struct(st) = &out.ir.types["Holder"].kind else {
            panic!()
        };
        assert_eq!(
            st.fields[0].ty,
            geirs_core::TypeRef::Named { id: "Pet".into() }
        );
    }

    #[test]
    fn inherited_via_31_ref_siblings() {
        let spec = format!(
            "{PET}    Bird:\n      $ref: '#/components/schemas/Pet'\n      properties:\n        wingspan: {{type: number}}\n"
        );
        let out = run(&schemas(&spec));
        let u = union(&out, "Pet");
        assert_eq!(values(u), ["Bird"]);
        let VariantPayload::Struct { id } = &u.variants[0].payload else {
            panic!()
        };
        assert_eq!(fields(&out, id), ["name", "wingspan"]);
    }

    #[test]
    fn inherited_allof_cycle_terminates() {
        let spec = "    A:
      allOf: [{$ref: '#/components/schemas/B'}]
      discriminator: {propertyName: k}
    B:
      allOf: [{$ref: '#/components/schemas/A'}, {type: object, properties: {k: {type: string}}}]
";
        let out = run(&schemas(spec));
        assert!(out.ir.types.contains_key("A") || !out.diagnostics.is_empty());
    }

    #[test]
    fn inherited_error_cases() {
        // (a) no subtype, no mapping: a plain struct, one error.
        let out = run(&schemas(PET));
        assert_eq!(
            codes(&out)
                .iter()
                .filter(|c| **c == "E-DISCRIMINATOR-INVALID")
                .count(),
            1
        );
        assert!(matches!(out.ir.types["Pet"].kind, TypeKind::Struct(_)));
        // (b) inline schema.
        let out = run(&schemas(
            "    H:\n      type: object\n      properties:\n        x:\n          type: object\n          discriminator: {propertyName: k}\n          properties: {k: {type: string}}\n",
        ));
        assert_eq!(codes(&out), ["E-DISCRIMINATOR-INVALID"]);
        // (c) a mapping target that is not a component schema.
        let spec = format!("{PET}{}", extends("Cat", "Pet", "indoor: {type: boolean}")).replace(
            "discriminator: {propertyName: petType}",
            "discriminator: {propertyName: petType, mapping: {x: 'other.yaml#/Y', ghost: Ghost}}",
        );
        let out = run(&schemas(&spec));
        assert_eq!(
            codes(&out)
                .iter()
                .filter(|c| **c == "E-DISCRIMINATOR-INVALID")
                .count(),
            2
        );
        assert_eq!(values(union(&out, "Pet")), ["Cat"]);
        // (d) a tag value claimed twice.
        let spec = format!(
            "{}{}{}",
            PET.replace(
                "discriminator: {propertyName: petType}",
                "discriminator: {propertyName: petType, mapping: {Square: Circle}}"
            ),
            extends("Circle", "Pet", "r: {type: number}"),
            extends("Square", "Pet", "s: {type: number}"),
        );
        let out = run(&schemas(&spec));
        assert!(codes(&out).contains(&"E-DISCRIMINATOR-INVALID"));
        assert!(
            out.diagnostics
                .iter()
                .any(|d| d.message.contains("more than one variant"))
        );
    }

    #[test]
    fn base_with_one_of_is_unchanged() {
        let spec = "    Pet:
      type: object
      required: [petType]
      properties: {petType: {type: string}}
      discriminator: {propertyName: petType}
      oneOf: [{$ref: '#/components/schemas/Cat'}]
    Cat:
      type: object
      required: [petType]
      properties: {petType: {type: string}}
    Dog:
      allOf: [{$ref: '#/components/schemas/Pet'}]
";
        let out = run(&schemas(spec));
        assert!(
            !out.report
                .unions
                .values()
                .any(|c| matches!(c, UnionClass::InternalInherited { .. }))
        );
        assert!(!codes(&out).contains(&"I-UNION-INHERITED"));
    }
}
