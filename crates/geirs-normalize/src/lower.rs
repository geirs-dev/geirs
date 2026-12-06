//! The lowering driver: schemas → IR types and type references.
//!
//! This module runs passes 2–5 on each schema as it walks the document:
//! [`nullable::fold`] first, then `allOf` handling ([`allof`]), union
//! classification ([`unions`]), and hoisting of inline definitions
//! ([`hoist`]). It also maps primitives, enums and plain objects.
//!
//! [`hoist`]: crate::hoist

use geirs_core::diag::codes;
use geirs_core::{
    AliasDef, Constraints, Doc, EnumDef, EnumRepr, EnumValue, EnumVariant, Field, Name, Presence,
    Primitive, StringFormat, StructDef, TypeDef, TypeId, TypeKind, TypeOrigin, TypeRef,
    UntaggedUnionDef, UntaggedVariant,
};
use geirs_openapi::{AdditionalProperties, Document, Schema, SchemaType, pointer};
use serde_json::{Number, Value};

use crate::allof::{self, ObjectParts};
use crate::context::{Ctx, State};
use crate::hoist::{ScopeNames, join, words};
use crate::nullable::{self, fold};
use crate::resolve;
use crate::unions;

/// What a schema lowers to before it is placed.
#[derive(Debug, Clone)]
pub(crate) enum Shape {
    /// A type expression (primitive, array, map, reference to a named type).
    /// Never [`TypeRef::Nullable`] at the top.
    Ref(TypeRef),
    /// A definition that needs a name.
    Def(TypeKind),
}

/// A schema lowered in a use position.
#[derive(Debug, Clone)]
pub(crate) struct Use {
    /// Never [`TypeRef::Nullable`] at the top.
    pub ty: TypeRef,
    pub nullable: bool,
    /// The folded schema (annotations of the use site).
    pub schema: Schema,
}

impl Use {
    /// The type for a nested position (array items, map values, …).
    pub fn nested(self) -> TypeRef {
        if self.nullable {
            TypeRef::nullable(self.ty)
        } else {
            self.ty
        }
    }
}

/// Documentation of a schema.
pub(crate) fn doc_of(s: &Schema) -> Doc {
    doc_named(s, &[])
}

/// Documentation of a schema known in the spec as one of `names`: a title
/// that only repeats a name is dropped. FastAPI and pydantic put such a
/// title on every property, parameter and component.
pub(crate) fn doc_named(s: &Schema, names: &[&str]) -> Doc {
    let summary = s
        .title
        .as_ref()
        .filter(|t| !names.iter().any(|n| repeats_name(t, n)))
        .cloned();
    Doc {
        summary,
        description: s.description.clone(),
        examples: s.examples.clone(),
    }
}

/// Whether `title` and `name` are equal once both lose every
/// non-alphanumeric character and are lowercased: `My-Name`, `My name` and
/// `my_name` all repeat `myName`, while `Ids` does not repeat `id`.
fn repeats_name(title: &str, name: &str) -> bool {
    fn squash(s: &str) -> impl Iterator<Item = char> {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
    }
    squash(title).eq(squash(name))
}

/// The validation constraints of a schema (and of its array items and map
/// values), with 3.0's boolean `exclusiveMinimum`/`exclusiveMaximum`
/// folded into numbers.
pub(crate) fn constraints_of(s: &Schema) -> Constraints {
    let c = &s.constraints;
    let mut out = Constraints {
        minimum: c.minimum.clone(),
        maximum: c.maximum.clone(),
        multiple_of: c.multiple_of.clone(),
        min_length: c.min_length,
        max_length: c.max_length,
        pattern: c.pattern.clone(),
        min_items: c.min_items,
        max_items: c.max_items,
        unique_items: c.unique_items,
        min_properties: c.min_properties,
        max_properties: c.max_properties,
        ..Constraints::default()
    };
    match &c.exclusive_minimum {
        Some(Value::Number(n)) => out.exclusive_minimum = Some(n.clone()),
        Some(Value::Bool(true)) => out.exclusive_minimum = out.minimum.take(),
        _ => {}
    }
    match &c.exclusive_maximum {
        Some(Value::Number(n)) => out.exclusive_maximum = Some(n.clone()),
        Some(Value::Bool(true)) => out.exclusive_maximum = out.maximum.take(),
        _ => {}
    }
    if s.types.contains(&SchemaType::Integer) && !s.types.contains(&SchemaType::Number) {
        for n in [
            &mut out.minimum,
            &mut out.maximum,
            &mut out.exclusive_minimum,
            &mut out.exclusive_maximum,
            &mut out.multiple_of,
        ]
        .into_iter()
        .flatten()
        {
            *n = whole_as_integer(n);
        }
    }
    if s.prefix_items.is_some() {
        // A tuple's length is its type: `minItems`/`maxItems` are implied.
        out.min_items = None;
        out.max_items = None;
    }
    if let Some(items) = &s.items {
        let inner = constraints_of(items);
        if !inner.is_empty() {
            out.items = Some(Box::new(inner));
        }
    }
    if let Some(AdditionalProperties::Schema(ap)) = &s.additional_properties {
        let inner = constraints_of(ap);
        if !inner.is_empty() {
            out.values = Some(Box::new(inner));
        }
    }
    out
}

/// FastAPI/pydantic write the bounds of integers as floats (`minimum: 1.0`).
/// A whole value within `i64`/`u64` becomes an integer; others are unchanged.
fn whole_as_integer(n: &Number) -> Number {
    if n.is_f64()
        && let Some(f) = n.as_f64()
        && f.fract() == 0.0
    {
        if f >= 0.0 && f < u64::MAX as f64 {
            return Number::from(f as u64);
        }
        if f >= i64::MIN as f64 && f < 0.0 {
            return Number::from(f as i64);
        }
    }
    n.clone()
}

/// Lowers every component schema, in spec order.
pub(crate) fn lower_components(ctx: &mut Ctx<'_>) {
    let names: Vec<String> = ctx.components.keys().cloned().collect();
    for name in names {
        ensure_component(ctx, &name);
    }
}

/// Lowers a component schema if it has not been lowered yet.
pub(crate) fn ensure_component(ctx: &mut Ctx<'_>, name: &str) {
    let Some(c) = ctx.components.get_mut(name) else {
        return;
    };
    if c.state != State::Pending {
        return;
    }
    c.state = State::InProgress;
    let id = c.id.clone();
    let type_name = c.name.clone();
    let Some(schema) = ctx.doc.components.schemas.get(name).cloned() else {
        return;
    };
    if schema.extension_bool("x-geirs-ignore") == Some(true) {
        ctx.diags.emit(
            codes::I_IGNORE_APPLIED,
            &schema.pointer,
            format!("component schema `{name}` is ignored (`x-geirs-ignore`)"),
        );
        ctx.ignored_types.insert(id);
        if let Some(c) = ctx.components.get_mut(name) {
            c.state = State::Done;
        }
        return;
    }
    let folded = fold(ctx, &schema);
    let inherited = if allof::is_polymorphic_base(&folded.schema) {
        unions::inherited(ctx, name, &folded.schema, &type_name.words)
    } else {
        None
    };
    let (shape, _) = match inherited {
        Some(lowered) => lowered,
        None => {
            // No subtype: the `discriminator` was reported; lower the rest.
            let mut plain = folded.schema.clone();
            if allof::is_polymorphic_base(&plain)
                || plain.extension_bool("x-geirs-inherit") == Some(false)
            {
                plain.discriminator = None;
            }
            lower_core(ctx, &plain, &type_name.words)
        }
    };
    let def = match shape {
        Shape::Def(k) => k,
        Shape::Ref(t) => TypeKind::Alias(AliasDef { target: t }),
    };
    ctx.types.insert(
        id,
        TypeDef {
            name: type_name,
            doc: doc_named(&schema, &[name]),
            deprecated: schema.deprecated,
            origin: TypeOrigin::Component,
            source: schema.pointer.clone(),
            recursive_via: Vec::new(),
            usage: Default::default(),
            constraints: constraints_of(&schema),
            kind: def,
        },
    );
    if let Some(c) = ctx.components.get_mut(name) {
        c.state = State::Done;
    }
}

/// Lowers a schema in a use position, hoisting any definition under
/// `words`.
pub(crate) fn lower_use(ctx: &mut Ctx<'_>, s: &Schema, name_words: &[String]) -> Use {
    // A component's own schema (reached through a resolved `$ref`) is that
    // component, never a hoisted copy.
    if let Some(name) = Document::component_name(&s.pointer)
        && let Some(id) = ctx.component_id(&name)
    {
        let nullable = nullable::is_nullable(ctx, s);
        return Use {
            ty: TypeRef::Named { id },
            nullable,
            schema: s.clone(),
        };
    }
    let folded = fold(ctx, s);
    if folded.null_only {
        return Use {
            ty: TypeRef::json_value(),
            nullable: true,
            schema: folded.schema,
        };
    }
    let core = folded.schema;
    if let Some(id) = ctx.hoisted.get(&core.pointer) {
        let id = id.clone();
        return Use {
            ty: TypeRef::Named { id },
            nullable: folded.nullable,
            schema: core,
        };
    }
    let (shape, extra_nullable) = lower_core(ctx, &core, name_words);
    let ty = place(ctx, shape, &core, name_words);
    Use {
        ty,
        nullable: folded.nullable || extra_nullable,
        schema: core,
    }
}

/// Places a shape: definitions are hoisted (and memoized by pointer).
pub(crate) fn place(
    ctx: &mut Ctx<'_>,
    shape: Shape,
    core: &Schema,
    name_words: &[String],
) -> TypeRef {
    match shape {
        Shape::Ref(t) => t,
        Shape::Def(kind) => {
            let joined: Vec<String> = (0..name_words.len())
                .map(|i| name_words[i..].concat())
                .collect();
            let suffixes: Vec<&str> = joined.iter().map(String::as_str).collect();
            let id = ctx.add_hoisted(
                name_words,
                &core.pointer,
                doc_named(core, &suffixes),
                core.deprecated,
                TypeOrigin::Hoisted,
                kind,
            );
            ctx.hoisted.insert(core.pointer.clone(), id.clone());
            if let Some(def) = ctx.types.get_mut(&id) {
                def.constraints = constraints_of(core);
            }
            TypeRef::Named { id }
        }
    }
}

/// Lowers a folded schema. Returns the shape and whether the result is
/// nullable for reasons found below the surface (a `$ref` to a nullable
/// schema, a nullable `allOf` member).
pub(crate) fn lower_core(ctx: &mut Ctx<'_>, core: &Schema, name_words: &[String]) -> (Shape, bool) {
    crate::keywords::report(ctx, core);
    if core.not_everything {
        return (Shape::Ref(TypeRef::json_value()), false);
    }
    let merged;
    let core = if core.pattern_properties.is_empty() && core.unevaluated_properties.is_none() {
        core
    } else {
        merged = crate::keywords::open_keywords(ctx, core);
        &merged
    };
    match core.boolean {
        Some(false) => {
            ctx.diags.emit(
                codes::E_SCHEMA_FALSE,
                &core.pointer,
                "the `false` schema matches no value",
            );
            return (Shape::Ref(TypeRef::json_value()), false);
        }
        Some(true) => return (Shape::Ref(TypeRef::json_value()), false),
        None => {}
    }
    let has_union = core.one_of.is_some() || core.any_of.is_some();
    if core.discriminator.is_some() && !has_union {
        ctx.diags.emit_hint(
            codes::E_DISCRIMINATOR_INVALID,
            &core.pointer,
            "a `discriminator` without `oneOf`/`anyOf` is only supported on a component schema that others extend with `allOf`; it is ignored",
            "move the schema to `components/schemas`, or list the subtypes in a `oneOf`",
        );
    }
    if core.reference.is_some() {
        if core.has_structure_besides_ref() {
            // 3.1: siblings of `$ref` apply too; same as allOf [ref, rest].
            return allof::lower_all_of(ctx, &split_ref_siblings(core), name_words);
        }
        return lower_ref(ctx, core);
    }
    if core.all_of.is_some() {
        return allof::lower_all_of(ctx, core, name_words);
    }
    if has_union {
        unions::warn_unlisted_children(ctx, core);
        let own_object = !core.properties.is_empty() || core.has_open_keywords();
        if own_object {
            // Common properties next to a oneOf: same as allOf [props, oneOf].
            return allof::lower_all_of(ctx, &split_union_siblings(core), name_words);
        }
        return unions::classify(ctx, core, name_words);
    }
    if core.enum_values.is_some() || core.const_value.is_some() {
        return (lower_enum(ctx, core), false);
    }
    let types = effective_types(core);
    match types.as_slice() {
        [] => (Shape::Ref(TypeRef::json_value()), false),
        [t] => (lower_typed(ctx, core, *t, name_words), false),
        many => (lower_multi_type(ctx, core, many, name_words), false),
    }
}

/// `type`, or what the keywords imply when it is absent.
fn effective_types(s: &Schema) -> Vec<SchemaType> {
    if !s.types.is_empty() {
        return s.types.clone();
    }
    if !s.properties.is_empty() || s.has_open_keywords() || !s.required.is_empty() {
        return vec![SchemaType::Object];
    }
    if s.items.is_some() || s.prefix_items.is_some() {
        return vec![SchemaType::Array];
    }
    Vec::new()
}

fn split_ref_siblings(core: &Schema) -> Schema {
    let ref_part = Schema {
        pointer: pointer::child(&core.pointer, "$ref"),
        reference: core.reference.clone(),
        ..Schema::default()
    };
    let mut rest = core.clone();
    rest.reference = None;
    strip_annotations(&mut rest);
    let mut outer = annotations_only(core);
    outer.all_of = Some(vec![ref_part, rest]);
    outer
}

fn split_union_siblings(core: &Schema) -> Schema {
    let mut union_part = Schema {
        pointer: core.pointer.clone(),
        one_of: core.one_of.clone(),
        any_of: core.any_of.clone(),
        discriminator: core.discriminator.clone(),
        extensions: core.extensions.clone(),
        ..Schema::default()
    };
    union_part.pointer = pointer::child(&core.pointer, "oneOf");
    let mut object_part = core.clone();
    object_part.one_of = None;
    object_part.any_of = None;
    object_part.discriminator = None;
    strip_annotations(&mut object_part);
    let mut outer = annotations_only(core);
    outer.all_of = Some(vec![object_part, union_part]);
    outer
}

fn annotations_only(s: &Schema) -> Schema {
    Schema {
        pointer: s.pointer.clone(),
        title: s.title.clone(),
        description: s.description.clone(),
        default: s.default.clone(),
        examples: s.examples.clone(),
        deprecated: s.deprecated,
        read_only: s.read_only,
        write_only: s.write_only,
        extensions: s.extensions.clone(),
        ..Schema::default()
    }
}

fn strip_annotations(s: &mut Schema) {
    s.title = None;
    s.description = None;
    s.default = None;
    s.examples.clear();
}

/// Words for a schema reached through a `$ref` to a non-component location:
/// the meaningful segments of its pointer.
fn words_from_pointer(p: &str) -> Vec<String> {
    const STRUCTURAL: &[&str] = &[
        "components",
        "schemas",
        "properties",
        "items",
        "prefixItems",
        "allOf",
        "oneOf",
        "anyOf",
        "additionalProperties",
        "$defs",
        "definitions",
        "paths",
        "content",
        "schema",
        "responses",
        "requestBody",
        "parameters",
    ];
    pointer::segments(p)
        .iter()
        .filter(|s| !STRUCTURAL.contains(&s.as_str()) && s.parse::<usize>().is_err())
        .flat_map(|s| Name::new(s.as_str()).words)
        .collect()
}

fn lower_ref(ctx: &mut Ctx<'_>, core: &Schema) -> (Shape, bool) {
    let Some(r) = resolve::resolve(ctx, core) else {
        return (Shape::Ref(TypeRef::json_value()), false);
    };
    if let Some(name) = &r.component {
        let Some(id) = ctx.component_id(name) else {
            return (Shape::Ref(TypeRef::json_value()), false);
        };
        let nullable = nullable::is_nullable(ctx, &r.schema);
        return (Shape::Ref(TypeRef::Named { id }), nullable);
    }
    if !ctx.ref_stack.insert(r.pointer.clone()) {
        ctx.diags.emit(
            codes::E_REF_CYCLE,
            &core.pointer,
            "recursion through a `$ref` to a non-component schema is not supported",
        );
        return (Shape::Ref(TypeRef::json_value()), false);
    }
    let u = lower_use(ctx, &r.schema, &words_from_pointer(&r.pointer));
    ctx.ref_stack.remove(&r.pointer);
    (Shape::Ref(u.ty), u.nullable)
}

fn lower_typed(ctx: &mut Ctx<'_>, core: &Schema, t: SchemaType, name_words: &[String]) -> Shape {
    Shape::Ref(match t {
        SchemaType::String => TypeRef::Primitive(string_primitive(core)),
        SchemaType::Integer => {
            let (bits, signed) = integer_shape(core, ctx.unsigned_from_minimum);
            TypeRef::Primitive(Primitive::Integer { bits, signed })
        }
        SchemaType::Number => TypeRef::Primitive(Primitive::Float {
            bits: if core.format.as_deref() == Some("float") {
                32
            } else {
                64
            },
        }),
        SchemaType::Boolean => TypeRef::Primitive(Primitive::Bool),
        SchemaType::Null => TypeRef::json_value(),
        SchemaType::Array if core.prefix_items.is_some() => {
            return crate::tuple::lower_tuple(ctx, core, name_words);
        }
        SchemaType::Array => match &core.items {
            Some(items) => {
                let u = lower_use(ctx, items, &join(name_words, &["item".to_owned()]));
                TypeRef::array(u.nested())
            }
            None => TypeRef::array(TypeRef::json_value()),
        },
        SchemaType::Object => return lower_object(ctx, core, name_words),
    })
}

fn string_primitive(s: &Schema) -> Primitive {
    if s.format.as_deref() == Some("binary") {
        return Primitive::Binary;
    }
    if s.content_encoding.as_deref() == Some("base64") {
        return Primitive::String {
            format: Some(StringFormat::Base64),
        };
    }
    if let Some(mt) = &s.content_media_type
        && s.content_encoding.is_none()
        && !mt.starts_with("text/")
        && !mt.contains("json")
    {
        return Primitive::Binary;
    }
    Primitive::String {
        format: s.format.as_deref().map(StringFormat::parse),
    }
}

/// `(bits, signed)` of an integer schema.
/// The bits and signedness of an integer schema. A `uint*` format makes it
/// unsigned, and so does `minimum >= 0` while `unsigned_from_minimum` is set
/// (the default; utoipa marks Rust unsigned types this way).
pub(crate) fn integer_shape(s: &Schema, unsigned_from_minimum: bool) -> (u8, bool) {
    let (bits, unsigned_format) = match s.format.as_deref() {
        Some("int8") => (8, false),
        Some("int16") => (16, false),
        Some("int32") => (32, false),
        Some("uint8") => (8, true),
        Some("uint16") => (16, true),
        Some("uint32") => (32, true),
        Some("uint64") => (64, true),
        _ => (64, false),
    };
    let non_negative = unsigned_from_minimum && s.minimum.is_some_and(|m| m >= 0.0);
    (bits, !(unsigned_format || non_negative))
}

fn lower_object(ctx: &mut Ctx<'_>, core: &Schema, name_words: &[String]) -> Shape {
    let parts = ObjectParts::from_schema(core);
    let no_props = parts.props.is_empty();
    match &core.additional_properties {
        _ if !no_props => Shape::Def(TypeKind::Struct(lower_struct(
            ctx, &parts, name_words, None,
        ))),
        Some(AdditionalProperties::Bool(false)) => Shape::Def(TypeKind::Struct(StructDef {
            fields: Vec::new(),
            additional: None,
        })),
        Some(AdditionalProperties::Schema(ap)) => {
            check_property_names(ctx, core);
            warn_unknown_required(ctx, &parts, &core.pointer);
            let u = lower_use(ctx, ap, &join(name_words, &["value".to_owned()]));
            Shape::Ref(TypeRef::map(u.nested()))
        }
        _ => {
            check_property_names(ctx, core);
            warn_unknown_required(ctx, &parts, &core.pointer);
            Shape::Ref(TypeRef::map(TypeRef::json_value()))
        }
    }
}

fn check_property_names(ctx: &mut Ctx<'_>, s: &Schema) {
    let Some(pn) = &s.property_names else {
        return;
    };
    let plain_string = pn.types == [SchemaType::String]
        && pn.format.is_none()
        && pn.enum_values.is_none()
        && pn.reference.is_none();
    if !plain_string && !pn.is_empty() {
        ctx.diags.emit(
            codes::W_SCHEMA_PROPERTY_NAMES_IGNORED,
            &pn.pointer,
            "`propertyNames` constraints are ignored; map keys are plain strings",
        );
    }
}

fn warn_unknown_required(ctx: &mut Ctx<'_>, parts: &ObjectParts, pointer: &str) {
    for r in &parts.required {
        if !parts.props.contains_key(r) {
            ctx.diags.emit(
                codes::W_REQUIRED_UNKNOWN,
                pointer,
                format!("`required` lists `{r}`, which is not a defined property; ignored"),
            );
        }
    }
}

/// Builds a struct from object parts. `skip` leaves one property out (the
/// tag of a union variant).
pub(crate) fn lower_struct(
    ctx: &mut Ctx<'_>,
    parts: &ObjectParts,
    name_words: &[String],
    skip: Option<&str>,
) -> StructDef {
    let mut fields = Vec::new();
    let mut scope = ScopeNames::default();
    for (wire, ps) in &parts.props {
        if Some(wire.as_str()) == skip {
            continue;
        }
        let required = parts.required.contains(wire);
        if ps.extension_bool("x-geirs-ignore") == Some(true) {
            if required {
                ctx.diags.emit(
                    codes::E_IGNORE_INVALID,
                    &ps.pointer,
                    format!("required property `{wire}` cannot be ignored"),
                );
            } else {
                ctx.diags.emit(
                    codes::I_IGNORE_APPLIED,
                    &ps.pointer,
                    format!("property `{wire}` is ignored (`x-geirs-ignore`)"),
                );
                continue;
            }
        }
        let u = lower_use(ctx, ps, &join(name_words, &words(wire)));
        let name = scope.unique(
            Name::for_value(wire.as_str()),
            &ps.pointer,
            "field",
            &mut ctx.diags,
        );
        fields.push(Field {
            wire_name: wire.clone(),
            name,
            ty: u.ty,
            presence: if required {
                Presence::Required
            } else {
                Presence::Optional
            },
            nullable: u.nullable,
            default: u.schema.default.clone(),
            fixed: None,
            doc: doc_named(&u.schema, &[wire]),
            deprecated: u.schema.deprecated,
            read_only: u.schema.read_only,
            write_only: u.schema.write_only,
            constraints: constraints_of(&u.schema),
            source: ps.pointer.clone(),
        });
    }
    warn_unknown_required(ctx, parts, &parts.pointer);
    let additional = match &parts.additional {
        Some(AdditionalProperties::Schema(ap)) => {
            Some(lower_use(ctx, ap, &join(name_words, &["value".to_owned()])).nested())
        }
        Some(AdditionalProperties::Bool(true)) => Some(TypeRef::json_value()),
        _ => None,
    };
    StructDef { fields, additional }
}

fn lower_enum(ctx: &mut Ctx<'_>, core: &Schema) -> Shape {
    let values: Vec<Value> = match (&core.enum_values, &core.const_value) {
        (Some(v), _) => v.clone(),
        (None, Some(c)) => vec![c.clone()],
        (None, None) => Vec::new(),
    };
    let fallback = |ctx: &mut Ctx<'_>, msg: String| {
        ctx.diags.emit(codes::E_ENUM_INVALID, &core.pointer, msg);
        Shape::Ref(TypeRef::json_value())
    };
    if values.is_empty() {
        return fallback(ctx, "an enum must have at least one value".to_owned());
    }
    let repr = if values.iter().all(Value::is_string) {
        if !core.types.is_empty() && core.types != [SchemaType::String] {
            return fallback(
                ctx,
                "enum values are strings but `type` is not `string`".to_owned(),
            );
        }
        EnumRepr::String
    } else if values.iter().all(|v| v.as_i64().is_some()) {
        if !core.types.is_empty()
            && core.types != [SchemaType::Integer]
            && core.types != [SchemaType::Number]
        {
            return fallback(
                ctx,
                "enum values are integers but `type` is not `integer`".to_owned(),
            );
        }
        let (bits, signed) = integer_shape(core, ctx.unsigned_from_minimum);
        let signed = signed || values.iter().any(|v| v.as_i64().is_some_and(|i| i < 0));
        EnumRepr::Integer { bits, signed }
    } else {
        return fallback(
            ctx,
            "enum values must all be strings or all be integers (booleans, floats, objects and mixes are not supported)"
                .to_owned(),
        );
    };
    let varnames =
        string_array(core, "x-enum-varnames").or_else(|| string_array(core, "x-enumNames"));
    let descriptions = string_array(core, "x-enum-descriptions")
        .or_else(|| string_array(core, "x-enumDescriptions"));
    let mut variants: Vec<EnumVariant> = Vec::new();
    let mut scope = ScopeNames::default();
    for (i, v) in values.iter().enumerate() {
        let value = match v {
            Value::String(s) => EnumValue::String(s.clone()),
            other => EnumValue::Integer(other.as_i64().unwrap_or_default()),
        };
        if variants.iter().any(|x| x.value == value) {
            continue;
        }
        let base = match varnames.as_ref().and_then(|n| n.get(i)) {
            Some(n) => Name::for_value(n.as_str()),
            None => match &value {
                EnumValue::String(s) => Name::for_value(s.as_str()),
                EnumValue::Integer(n) if *n < 0 => {
                    let mut name = Name::for_value(n.unsigned_abs().to_string());
                    name.original = n.to_string();
                    name.words.insert(0, "minus".to_owned());
                    name
                }
                EnumValue::Integer(n) => Name::for_value(n.to_string()),
            },
        };
        let name = scope.unique(base, &core.pointer, "enum variant", &mut ctx.diags);
        variants.push(EnumVariant {
            value,
            name,
            doc: Doc {
                description: descriptions.as_ref().and_then(|d| d.get(i)).cloned(),
                ..Doc::default()
            },
        });
    }
    Shape::Def(TypeKind::Enum(EnumDef {
        repr,
        variants,
        open: core.extension_bool("x-geirs-open").unwrap_or(false),
    }))
}

fn string_array(s: &Schema, key: &str) -> Option<Vec<String>> {
    s.extensions.get(key)?.as_array().map(|a| {
        a.iter()
            .map(|v| v.as_str().unwrap_or_default().to_owned())
            .collect()
    })
}

fn lower_multi_type(
    ctx: &mut Ctx<'_>,
    core: &Schema,
    types: &[SchemaType],
    name_words: &[String],
) -> Shape {
    ctx.diags.emit(
        codes::W_SCHEMA_MULTI_TYPE,
        &core.pointer,
        format!(
            "`type` lists several types ({}); emitted as an untagged union",
            types
                .iter()
                .map(|t| t.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    let mut variants = Vec::new();
    let mut scope = ScopeNames::default();
    for (i, t) in types.iter().enumerate() {
        let mut sub = core.clone();
        sub.types = vec![*t];
        sub.pointer = pointer::child(&pointer::child(&core.pointer, "type"), &i.to_string());
        let vwords = join(name_words, &[t.as_str().to_owned()]);
        let shape = lower_typed(ctx, &sub, *t, &vwords);
        let ty = place(ctx, shape, &sub, &vwords);
        let name = scope.unique(
            Name::new(t.as_str()),
            &core.pointer,
            "variant",
            &mut ctx.diags,
        );
        variants.push(UntaggedVariant { name, ty });
    }
    Shape::Def(TypeKind::UntaggedUnion(UntaggedUnionDef { variants }))
}

/// The name words of a type id (for naming things after it).
pub(crate) fn type_words(ctx: &Ctx<'_>, id: &TypeId) -> Vec<String> {
    if let Some(c) = ctx.components.get(id.as_str()) {
        return c.name.words.clone();
    }
    match ctx.types.get(id) {
        Some(def) => def.name.words.clone(),
        None => words(id.as_str()),
    }
}

#[cfg(test)]
mod tests {
    use super::repeats_name;
    use crate::test_util::{codes, run, schemas};
    use geirs_core::{Primitive, StringFormat, TypeKind, TypeRef};

    #[test]
    fn title_repeating_the_name_matches_up_to_case_and_separators() {
        assert!(repeats_name("Import Time", "import_time"));
        assert!(repeats_name("APIErrorCode", "APIErrorCode"));
        assert!(repeats_name("Id", "id"));
        assert!(repeats_name("contact-list", "ContactList"));
        assert!(repeats_name("My-Name", "myName"));
        assert!(repeats_name("My name", "myName"));
        assert!(repeats_name("my_name", "myName"));
        assert!(!repeats_name("Ids", "id"));
        assert!(!repeats_name("Type of insertion", "operation_type"));
        assert!(!repeats_name("", "id"));
    }

    #[test]
    fn redundant_titles_leave_the_docs() {
        let spec = r#"openapi: 3.1.0
info: {title: t, version: '1'}
paths:
  /c/{id}:
    get:
      operationId: getC
      parameters:
        - {name: id, in: path, required: true, schema: {type: string, title: Id}}
        - {name: kind, in: query, schema: {type: string, title: Kinds, description: Which kind}}
      responses: {'204': {description: ok}}
components:
  schemas:
    ContactList:
      title: ContactList
      description: Main resource output.
      type: object
      properties:
        import_time: {type: string, title: Import Time, description: Import time.}
        operation_type: {type: string, title: Type of insertion}
        bare: {type: string, title: Bare}
"#;
        let out = run(spec);
        let ty = &out.ir.types["ContactList"];
        assert_eq!(ty.doc.summary, None);
        assert_eq!(ty.doc.description.as_deref(), Some("Main resource output."));
        let TypeKind::Struct(o) = &ty.kind else {
            panic!("not a struct")
        };
        let field = |n: &str| o.fields.iter().find(|f| f.wire_name == n).unwrap();
        assert_eq!(field("import_time").doc.summary, None);
        assert_eq!(
            field("operation_type").doc.summary.as_deref(),
            Some("Type of insertion")
        );
        assert!(field("bare").doc.is_empty());
        let op = &out.ir.operations[0];
        assert!(op.params[0].doc.is_empty());
        assert_eq!(op.params[1].doc.summary.as_deref(), Some("Kinds"));
    }

    #[test]
    fn unsigned_from_minimum_can_be_turned_off() {
        let spec = schemas("    A: {type: integer, format: int32, minimum: 0}\n");
        let options = crate::Options {
            unsigned_from_minimum: false,
            ..crate::Options::default()
        };
        let out = crate::test_util::run_with(&spec, &options);
        assert_eq!(
            out.ir.types["A"].kind,
            TypeKind::Alias(geirs_core::AliasDef {
                target: TypeRef::Primitive(Primitive::Integer {
                    bits: 32,
                    signed: true
                })
            })
        );
    }

    fn alias(spec: &str) -> TypeRef {
        let out = run(&schemas(spec));
        match &out.ir.types["A"].kind {
            TypeKind::Alias(a) => a.target.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn constraints(spec: &str) -> geirs_core::Constraints {
        run(&schemas(spec)).ir.types["A"].constraints.clone()
    }

    #[test]
    fn whole_bounds_of_integers_are_integers() {
        let c =
            constraints("    A: {type: integer, minimum: 1.0, maximum: 31.0, multipleOf: 2.0}\n");
        assert_eq!(c.minimum.unwrap().to_string(), "1");
        assert_eq!(c.maximum.unwrap().to_string(), "31");
        assert_eq!(c.multiple_of.unwrap().to_string(), "2");
        let c =
            constraints("    A: {type: integer, exclusiveMinimum: 0.0, exclusiveMaximum: -3.0}\n");
        assert_eq!(c.exclusive_minimum.unwrap().to_string(), "0");
        assert_eq!(c.exclusive_maximum.unwrap().to_string(), "-3");
    }

    #[test]
    fn fractional_bounds_of_integers_are_kept() {
        let c = constraints("    A: {type: integer, minimum: 1.5, maximum: 31.0}\n");
        assert_eq!(c.minimum.unwrap().to_string(), "1.5");
        assert_eq!(c.maximum.unwrap().to_string(), "31");
    }

    #[test]
    fn bounds_of_numbers_are_untouched() {
        let c = constraints("    A: {type: number, minimum: 1.0, multipleOf: 2.0}\n");
        assert_eq!(c.minimum.unwrap().to_string(), "1.0");
        assert_eq!(c.multiple_of.unwrap().to_string(), "2.0");
    }

    #[test]
    fn primitives() {
        let int = |bits, signed| TypeRef::Primitive(Primitive::Integer { bits, signed });
        assert_eq!(alias("    A: {type: integer}\n"), int(64, true));
        assert_eq!(
            alias("    A: {type: integer, format: int32}\n"),
            int(32, true)
        );
        // `minimum >= 0` makes it unsigned by default.
        assert_eq!(
            alias("    A: {type: integer, format: int32, minimum: 0}\n"),
            int(32, false)
        );
        assert_eq!(
            alias("    A: {type: integer, format: uint8}\n"),
            int(8, false)
        );
        assert_eq!(
            alias("    A: {type: number, format: float}\n"),
            TypeRef::Primitive(Primitive::Float { bits: 32 })
        );
        assert_eq!(
            alias("    A: {type: string, format: binary}\n"),
            TypeRef::Primitive(Primitive::Binary)
        );
        assert_eq!(
            alias("    A: {type: string, contentEncoding: base64}\n"),
            TypeRef::Primitive(Primitive::String {
                format: Some(StringFormat::Base64)
            })
        );
        assert_eq!(alias("    A: {}\n"), TypeRef::json_value());
        assert_eq!(
            alias("    A: {type: object}\n"),
            TypeRef::map(TypeRef::json_value())
        );
        assert_eq!(
            alias("    A: {type: array, items: {type: [string, 'null']}}\n"),
            TypeRef::array(TypeRef::nullable(TypeRef::string()))
        );
    }

    #[test]
    fn inline_definitions_are_hoisted() {
        let out = run(&schemas(
            "    A:\n      type: object\n      properties:\n        b: {type: object, properties: {c: {type: string}}}\n        e: {type: string, enum: [x]}\n",
        ));
        assert!(out.ir.types.contains_key("AB"));
        assert!(out.ir.types.contains_key("AE"));
    }

    #[test]
    fn unsupported_keywords_and_false_schema() {
        let out = run(&schemas(
            "    A: {if: {}, then: {properties: {b: {type: string}}}}\n    B: false\n",
        ));
        assert_eq!(codes(&out), ["E-SCHEMA-UNSUPPORTED", "E-SCHEMA-FALSE"]);
    }

    #[test]
    fn enum_names_and_errors() {
        let out = run(&schemas(
            "    A: {type: integer, enum: [-1, 1]}\n    B: {enum: [true]}\n",
        ));
        let TypeKind::Enum(e) = &out.ir.types["A"].kind else {
            panic!()
        };
        assert_eq!(e.variants[0].name.words, ["minus", "1"]);
        assert_eq!(codes(&out), ["E-ENUM-INVALID"]);
    }
}
