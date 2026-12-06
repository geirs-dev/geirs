//! Tuples: `prefixItems`.
//!
//! A schema with `prefixItems` is a JSON array whose leading positions each
//! have their own type. The IR models it as [`TypeKind::Tuple`], a
//! fixed-length array of exactly N items: encoders write every position and
//! decoders reject any other length. Only the fixed-length form is
//! supported:
//!
//! * `items` must be absent, `false`, `true` or `{}`; `items: <schema>` is a
//!   variadic tail the IR cannot express (`E-SCHEMA-UNSUPPORTED`).
//! * `minItems > N` or `maxItems < N` can never match a tuple of N positions
//!   (`E-SCHEMA-UNSUPPORTED`).
//! * A schema that still allows other lengths (`minItems` absent or below N,
//!   or neither `items: false` nor `maxItems <= N`) is generated as a
//!   fixed-length tuple and reported with `W-TUPLE-LENGTH-FIXED`.

use geirs_core::diag::codes;
use geirs_core::{Name, TupleDef, TupleItem, TypeKind, TypeRef};
use geirs_openapi::Schema;

use crate::context::Ctx;
use crate::hoist::join;
use crate::lower::{Shape, constraints_of, doc_of, lower_use};

/// Lowers an array schema with `prefixItems`.
pub(crate) fn lower_tuple(ctx: &mut Ctx<'_>, core: &Schema, name_words: &[String]) -> Shape {
    let Some(prefix) = &core.prefix_items else {
        return Shape::Ref(TypeRef::array(TypeRef::json_value()));
    };
    let n = prefix.len() as u64;
    if n == 0 {
        ctx.diags.emit_hint(
            codes::E_SCHEMA_UNSUPPORTED,
            &core.pointer,
            "`prefixItems` must not be empty",
            "list at least one position, or describe the array with `items`",
        );
        return Shape::Ref(TypeRef::array(TypeRef::json_value()));
    }
    let hint = "use a fixed-length tuple (`prefixItems` with `minItems` and `maxItems` equal to the number of positions, or `items: false`)";
    if let Some(items) = &core.items
        && !is_open(items)
        && items.boolean != Some(false)
    {
        ctx.diags.emit_hint(
            codes::E_SCHEMA_UNSUPPORTED,
            &core.pointer,
            "`prefixItems` with an `items` schema is a variadic tuple; only fixed-length tuples are supported",
            hint,
        );
        return Shape::Ref(TypeRef::array(TypeRef::json_value()));
    }
    let c = &core.constraints;
    if let Some(max) = c.max_items
        && max < n
    {
        ctx.diags.emit_hint(
            codes::E_SCHEMA_UNSUPPORTED,
            &core.pointer,
            format!("`maxItems: {max}` is below the {n} positions of `prefixItems`"),
            hint,
        );
        return Shape::Ref(TypeRef::array(TypeRef::json_value()));
    }
    if let Some(min) = c.min_items
        && min > n
    {
        ctx.diags.emit_hint(
            codes::E_SCHEMA_UNSUPPORTED,
            &core.pointer,
            format!(
                "`minItems: {min}` is above the {n} positions of `prefixItems` (a variadic tail is not supported)"
            ),
            hint,
        );
        return Shape::Ref(TypeRef::array(TypeRef::json_value()));
    }
    let closed = core
        .items
        .as_ref()
        .is_some_and(|i| i.boolean == Some(false))
        || c.max_items.is_some_and(|m| m <= n);
    let required = c.min_items.is_some_and(|m| m >= n);
    if !closed || !required {
        ctx.diags.emit_hint(
            codes::W_TUPLE_LENGTH_FIXED,
            &core.pointer,
            format!(
                "generated as a fixed-length tuple of {n} required items; arrays of other lengths fail to decode"
            ),
            format!("add `minItems: {n}` and `items: false` (or `maxItems: {n}`)"),
        );
    }
    let mut items = Vec::with_capacity(prefix.len());
    for (i, s) in prefix.iter().enumerate() {
        let u = lower_use(
            ctx,
            s,
            &join(name_words, &["item".to_owned(), i.to_string()]),
        );
        items.push(TupleItem {
            name: Name::from_words(format!("item{i}"), vec!["item".to_owned(), i.to_string()]),
            doc: doc_of(&u.schema),
            constraints: constraints_of(&u.schema),
            source: s.pointer.clone(),
            ty: u.nested(),
        });
    }
    Shape::Def(TypeKind::Tuple(TupleDef { items }))
}

/// `true`, `{}`: no restriction on the rest of the array.
fn is_open(s: &Schema) -> bool {
    s.boolean == Some(true) || (s.boolean.is_none() && s.is_empty())
}

#[cfg(test)]
mod tests {
    use crate::test_util::{codes, run, schemas};
    use geirs_core::{Primitive, Slot, TypeKind, TypeRef};

    const CLOSED: &str = "    A:\n      type: array\n      prefixItems: [{type: number}, {type: string, title: Label, minLength: 1}]\n      items: false\n      minItems: 2\n";

    #[test]
    fn closed_tuple_has_no_diagnostics() {
        let out = run(&schemas(CLOSED));
        assert!(codes(&out).is_empty(), "{:?}", codes(&out));
        let TypeKind::Tuple(t) = &out.ir.types["A"].kind else {
            panic!()
        };
        assert_eq!(t.items.len(), 2);
        assert_eq!(t.items[0].name.snake(), "item_0");
        assert_eq!(t.items[1].name.pascal(), "Item1");
        assert_eq!(t.items[1].doc.summary.as_deref(), Some("Label"));
        assert_eq!(t.items[1].constraints.min_length, Some(1));
        assert_eq!(
            t.items[0].ty,
            TypeRef::Primitive(Primitive::Float { bits: 64 })
        );
        assert!(out.ir.features().contains(geirs_core::Feature::Tuples));
    }

    #[test]
    fn pydantic_form_has_no_diagnostics() {
        let out = run(&schemas(
            "    A: {type: array, prefixItems: [{type: string}, {type: integer}], minItems: 2, maxItems: 2}\n",
        ));
        assert!(codes(&out).is_empty(), "{:?}", codes(&out));
    }

    #[test]
    fn open_tuple_warns() {
        for body in [
            "    A: {type: array, prefixItems: [{type: string}]}\n",
            "    A: {type: array, prefixItems: [{type: string}], items: false}\n",
            "    A: {type: array, prefixItems: [{type: string}], minItems: 1}\n",
            "    A: {type: array, prefixItems: [{type: string}, {type: string}], minItems: 1, maxItems: 2}\n",
        ] {
            let out = run(&schemas(body));
            assert_eq!(codes(&out), ["W-TUPLE-LENGTH-FIXED"], "{body}");
            assert!(matches!(out.ir.types["A"].kind, TypeKind::Tuple(_)));
        }
    }

    #[test]
    fn variadic_and_impossible_lengths_are_errors() {
        for body in [
            "    A: {type: array, prefixItems: [{type: string}], items: {type: integer}}\n",
            "    A: {type: array, prefixItems: [{type: string}], maxItems: 0}\n",
            "    A: {type: array, prefixItems: [{type: string}], minItems: 2}\n",
        ] {
            let out = run(&schemas(body));
            assert_eq!(codes(&out), ["E-SCHEMA-UNSUPPORTED"], "{body}");
        }
    }

    #[test]
    fn open_items_schema_is_accepted() {
        let out = run(&schemas(
            "    A: {prefixItems: [{type: string}], items: {}, minItems: 1, maxItems: 1}\n    B: {prefixItems: [{type: string}], items: true, minItems: 1, maxItems: 1}\n",
        ));
        assert!(codes(&out).is_empty(), "{:?}", codes(&out));
    }

    #[test]
    fn nullable_position() {
        let out = run(&schemas(
            "    A: {type: array, prefixItems: [{type: [string, 'null']}, {type: integer}], items: false, minItems: 2}\n",
        ));
        let TypeKind::Tuple(t) = &out.ir.types["A"].kind else {
            panic!()
        };
        assert_eq!(t.items[0].ty, TypeRef::nullable(TypeRef::string()));
    }

    #[test]
    fn inline_object_position_is_hoisted() {
        let out = run(&schemas(
            "    P:\n      type: array\n      prefixItems:\n        - type: string\n        - {type: object, properties: {x: {type: integer}}}\n      items: false\n      minItems: 2\n",
        ));
        assert!(codes(&out).is_empty(), "{:?}", codes(&out));
        assert!(out.ir.types.contains_key("PItem1"));
        let TypeKind::Tuple(t) = &out.ir.types["P"].kind else {
            panic!()
        };
        assert_eq!(t.items[1].ty, TypeRef::named("PItem1"));
    }

    #[test]
    fn inline_tuple_in_a_property_is_hoisted() {
        let out = run(&schemas(
            "    O:\n      type: object\n      properties:\n        coords: {type: array, prefixItems: [{type: number}, {type: number}], items: false, minItems: 2}\n",
        ));
        assert!(codes(&out).is_empty(), "{:?}", codes(&out));
        assert!(matches!(out.ir.types["OCoords"].kind, TypeKind::Tuple(_)));
    }

    #[test]
    fn direct_recursion_is_an_error() {
        let out = run(&schemas(
            "    A: {type: array, prefixItems: [{type: string}, {$ref: '#/components/schemas/A'}], items: false, minItems: 2}\n",
        ));
        assert_eq!(codes(&out), ["E-SCHEMA-UNSUPPORTED"]);
        let via = &out.ir.types["A"].recursive_via;
        assert_eq!(via[0].slot, Slot::TupleItem { index: 1 });
    }

    #[test]
    fn recursion_through_an_array_is_fine() {
        let out = run(&schemas(
            "    A: {type: array, prefixItems: [{type: string}, {type: array, items: {$ref: '#/components/schemas/A'}}], items: false, minItems: 2}\n",
        ));
        assert!(codes(&out).is_empty(), "{:?}", codes(&out));
    }

    #[test]
    fn empty_prefix_items_is_a_user_facing_error() {
        let out = run(&schemas(
            "    A: {type: array, prefixItems: [], items: false}\n",
        ));
        let cs = codes(&out);
        assert!(!cs.is_empty(), "{cs:?}");
        assert!(!cs.contains(&"E-IR-INVALID"), "{cs:?}");
    }

    #[test]
    fn recursion_through_an_object_property_is_fine() {
        for required in ["", "required: [a], "] {
            let out = run(&schemas(&format!(
                "    A: {{type: array, prefixItems: [{{type: string}}, {{$ref: '#/components/schemas/B'}}], items: false, minItems: 2}}\n    B: {{type: object, {required}properties: {{a: {{$ref: '#/components/schemas/A'}}}}}}\n"
            )));
            assert!(codes(&out).is_empty(), "{:?}", codes(&out));
            let via = &out.ir.types["A"].recursive_via;
            assert_eq!(via[0].slot, Slot::TupleItem { index: 1 });
        }
    }

    #[test]
    fn recursion_only_through_tuple_positions_is_an_error() {
        let out = run(&schemas(
            "    A: {type: array, prefixItems: [{type: string}, {$ref: '#/components/schemas/B'}], items: false, minItems: 2}\n    B: {type: array, prefixItems: [{$ref: '#/components/schemas/A'}], items: false, minItems: 1}\n",
        ));
        assert_eq!(
            codes(&out),
            ["E-SCHEMA-UNSUPPORTED", "E-SCHEMA-UNSUPPORTED"]
        );
    }

    #[test]
    fn additional_items_stay_errors() {
        let out = run(&schemas(
            "    A: {type: array, prefixItems: [{type: string}], additionalItems: false, items: false, minItems: 1}\n",
        ));
        assert_eq!(codes(&out), ["E-SCHEMA-UNSUPPORTED"]);
    }
}
