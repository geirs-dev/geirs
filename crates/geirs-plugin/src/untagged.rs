//! The decode plan of an untagged union: what every model backend decides
//! the same way before it spells a decoder (`docs/ir.md` §7, ADR
//! `normalize-union-classification`).
//!
//! Per variant, the JSON kinds it accepts and the object shapes that score
//! it; for the union, whether the keys decide the order (best fit). A
//! backend calls [`crate::EmitCtx::untagged_plan`] once per union and only
//! spells the plan in its language.

use geirs_core::{
    Ir, ObjectShape, ShapeKeys, TypeRef, UntaggedUnionDef, UntaggedVariant, WireKeys,
    object_shapes_in,
};

use crate::json_kinds::{JsonKinds, json_kinds};

/// The documentation sentence of a union that decodes by best fit.
pub const BEST_FIT_DOC: &str = "Untagged: decoding keeps the variant that fits and knows the most of the object's keys, the first of equal ones.";

/// The documentation sentence of a union that tries its variants in order.
pub const IN_ORDER_DOC: &str =
    "Untagged: decoding tries each variant in order and keeps the first that fits.";

/// How to decode an untagged union.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UntaggedPlan {
    /// One per variant, in order.
    pub variants: Vec<PlannedVariant>,
    /// The keys decide the order: more than one variant can be an object.
    /// When `false`, a decoder tries the variants in order.
    pub best_fit: bool,
}

impl UntaggedPlan {
    /// [`BEST_FIT_DOC`] or [`IN_ORDER_DOC`].
    pub fn doc(&self) -> &'static str {
        if self.best_fit {
            BEST_FIT_DOC
        } else {
            IN_ORDER_DOC
        }
    }
}

/// One variant of an [`UntaggedPlan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedVariant {
    /// The JSON kinds a value of the variant can have; [`JsonKinds::ANY`]
    /// for a type the target replaces.
    pub kinds: JsonKinds,
    /// The shapes that score the variant. Empty when the union is not
    /// best fit, and for a variant that is never an object.
    pub shapes: Vec<ObjectShape>,
}

/// What differs between backends.
#[derive(Clone, Copy)]
#[allow(missing_debug_implementations)] // holds trait objects
pub struct PlanOptions<'a> {
    /// How the backend writes raw binary data in JSON: [`JsonKinds::ARRAY`]
    /// (Rust's `Vec<u8>`) or [`JsonKinds::STRING`] (base64 text).
    pub binary: JsonKinds,
    /// The keys the shapes name; [`WireKeys`] by default.
    pub keys: &'a dyn ShapeKeys,
    /// The key under which the language merges equal members of a union
    /// (pydantic's `|` keeps one of each Python type). Object variants with
    /// the same key count once toward best fit. `None`: no merging.
    pub merged: Option<&'a dyn Fn(&UntaggedVariant) -> String>,
}

impl Default for PlanOptions<'_> {
    fn default() -> Self {
        Self::with_binary(JsonKinds::STRING)
    }
}

impl PlanOptions<'_> {
    /// Wire keys, no merging, and raw binary data written as `binary`.
    pub fn with_binary(binary: JsonKinds) -> Self {
        PlanOptions {
            binary,
            keys: &WireKeys,
            merged: None,
        }
    }
}

/// The plan of `u`. `replaced` says whether a `[targets.types]` entry
/// replaces a type node (it then knows every key and needs none);
/// `overridden` whether an override reaches a type (it can then be any
/// kind).
pub fn untagged_plan(
    ir: &Ir,
    u: &UntaggedUnionDef,
    replaced: &dyn Fn(&TypeRef) -> bool,
    overridden: &dyn Fn(&TypeRef) -> bool,
    options: &PlanOptions,
) -> UntaggedPlan {
    let shapes: Vec<Vec<ObjectShape>> = u
        .variants
        .iter()
        .map(|v| object_shapes_in(ir, &v.ty, replaced, options.keys))
        .collect();
    let objects: Vec<&UntaggedVariant> = u
        .variants
        .iter()
        .zip(&shapes)
        .filter(|(_, s)| !s.is_empty())
        .map(|(v, _)| v)
        .collect();
    let best_fit = match options.merged {
        Some(key) => {
            let mut keys: Vec<String> = objects.iter().map(|v| key(v)).collect();
            keys.sort_unstable();
            keys.dedup();
            keys.len() > 1
        }
        None => objects.len() > 1,
    };
    let variants = u
        .variants
        .iter()
        .zip(shapes)
        .map(|(v, shapes)| PlannedVariant {
            kinds: json_kinds(ir, &v.ty, options.binary, overridden),
            shapes: if best_fit { shapes } else { Vec::new() },
        })
        .collect();
    UntaggedPlan { variants, best_fit }
}

#[cfg(test)]
mod tests {
    use geirs_core::{KnownKeys, StructDef, TaggedUnionDef, TypeKind, UnionVariant};
    use indexmap::IndexSet;

    use super::*;
    use crate::json_kinds::JsonKind;

    fn ir(schemas: &str) -> Ir {
        let spec = format!(
            "openapi: 3.1.0\ninfo: {{title: t, version: '1'}}\npaths: {{}}\ncomponents:\n  schemas:\n{schemas}"
        );
        let loaded = geirs_openapi::load_bytes(spec.as_bytes(), Some(geirs_openapi::Format::Yaml));
        let doc = loaded.document.expect("spec loads");
        let out = geirs_normalize::normalize(&doc, &Default::default());
        assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
        out.ir
    }

    fn union<'a>(ir: &'a Ir, id: &str) -> &'a UntaggedUnionDef {
        match &ir.types[id].kind {
            TypeKind::UntaggedUnion(u) => u,
            other => panic!("{id} is {other:?}"),
        }
    }

    fn plan(ir: &Ir, id: &str, options: &PlanOptions) -> UntaggedPlan {
        untagged_plan(ir, union(ir, id), &|_| false, &|_| false, options)
    }

    fn keys(names: &[&str]) -> IndexSet<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    const OBJECTS: &str = "    A: {type: object, required: [a, c], properties: {a: {type: integer}, c: {type: integer}}}\n    B: {type: object, required: [b, c], properties: {b: {type: integer}, c: {type: integer}}}\n";

    #[test]
    fn one_object_variant_is_not_best_fit() {
        let ir = ir(&format!(
            "    None: {{anyOf: [{{type: string}}, {{type: integer}}]}}\n    One: {{anyOf: [{{type: string}}, {{$ref: '#/components/schemas/A'}}]}}\n{OBJECTS}"
        ));
        for id in ["None", "One"] {
            let p = plan(&ir, id, &PlanOptions::default());
            assert!(!p.best_fit, "{id}");
            assert!(p.variants.iter().all(|v| v.shapes.is_empty()), "{id}");
            assert_eq!(p.doc(), IN_ORDER_DOC);
        }
    }

    #[test]
    fn two_object_variants_are_best_fit() {
        let ir = ir(&format!(
            "    U: {{anyOf: [{{$ref: '#/components/schemas/A'}}, {{$ref: '#/components/schemas/B'}}, {{type: string}}]}}\n{OBJECTS}"
        ));
        let p = plan(&ir, "U", &PlanOptions::default());
        assert!(p.best_fit);
        assert_eq!(p.doc(), BEST_FIT_DOC);
        assert_eq!(p.variants[0].shapes[0].required, keys(&["a", "c"]));
        assert_eq!(p.variants[1].shapes[0].required, keys(&["b", "c"]));
        assert!(p.variants[2].shapes.is_empty());
        assert_eq!(p.variants[2].kinds, JsonKinds::STRING);
    }

    #[test]
    fn a_replaced_variant_knows_every_key_and_is_any_kind() {
        let ir = ir(&format!(
            "    U: {{anyOf: [{{$ref: '#/components/schemas/A'}}, {{$ref: '#/components/schemas/B'}}]}}\n{OBJECTS}"
        ));
        let is_b = |t: &TypeRef| t == &TypeRef::named("B");
        let p = untagged_plan(&ir, union(&ir, "U"), &is_b, &is_b, &PlanOptions::default());
        assert_eq!(p.variants[1].kinds, JsonKinds::ANY);
        assert_eq!(p.variants[1].shapes.len(), 1);
        assert!(p.variants[1].shapes[0].required.is_empty());
        assert_eq!(p.variants[1].shapes[0].known, KnownKeys::All);
    }

    #[test]
    fn binary_is_spelled_by_the_backend() {
        let ir = ir("    U: {anyOf: [{type: integer}, {type: string, format: binary}]}\n");
        let kinds = |binary| plan(&ir, "U", &PlanOptions::with_binary(binary)).variants[1].kinds;
        assert_eq!(kinds(JsonKinds::ARRAY), JsonKinds::ARRAY);
        assert_eq!(kinds(JsonKinds::STRING), JsonKinds::STRING);
    }

    #[test]
    fn kind_names_drop_integer_beside_number() {
        assert_eq!(
            (JsonKinds::NUMBER | JsonKinds::INTEGER).names(),
            [JsonKind::Number]
        );
        assert_eq!(JsonKinds::INTEGER.names(), [JsonKind::Integer]);
        assert!(JsonKinds::ANY.names().is_empty());
        assert_eq!(JsonKinds::NULL.names(), [JsonKind::Null]);
        assert_eq!(
            (JsonKinds::NULL | JsonKinds::OBJECT | JsonKinds::BOOLEAN).names(),
            [JsonKind::Boolean, JsonKind::Object, JsonKind::Null]
        );
    }

    #[test]
    fn merged_variants_count_once() {
        let ir = ir(&format!(
            "    Same: {{anyOf: [{{$ref: '#/components/schemas/A'}}, {{$ref: '#/components/schemas/A2'}}, {{type: integer}}]}}\n    Distinct: {{anyOf: [{{$ref: '#/components/schemas/A'}}, {{$ref: '#/components/schemas/B'}}]}}\n    A2: {{$ref: '#/components/schemas/A'}}\n{OBJECTS}"
        ));
        // Both object variants of `Same` are an `A` to the language.
        let key = |v: &UntaggedVariant| match &v.ty {
            TypeRef::Named { id } if id.as_str() == "A2" => "A".to_owned(),
            TypeRef::Named { id } => id.as_str().to_owned(),
            other => format!("{other:?}"),
        };
        let merged = PlanOptions {
            merged: Some(&key),
            ..PlanOptions::default()
        };
        assert!(plan(&ir, "Same", &PlanOptions::default()).best_fit);
        assert!(!plan(&ir, "Same", &merged).best_fit);
        assert!(plan(&ir, "Distinct", &merged).best_fit);
    }

    #[test]
    fn a_nested_internal_union_puts_the_outer_tag_in_its_shapes() {
        let ir = ir(
            "    U: {anyOf: [{$ref: '#/components/schemas/T'}, {$ref: '#/components/schemas/B'}]}\n    T:\n      oneOf:\n        - {type: object, required: [k, x], properties: {k: {const: one}, x: {type: integer}}}\n        - {type: object, required: [k], properties: {k: {const: two}}}\n    B: {type: object, required: [b], properties: {b: {type: integer}}}\n",
        );
        let p = plan(&ir, "U", &PlanOptions::default());
        let required: Vec<_> = p.variants[0].shapes.iter().map(|s| &s.required).collect();
        assert_eq!(required, [&keys(&["k", "x"]), &keys(&["k"])]);
    }

    /// Prefixes every key, to show the walk asks `keys` for each of them.
    struct Renamed;

    impl ShapeKeys for Renamed {
        fn object(&self, _: &Ir, s: &StructDef) -> (Vec<String>, Option<Vec<String>>) {
            let names: Vec<String> = s
                .fields
                .iter()
                .map(|f| format!("r.{}", f.wire_name))
                .collect();
            (names.clone(), Some(names))
        }

        fn internal_tag(&self, tag: &str) -> String {
            format!("r.{tag}")
        }

        fn variant(&self, _: &TaggedUnionDef, v: &UnionVariant) -> (Vec<String>, Vec<String>) {
            let k = vec![format!("r.{}", v.tag_value)];
            (k.clone(), k)
        }

        fn open(&self, _: &TaggedUnionDef) -> (Vec<String>, Option<Vec<String>>) {
            (vec!["r.$unknown".to_owned()], None)
        }
    }

    #[test]
    fn the_key_namespace_names_every_key() {
        let ir = ir(
            "    U: {anyOf: [{$ref: '#/components/schemas/S'}, {$ref: '#/components/schemas/I'}, {$ref: '#/components/schemas/E'}]}\n    S: {type: object, required: [s], properties: {s: {type: integer}}}\n    I:\n      x-geirs-open: true\n      oneOf:\n        - {type: object, required: [k, x], properties: {k: {const: one}, x: {type: integer}, y: {type: integer}}}\n        - {type: object, required: [k], properties: {k: {const: two}}}\n    E:\n      oneOf:\n        - {type: object, required: [ext], properties: {ext: {type: integer}}, additionalProperties: false}\n        - {type: object, required: [other], properties: {other: {type: string}}, additionalProperties: false}\n",
        );
        let options = PlanOptions {
            keys: &Renamed,
            ..PlanOptions::default()
        };
        let p = plan(&ir, "U", &options);
        let required = |i: usize| -> Vec<Vec<String>> {
            p.variants[i]
                .shapes
                .iter()
                .map(|s| s.required.iter().cloned().collect())
                .collect()
        };
        assert_eq!(required(0), [vec!["r.s".to_owned()]]);
        assert_eq!(
            required(1),
            [
                vec!["r.k".to_owned(), "r.x".to_owned(), "r.y".to_owned()],
                vec!["r.two".to_owned()],
                vec!["r.$unknown".to_owned()],
            ]
        );
        assert_eq!(
            required(2),
            [vec!["r.ext".to_owned()], vec!["r.other".to_owned()]]
        );
    }
}
