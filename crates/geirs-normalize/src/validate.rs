//! Pass 8: validation.
//!
//! Most unsupported constructs are reported where they are met (passes
//! 1–7). This pass checks the finished IR: name uniqueness after overrides
//! (`E-NAME-COLLISION`), references to ignored types (`E-IGNORE-INVALID`),
//! untagged unions that contain themselves directly (`E-UNION-CYCLE`), and
//! the IR invariants documented in `geirs-core` (`E-IR-INVALID`; these
//! indicate a normalizer bug).

use std::collections::{HashMap, HashSet, VecDeque};

use geirs_core::diag::codes;
use geirs_core::{
    Diagnostics, EventData, Ir, Name, ParamShape, ParamStyle, Presence, Primitive, ResponseKind,
    Slot, TagStyle, TypeId, TypeKind, TypeRef, UntaggedUnionDef, VariantPayload, edges_of_type,
    ids_of_operation, param_shape, struct_behind, type_refs_of_operation, walk_type_ref,
};

fn unique<'a>(
    items: impl IntoIterator<Item = (&'a Name, &'a str)>,
    scope: &str,
    what: &str,
    diags: &mut Diagnostics,
) {
    let mut seen: HashMap<String, &str> = HashMap::new();
    for (name, pointer) in items {
        if let Some(first) = seen.insert(name.key(), pointer) {
            diags.emit(
                codes::E_NAME_COLLISION,
                pointer,
                format!(
                    "{what} name `{}` in {scope} is also used at {first}",
                    name.snake()
                ),
            );
        }
    }
}

/// Name uniqueness (`E-NAME-COLLISION`) in every scope: types and operations
/// across the API, fields, variants and tuple items within their type,
/// parameters within their operation. [`validate`] and [`crate::rename`] both
/// run it.
pub fn check_names(ir: &Ir, diags: &mut Diagnostics) {
    unique(
        ir.types.values().map(|d| (&d.name, d.source.as_str())),
        "the API",
        "type",
        diags,
    );
    unique(
        ir.operations.iter().map(|o| (&o.name, o.source.as_str())),
        "the API",
        "operation",
        diags,
    );
    for (id, def) in &ir.types {
        let at = def.source.as_str();
        match &def.kind {
            TypeKind::Struct(s) => unique(
                s.fields.iter().map(|f| (&f.name, f.source.as_str())),
                id.as_str(),
                "field",
                diags,
            ),
            TypeKind::Enum(e) => unique(
                e.variants.iter().map(|v| (&v.name, at)),
                id.as_str(),
                "enum variant",
                diags,
            ),
            TypeKind::TaggedUnion(u) => unique(
                u.variants.iter().map(|v| (&v.name, at)),
                id.as_str(),
                "variant",
                diags,
            ),
            TypeKind::UntaggedUnion(u) => unique(
                u.variants.iter().map(|v| (&v.name, at)),
                id.as_str(),
                "variant",
                diags,
            ),
            TypeKind::Tuple(t) => unique(
                t.items.iter().map(|i| (&i.name, i.source.as_str())),
                id.as_str(),
                "tuple item",
                diags,
            ),
            TypeKind::Alias(_) => {}
        }
    }
    for op in &ir.operations {
        unique(
            op.params.iter().map(|p| (&p.name, p.source.as_str())),
            &format!("operation `{}`", op.id),
            "parameter",
            diags,
        );
    }
}

/// Reports each pair of object variants where the earlier one may decode
/// the later one's values (`I-UNION-VARIANT-OVERLAP`).
fn report_overlaps(
    ir: &Ir,
    id: &TypeId,
    union: &UntaggedUnionDef,
    at: &str,
    diags: &mut Diagnostics,
) {
    let structs: Vec<_> = union
        .variants
        .iter()
        .filter_map(|v| struct_behind(ir, &v.ty))
        .collect();
    for (i, (earlier_id, earlier)) in structs.iter().enumerate() {
        for (later_id, later) in &structs[i + 1..] {
            let fits = earlier
                .fields
                .iter()
                .filter(|f| f.presence == Presence::Required)
                .all(|f| later.fields.iter().any(|l| l.wire_name == f.wire_name));
            if fits {
                diags.emit_hint(
                    codes::I_UNION_VARIANT_OVERLAP,
                    at,
                    format!(
                        "in the untagged union `{id}`, all required properties of `{earlier_id}` are properties of `{later_id}`, so a value of `{later_id}` may also decode as `{earlier_id}`; decoders first try the variant that knows more of the value's keys"
                    ),
                    "add a `discriminator`, or give every variant a required property with a distinct single-value `enum`",
                );
            }
        }
    }
}

/// Runs the checks. `ignored` lists component ids left out with
/// `x-geirs-ignore`.
pub fn validate(ir: &Ir, ignored: &HashSet<TypeId>, diags: &mut Diagnostics) {
    check_names(ir, diags);
    let dangling = |id: &TypeId, at: &str, diags: &mut Diagnostics| {
        if ir.types.contains_key(id) {
            return;
        }
        if ignored.contains(id) {
            diags.emit(
                codes::E_IGNORE_INVALID,
                at,
                format!("`{id}` is marked `x-geirs-ignore` but is still referenced here"),
            );
        } else {
            diags.emit(
                codes::E_IR_INVALID,
                at,
                format!("reference to unknown type `{id}`"),
            );
        }
    };
    let check_ref = |t: &TypeRef, top_level: bool, at: &str, diags: &mut Diagnostics| {
        if top_level && matches!(t, TypeRef::Nullable { .. }) {
            diags.emit(
                codes::E_IR_INVALID,
                at,
                "nullable type in a position that uses a `nullable` flag",
            );
        }
        walk_type_ref(t, &mut |r, _| {
            if let TypeRef::Nullable { inner } = r
                && matches!(**inner, TypeRef::Nullable { .. })
            {
                diags.emit(codes::E_IR_INVALID, at, "doubly nested nullable type");
            }
        });
    };
    report_union_cycles(ir, diags);
    crate::hierarchy::check_nested_tags(ir, diags);
    for (id, def) in &ir.types {
        let at = def.source.as_str();
        for e in edges_of_type(&def.kind) {
            dangling(&e.target, at, diags);
        }
        match &def.kind {
            TypeKind::Struct(s) => {
                let mut wires = HashSet::new();
                for f in &s.fields {
                    if !wires.insert(&f.wire_name) {
                        diags.emit(
                            codes::E_IR_INVALID,
                            &f.source,
                            format!("duplicate property `{}`", f.wire_name),
                        );
                    }
                    check_ref(&f.ty, true, &f.source, diags);
                    if let Some(v) = &f.fixed {
                        let fits = !f.nullable
                            && match &f.ty {
                                TypeRef::Primitive(Primitive::String { .. }) => v.is_string(),
                                TypeRef::Primitive(Primitive::Integer { .. }) => {
                                    v.is_i64() || v.is_u64()
                                }
                                _ => false,
                            };
                        if !fits {
                            diags.emit(
                                codes::E_IR_INVALID,
                                &f.source,
                                format!(
                                    "`fixed` of `{}` is not a string or integer matching its non-nullable type",
                                    f.wire_name
                                ),
                            );
                        }
                    }
                }
            }
            TypeKind::Enum(_) => {}
            TypeKind::TaggedUnion(u) => {
                let mut tags = HashSet::new();
                for v in &u.variants {
                    if !tags.insert(&v.tag_value) {
                        diags.emit(
                            codes::E_IR_INVALID,
                            at,
                            format!("duplicate tag value `{}`", v.tag_value),
                        );
                    }
                    match (&u.style, &v.payload) {
                        (TagStyle::Internal { tag }, VariantPayload::Struct { id: pid }) => {
                            if let Some(TypeKind::Struct(s)) = ir.types.get(pid).map(|d| &d.kind)
                                && s.fields.iter().any(|f| &f.wire_name == tag)
                            {
                                diags.emit(
                                    codes::E_IR_INVALID,
                                    at,
                                    format!(
                                        "variant payload `{pid}` contains the tag field `{tag}`"
                                    ),
                                );
                            }
                        }
                        (TagStyle::Internal { .. }, VariantPayload::Value { .. }) => {
                            diags.emit(
                                codes::E_IR_INVALID,
                                at,
                                "internally tagged variant with a value payload",
                            );
                        }
                        (_, VariantPayload::Union { id: pid })
                            if !matches!(
                                ir.types.get(pid).map(|d| &d.kind),
                                Some(TypeKind::TaggedUnion(_)) | None
                            ) =>
                        {
                            diags.emit(
                                codes::E_IR_INVALID,
                                at,
                                format!("`{pid}` is not a tagged union"),
                            );
                        }
                        _ => {}
                    }
                }
            }
            TypeKind::UntaggedUnion(u) => report_overlaps(ir, id, u, at, diags),
            TypeKind::Alias(_) => {
                let reported = diags
                    .iter()
                    .any(|d| d.code == codes::E_REF_CYCLE && d.location.as_deref() == Some(at));
                if !reported && alias_loops(ir, id) {
                    diags.emit_hint(
                        codes::E_REF_CYCLE,
                        at,
                        format!(
                            "alias `{id}` names itself through a chain of aliases (`allOf` or `oneOf` wrappers around a `$ref`), so the chain never reaches a definition"
                        ),
                        "give one schema in the chain its own definition (properties, items or a type)",
                    );
                }
            }
            TypeKind::Tuple(t) => {
                if t.items.is_empty() {
                    diags.emit(codes::E_IR_INVALID, at, "a tuple needs at least one item");
                }
                for i in &t.items {
                    check_ref(&i.ty, false, &i.source, diags);
                }
                for e in &def.recursive_via {
                    if let Slot::TupleItem { index } = &e.slot
                        && !e.through_collection
                        && unboxed_path(ir, &e.target, id)
                    {
                        let src = t.items.get(*index).map_or(at, |i| i.source.as_str());
                        diags.emit_hint(
                            codes::E_SCHEMA_UNSUPPORTED,
                            src,
                            format!(
                                "tuple `{id}` is part of a recursive cycle through position {index} (`{}`) that no object property, array or map breaks; a tuple position cannot be boxed",
                                e.target
                            ),
                            "break the cycle with an object property, an array (`type: array, items: ...`) or a map, or avoid `prefixItems` for this type",
                        );
                    }
                }
            }
        }
    }
    for op in &ir.operations {
        let at = op.source.as_str();
        for id in ids_of_operation(op) {
            dangling(&id, at, diags);
        }
        for p in &op.params {
            check_ref(&p.ty, true, &p.source, diags);
            if p.style == ParamStyle::DeepObject && param_shape(ir, &p.ty) != ParamShape::Object {
                diags.emit(
                    codes::E_PARAM_INVALID,
                    &p.source,
                    format!(
                        "`deepObject` parameter `{}` must have an object schema",
                        p.wire_name
                    ),
                );
            }
        }
        for t in type_refs_of_operation(op) {
            check_ref(t, true, at, diags);
        }
        for r in &op.responses {
            for c in &r.contents {
                check_stream(ir, &c.kind, r.status.is_success(), at, diags);
            }
        }
    }
}

/// Is there a path from `from` back to `to` made only of edges no backend
/// can box: tuple positions, union variants and aliases? A struct field
/// (boxed or pointer-typed) or a collection breaks the cycle.
fn unboxed_path(ir: &Ir, from: &TypeId, to: &TypeId) -> bool {
    let mut seen: HashSet<&TypeId> = HashSet::new();
    let mut stack = vec![from];
    while let Some(id) = stack.pop() {
        if id == to {
            return true;
        }
        if !seen.insert(id) {
            continue;
        }
        let Some(def) = ir.types.get(id) else {
            continue;
        };
        for e in edges_of_type(&def.kind) {
            if e.through_collection || matches!(e.slot, Slot::Field { .. }) {
                continue;
            }
            if let Some((k, _)) = ir.types.get_key_value(&e.target) {
                stack.push(k);
            }
        }
    }
    false
}

/// Does following alias targets from alias `id` lead back to `id`? A
/// nullable target is followed; an array or a map ends the chain, because
/// it is a definition.
fn alias_loops(ir: &Ir, id: &TypeId) -> bool {
    let mut current = id;
    for _ in 0..ir.types.len() {
        let Some(TypeKind::Alias(a)) = ir.types.get(current).map(|d| &d.kind) else {
            return false;
        };
        let mut target = &a.target;
        while let TypeRef::Nullable { inner } = target {
            target = inner;
        }
        let TypeRef::Named { id: next } = target else {
            return false;
        };
        if next == id {
            return true;
        }
        current = next;
    }
    false
}

/// Reports untagged unions that a decoder can come back to without reading
/// any more of the value (`E-UNION-CYCLE`). A union that an earlier error
/// names gets no error of its own.
fn report_union_cycles(ir: &Ir, diags: &mut Diagnostics) {
    let mut named: HashSet<&TypeId> = HashSet::new();
    for (id, def) in &ir.types {
        if !matches!(def.kind, TypeKind::UntaggedUnion(_)) || named.contains(id) {
            continue;
        }
        let Some(cycle) = direct_cycle(ir, id) else {
            continue;
        };
        let path: Vec<String> = cycle.iter().map(|t| format!("`{t}`")).collect();
        diags.emit_hint(
            codes::E_UNION_CYCLE,
            &def.source,
            format!(
                "the untagged union `{id}` contains itself with no property, array or map in between ({}), so a decoder could follow the cycle forever",
                path.join(" -> ")
            ),
            "remove the variant that leads back, or put it in an object property, an array or a map",
        );
        named.extend(cycle);
    }
}

/// The shortest path from `start` back to itself, both ends included,
/// through untagged variants and alias targets only. Every other edge uses
/// up a part of the value: a property, an item, the content of a tagged
/// variant, or the tag of an internal one.
fn direct_cycle<'a>(ir: &'a Ir, start: &'a TypeId) -> Option<Vec<&'a TypeId>> {
    let mut reached_from: HashMap<&TypeId, &TypeId> = HashMap::new();
    let mut queue = VecDeque::from([start]);
    while let Some(id) = queue.pop_front() {
        // The edges that stay inside the type's own recursive component.
        for e in &ir.types.get(id)?.recursive_via {
            if e.through_collection
                || !matches!(e.slot, Slot::UntaggedVariant { .. } | Slot::AliasTarget)
            {
                continue;
            }
            if &e.target == start {
                let mut path = vec![start, id];
                while let Some(previous) = reached_from.get(path[path.len() - 1]) {
                    path.push(previous);
                }
                path.reverse();
                return Some(path);
            }
            if !reached_from.contains_key(&e.target) {
                reached_from.insert(&e.target, id);
                queue.push_back(&e.target);
            }
        }
    }
    None
}

/// Stream invariants: success only; named events <=> an adjacently tagged
/// `event`/`data` union with one variant per event.
fn check_stream(ir: &Ir, kind: &ResponseKind, success: bool, at: &str, diags: &mut Diagnostics) {
    let is_stream = matches!(
        kind,
        ResponseKind::EventStream { .. } | ResponseKind::JsonLines { .. }
    );
    if is_stream && !success {
        diags.emit(
            codes::E_IR_INVALID,
            at,
            "a streaming response kind on a non-2xx status",
        );
    }
    let ResponseKind::EventStream { data, events } = kind else {
        return;
    };
    if events.is_empty() {
        return;
    }
    let mut seen = HashSet::new();
    for e in events {
        if !seen.insert(&e.wire_name) {
            diags.emit(
                codes::E_IR_INVALID,
                at,
                format!("duplicate stream event `{}`", e.wire_name),
            );
        }
    }
    let union = match data {
        EventData::Json {
            ty: TypeRef::Named { id },
            ..
        } => match ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::TaggedUnion(u)) => Some(u),
            _ => None,
        },
        _ => None,
    };
    let matches_events = union.is_some_and(|u| {
        matches!(&u.style, TagStyle::Adjacent { tag, content } if tag == "event" && content == "data")
            && u.variants.len() == events.len()
            && u.variants
                .iter()
                .zip(events)
                .all(|(v, e)| v.tag_value == e.wire_name)
    });
    if !matches_events {
        diags.emit(
            codes::E_IR_INVALID,
            at,
            "stream `events` without a matching adjacently tagged `event`/`data` union",
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::Options;
    use crate::test_util::{codes, run, run_with, schemas};

    #[test]
    fn renames_that_collide_are_errors() {
        let mut options = Options::default();
        options.names.insert("type:B".into(), "A".into());
        let out = run_with(
            &schemas("    A: {type: string}\n    B: {type: string}\n"),
            &options,
        );
        assert_eq!(codes(&out), ["E-NAME-COLLISION"]);
    }

    /// `a_1_b` and `a1B` are one identifier once cased (`A1B`, `a1B`): the
    /// later operation and parameter get a suffix; a rename that brings the
    /// collision back is an error.
    #[test]
    fn operation_and_parameter_names_equal_after_casing() {
        let spec = "openapi: 3.1.0\ninfo: {title: t, version: '1'}\npaths:\n  /x:\n    get:\n      operationId: a_1_b\n      parameters:\n        - {name: a_1_b, in: query, schema: {type: string}}\n        - {name: a1B, in: query, schema: {type: string}}\n        - {name: a_c, in: query, schema: {type: string}}\n      responses: {'204': {description: ok}}\n    post:\n      operationId: a1B\n      responses: {'204': {description: ok}}\n";
        let out = run(spec);
        assert_eq!(codes(&out), ["I-NAME-COLLISION", "I-NAME-COLLISION"]);
        let ops = &out.ir.operations;
        assert_eq!(ops[0].name.words, ["a", "1", "b"]);
        assert_eq!(ops[1].name.words, ["a1", "b", "2"]);
        let params: Vec<_> = ops[0]
            .params
            .iter()
            .map(|p| p.name.words.join(" "))
            .collect();
        assert_eq!(params, ["a 1 b", "a1 b 2", "a c"]);

        let mut options = Options::default();
        options.names.insert("operation:a1B".into(), "A1B".into());
        options
            .names
            .insert("param:a_1_b.a_c".into(), "a1_b".into());
        let out = run_with(spec, &options);
        assert_eq!(
            codes(&out),
            [
                "I-NAME-COLLISION",
                "I-NAME-COLLISION",
                "E-NAME-COLLISION",
                "E-NAME-COLLISION"
            ]
        );
    }

    #[test]
    fn referencing_an_ignored_type_is_an_error() {
        let out = run(&schemas(
            "    A:\n      type: object\n      properties:\n        b: {$ref: '#/components/schemas/B'}\n    B: {type: object, x-geirs-ignore: true}\n",
        ));
        assert_eq!(codes(&out), ["I-IGNORE-APPLIED", "E-IGNORE-INVALID"]);
    }

    const OVERLAP: &str = "    S: {type: object, required: [a], properties: {a: {type: integer}}}\n    D: {type: object, required: [a, b], properties: {a: {type: integer}, b: {type: integer}}}\n    Other: {type: object, required: [c], properties: {c: {type: integer}}}\n    Alias: {$ref: '#/components/schemas/D'}\n";

    #[test]
    fn an_earlier_variant_that_fits_a_later_one_is_reported() {
        for later in ["D", "Alias"] {
            let out = run(&schemas(&format!(
                "{OVERLAP}    U:\n      anyOf:\n        - {{$ref: '#/components/schemas/S'}}\n        - {{type: string}}\n        - {{$ref: '#/components/schemas/{later}'}}\n"
            )));
            assert_eq!(codes(&out), ["W-UNION-UNTAGGED", "I-UNION-VARIANT-OVERLAP"]);
            let d = out
                .diagnostics
                .iter()
                .find(|d| d.code == "I-UNION-VARIANT-OVERLAP")
                .unwrap();
            assert_eq!(d.location.as_deref(), Some("#/components/schemas/U"));
            assert!(d.message.contains("`S`") && d.message.contains("`D`"));
        }
    }

    #[test]
    fn variants_that_do_not_fit_each_other_are_not_reported() {
        for pair in [["D", "S"], ["S", "Other"]] {
            let out = run(&schemas(&format!(
                "{OVERLAP}    U:\n      anyOf:\n        - {{$ref: '#/components/schemas/{}'}}\n        - {{$ref: '#/components/schemas/{}'}}\n        - {{type: string}}\n",
                pair[0], pair[1]
            )));
            assert_eq!(codes(&out), ["W-UNION-UNTAGGED"], "{pair:?}");
        }
    }

    /// Each shape as `required -> known`, `*` for every key.
    fn shapes(out: &crate::Output, id: &str) -> Vec<String> {
        geirs_core::object_shapes(&out.ir, &geirs_core::TypeRef::named(id))
            .iter()
            .map(|s| {
                let join = |names: &indexmap::IndexSet<String>| {
                    names
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(",")
                };
                let known = match &s.known {
                    geirs_core::KnownKeys::All => "*".to_owned(),
                    geirs_core::KnownKeys::Only(names) => join(names),
                };
                format!("{} -> {known}", join(&s.required))
            })
            .collect()
    }

    #[test]
    fn object_shapes_keep_the_variants_of_a_union_apart() {
        let out = run(&schemas(&format!(
            "{OVERLAP}    Extra: {{type: object, required: [a], properties: {{a: {{type: integer}}}}, additionalProperties: true}}\n    Map: {{type: object, additionalProperties: {{type: string}}}}\n    Text: {{type: string}}\n    Either:\n      anyOf: [{{$ref: '#/components/schemas/D'}}, {{$ref: '#/components/schemas/Other'}}, {{type: string}}]\n    Tagged:\n      oneOf:\n        - {{type: object, required: [kind, x], properties: {{kind: {{const: x}}, x: {{type: integer}}}}}}\n        - {{type: object, required: [kind], properties: {{kind: {{const: y}}, y: {{type: integer}}}}}}\n"
        )));
        assert_eq!(shapes(&out, "Alias"), ["a,b -> a,b"]);
        assert_eq!(shapes(&out, "Either"), ["a,b -> a,b", "c -> c"]);
        assert_eq!(
            shapes(&out, "Tagged"),
            ["kind,x -> kind,x", "kind -> kind,y"]
        );
        assert_eq!(shapes(&out, "Extra"), ["a -> *"]);
        assert_eq!(shapes(&out, "Map"), [" -> *"]);
        assert!(shapes(&out, "Text").is_empty());
    }

    #[test]
    fn object_shapes_of_recursive_unions_end() {
        let out = run(&schemas(
            "    U:\n      anyOf: [{$ref: '#/components/schemas/U2'}, {type: object, required: [a], properties: {a: {$ref: '#/components/schemas/U'}}}]\n    U2:\n      anyOf: [{type: string}, {type: array, items: {$ref: '#/components/schemas/U'}}]\n",
        ));
        assert_eq!(shapes(&out, "U"), ["a -> a"]);
    }

    #[test]
    fn object_shapes_do_not_need_keys_that_decode_when_missing() {
        let out = run(&schemas(
            "    S:\n      type: object\n      required: [a, n, m]\n      properties: {a: {type: integer}, n: {type: [string, 'null']}, m: {$ref: '#/components/schemas/Maybe'}}\n    Maybe: {type: [string, 'null']}\n",
        ));
        assert_eq!(shapes(&out, "S"), ["a -> a,n,m"]);
    }

    #[test]
    fn object_shapes_of_shared_unions_visit_each_type_once() {
        use std::fmt::Write as _;
        let mut yaml = String::new();
        for i in 0..40 {
            let next = i + 1;
            let _ = write!(
                yaml,
                "    U{i}:\n      anyOf: [{{$ref: '#/components/schemas/V{i}'}}, {{$ref: '#/components/schemas/W{i}'}}]\n    V{i}:\n      anyOf: [{{$ref: '#/components/schemas/U{next}'}}, {{type: string}}]\n    W{i}:\n      anyOf: [{{$ref: '#/components/schemas/U{next}'}}, {{type: integer}}]\n"
            );
        }
        yaml.push_str("    U40: {type: object, required: [a], properties: {a: {type: integer}}}\n");
        assert_eq!(shapes(&run(&schemas(&yaml)), "U0"), ["a -> a"]);
    }

    /// The normalizer rejects this spec (`E-UNION-CYCLE`) but still builds
    /// its IR.
    #[test]
    fn object_shapes_of_linked_unions_visit_each_type_once() {
        use std::fmt::Write as _;
        let mut yaml = String::new();
        for i in 0..14 {
            let others: String = (0..14)
                .filter(|j| *j != i)
                .map(|j| format!("{{$ref: '#/components/schemas/U{j}'}}, "))
                .collect();
            let _ = write!(
                yaml,
                "    U{i}:\n      anyOf: [{others}{{type: object, required: [k{i}], properties: {{k{i}: {{type: integer}}}}}}]\n"
            );
        }
        assert_eq!(shapes(&run(&schemas(&yaml)), "U0").len(), 14);
    }

    #[test]
    fn only_unions_of_several_object_variants_need_best_fit() {
        use geirs_core::{TypeKind, variant_shapes};
        let out = run(&schemas(&format!(
            "{OVERLAP}    One:\n      anyOf: [{{type: string}}, {{$ref: '#/components/schemas/S'}}]\n    Two:\n      anyOf: [{{$ref: '#/components/schemas/S'}}, {{type: string}}, {{type: object, additionalProperties: true}}]\n"
        )));
        let counts = |id: &str| match &out.ir.types[id].kind {
            TypeKind::UntaggedUnion(u) => variant_shapes(&out.ir, u, &|_| false)
                .map(|v| v.iter().map(Vec::len).collect::<Vec<_>>()),
            other => panic!("{other:?}"),
        };
        assert_eq!(counts("One"), None);
        assert_eq!(counts("Two"), Some(vec![1, 0, 1]));
    }

    #[test]
    fn a_replaced_type_knows_every_key_and_needs_none() {
        use geirs_core::{TypeKind, TypeRef, variant_shapes};
        let out = run(&schemas(&format!(
            "{OVERLAP}    Pair:\n      anyOf: [{{$ref: '#/components/schemas/D'}}, {{$ref: '#/components/schemas/Other'}}]\n    Tagged:\n      oneOf:\n        - {{type: object, required: [kind, x], properties: {{kind: {{const: x}}, x: {{type: integer}}}}}}\n        - {{type: object, required: [kind], properties: {{kind: {{const: y}}, y: {{type: integer}}}}}}\n"
        )));
        let replaced = |t: &TypeRef| matches!(t, TypeRef::Named { id } if id.as_str() == "D" || id.as_str().starts_with("TaggedX"));
        let TypeKind::UntaggedUnion(u) = &out.ir.types["Pair"].kind else {
            panic!("Pair is not untagged");
        };
        let all = |v: &[geirs_core::ObjectShape]| {
            v.iter()
                .map(|s| (s.required.len(), s.known == geirs_core::KnownKeys::All))
                .collect::<Vec<_>>()
        };
        let pair = variant_shapes(&out.ir, u, &replaced).unwrap();
        assert_eq!(all(&pair[0]), [(0, true)]);
        assert_eq!(all(&pair[1]), [(1, false)]);
        // A replaced payload of an internally tagged union still needs its tag.
        let tagged = geirs_core::object_shapes_with(&out.ir, &TypeRef::named("Tagged"), &replaced);
        assert_eq!(all(&tagged), [(1, true), (1, false)], "{tagged:?}");
    }

    fn union_cycles(out: &crate::Output) -> Vec<(&str, &str)> {
        out.diagnostics
            .iter()
            .filter(|d| d.code == "E-UNION-CYCLE")
            .map(|d| (d.location.as_deref().unwrap(), d.message.as_str()))
            .collect()
    }

    const LEAF: &str = "{type: object, required: [leaf], properties: {leaf: {type: integer}}}";

    #[test]
    fn a_union_that_contains_itself_directly_is_an_error() {
        for (schemas_of, path) in [
            (
                "    U: {anyOf: [LEAF, {$ref: '#/components/schemas/U'}]}\n",
                "`U` -> `U`",
            ),
            (
                "    U: {anyOf: [LEAF, {$ref: '#/components/schemas/V'}]}\n    V: {anyOf: [{$ref: '#/components/schemas/U'}, {type: string}]}\n",
                "`U` -> `V` -> `U`",
            ),
            (
                "    U: {anyOf: [LEAF, {$ref: '#/components/schemas/A'}]}\n    A: {allOf: [{$ref: '#/components/schemas/U'}]}\n",
                "`U` -> `A` -> `U`",
            ),
            (
                "    U: {anyOf: [LEAF, {type: string}, {$ref: '#/components/schemas/N'}]}\n    N: {anyOf: [{$ref: '#/components/schemas/U'}, {type: 'null'}]}\n",
                "`U` -> `N` -> `U`",
            ),
            (
                "    Before: {allOf: [{$ref: '#/components/schemas/U'}]}\n    U: {anyOf: [LEAF, {$ref: '#/components/schemas/Before'}]}\n",
                "`U` -> `Before` -> `U`",
            ),
        ] {
            let out = run(&schemas(&schemas_of.replace("LEAF", LEAF)));
            let found = union_cycles(&out);
            assert_eq!(found.len(), 1, "{schemas_of}: {:?}", out.diagnostics);
            assert_eq!(found[0].0, "#/components/schemas/U");
            assert!(found[0].1.contains(path), "{}", found[0].1);
        }
    }

    /// Each union on a cycle is named by an error, without one error per
    /// union of the same cycle. A union that only leads to a cycle is fine.
    #[test]
    fn every_union_on_a_direct_cycle_is_named() {
        let out = run(&schemas(
            "    Outside: {anyOf: [{type: string}, {$ref: '#/components/schemas/A'}]}\n    A: {anyOf: [{type: string}, {$ref: '#/components/schemas/B'}, {$ref: '#/components/schemas/C'}]}\n    B: {anyOf: [{type: integer}, {$ref: '#/components/schemas/A'}]}\n    C: {anyOf: [{type: boolean}, {$ref: '#/components/schemas/A'}]}\n",
        ));
        let found = union_cycles(&out);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].0, "#/components/schemas/A");
        assert!(found[0].1.contains("`A` -> `B` -> `A`"), "{found:?}");
        assert_eq!(found[1].0, "#/components/schemas/C");
        assert!(found[1].1.contains("`C` -> `A` -> `C`"), "{found:?}");
    }

    #[test]
    fn a_cycle_that_reads_part_of_the_value_is_valid() {
        for (kind, spec) in [
            (
                "property",
                "    U: {anyOf: [{type: string}, {type: object, properties: {u: {$ref: '#/components/schemas/U'}}}]}\n",
            ),
            (
                "additional properties",
                "    U: {anyOf: [{type: string}, {type: object, properties: {a: {type: string}}, additionalProperties: {$ref: '#/components/schemas/U'}}]}\n",
            ),
            (
                "array",
                "    U: {anyOf: [{type: string}, {type: array, items: {$ref: '#/components/schemas/U'}}]}\n",
            ),
            (
                "array behind an alias",
                "    U: {anyOf: [{type: string}, {$ref: '#/components/schemas/L'}]}\n    L: {type: array, items: {$ref: '#/components/schemas/U'}}\n",
            ),
            (
                "map",
                "    U: {anyOf: [{type: string}, {type: object, additionalProperties: {$ref: '#/components/schemas/U'}}]}\n",
            ),
            (
                "external tag",
                "    U:\n      oneOf:\n        - {type: object, required: [x], properties: {x: {type: integer}}, additionalProperties: false}\n        - {type: object, required: [y], properties: {y: {$ref: '#/components/schemas/U'}}, additionalProperties: false}\n",
            ),
            (
                "adjacent tag",
                "    U:\n      oneOf:\n        - {type: object, required: [t, c], properties: {t: {const: s}, c: {type: string}}}\n        - {type: object, required: [t, c], properties: {t: {const: u}, c: {$ref: '#/components/schemas/U'}}}\n",
            ),
        ] {
            let out = run(&schemas(spec));
            assert!(
                !out.diagnostics.has_errors(),
                "{kind}: {:?}",
                out.diagnostics
            );
            assert!(
                !out.ir.types["U"].recursive_via.is_empty(),
                "{kind} is not recursive"
            );
        }
    }

    #[test]
    fn valid_ir_has_no_findings() {
        let out = run(&schemas(
            "    A:\n      type: object\n      properties:\n        b: {type: array, items: {type: [string, 'null']}}\n",
        ));
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    }
}
