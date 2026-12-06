//! Pass 2: nullability folding.
//!
//! Every way a spec says "or null" becomes a single flag, and the schema
//! left behind no longer mentions `null`:
//!
//! | Spec | Folded |
//! |---|---|
//! | `type: [X, "null"]` (3.1) | `type: X`, nullable |
//! | `nullable: true` (3.0) | nullable |
//! | `enum: [a, b, null]` | `enum: [a, b]`, nullable |
//! | `oneOf`/`anyOf: [{type: null}, X]` (any order) | `X` (annotations of the wrapper kept), nullable |
//! | `oneOf`/`anyOf: [{type: null}, X, Y]` | `oneOf: [X, Y]`, nullable |
//! | `allOf: [$ref] + nullable: true` | the `$ref`, nullable (the `allOf` is unwrapped by pass 3) |
//! | `type: "null"` alone | `any`, nullable (`W-SCHEMA-NULL-ONLY`) |
//!
//! The flag ends up on the use site (`Field::nullable`, `Param::nullable`,
//! a body's `nullable`, or `TypeRef::Nullable` in nested positions); type
//! definitions are never nullable. A `$ref` to a component that is itself
//! nullable makes the use site nullable ([`is_nullable`]).

use geirs_core::diag::codes;
use geirs_openapi::{Schema, SchemaType};
use serde_json::Value;

use crate::context::Ctx;
use crate::report::UnionClass;
use crate::resolve;

/// A schema with `null` folded away.
#[derive(Debug, Clone)]
pub(crate) struct Folded {
    pub schema: Schema,
    pub nullable: bool,
    /// Only `null` was allowed.
    pub null_only: bool,
}

/// Folds nullability out of `s`. Records `oneOf`/`anyOf` null wrappers in
/// the report.
pub(crate) fn fold(ctx: &mut Ctx<'_>, s: &Schema) -> Folded {
    let mut schema = s.clone();
    let mut nullable = false;
    loop {
        let mut changed = false;
        if schema.nullable {
            schema.nullable = false;
            nullable = true;
        }
        if schema.types.contains(&SchemaType::Null) {
            let only_null = schema.types.len() == 1;
            schema.types.retain(|t| *t != SchemaType::Null);
            nullable = true;
            if only_null && schema.is_empty() {
                return null_only(ctx, s, schema);
            }
        }
        if let Some(values) = &mut schema.enum_values
            && values.iter().any(Value::is_null)
        {
            values.retain(|v| !v.is_null());
            nullable = true;
            if values.is_empty() {
                schema.enum_values = None;
                if schema.is_empty() {
                    return null_only(ctx, s, schema);
                }
            }
        }
        if schema.const_value.as_ref().is_some_and(Value::is_null) {
            schema.const_value = None;
            return null_only(ctx, s, schema);
        }
        for is_one_of in [true, false] {
            let list = if is_one_of {
                schema.one_of.take()
            } else {
                schema.any_of.take()
            };
            let Some(mut members) = list else {
                continue;
            };
            let before = members.len();
            members.retain(|m| !m.is_null_only());
            if members.len() == before {
                restore(&mut schema, is_one_of, members);
                continue;
            }
            nullable = true;
            let union_pointer = schema.pointer.clone();
            if members.len() == 1 && !has_other_structure(&schema) {
                ctx.report
                    .unions
                    .entry(union_pointer)
                    .or_insert(UnionClass::Nullable);
                let member = members.remove(0);
                schema = merge_wrapper(&schema, member);
                changed = true;
            } else if members.is_empty() {
                return null_only(ctx, s, schema);
            } else {
                restore(&mut schema, is_one_of, members);
            }
        }
        if !changed {
            break;
        }
    }
    Folded {
        schema,
        nullable,
        null_only: false,
    }
}

fn restore(schema: &mut Schema, is_one_of: bool, members: Vec<Schema>) {
    if is_one_of {
        schema.one_of = Some(members);
    } else {
        schema.any_of = Some(members);
    }
}

fn null_only(ctx: &mut Ctx<'_>, original: &Schema, mut schema: Schema) -> Folded {
    ctx.diags.emit(
        codes::W_SCHEMA_NULL_ONLY,
        &original.pointer,
        "this schema only allows `null`; it is mapped to a nullable `any`",
    );
    schema.types.clear();
    schema.one_of = None;
    schema.any_of = None;
    Folded {
        schema,
        nullable: true,
        null_only: true,
    }
}

/// Structural keywords other than `oneOf`/`anyOf`.
fn has_other_structure(s: &Schema) -> bool {
    s.reference.is_some()
        || !s.types.is_empty()
        || s.enum_values.is_some()
        || s.const_value.is_some()
        || !s.properties.is_empty()
        || s.has_open_keywords()
        || s.items.is_some()
        || s.prefix_items.is_some()
        || s.all_of.is_some()
        || s.one_of.is_some()
        || s.any_of.is_some()
}

/// The single non-null member of a wrapper, with the wrapper's annotations
/// taking precedence (they describe the use site).
pub(crate) fn merge_wrapper(wrapper: &Schema, mut member: Schema) -> Schema {
    member.title = wrapper.title.clone().or(member.title);
    member.description = wrapper.description.clone().or(member.description);
    member.default = wrapper.default.clone().or(member.default);
    member.deprecated |= wrapper.deprecated;
    member.read_only |= wrapper.read_only;
    member.write_only |= wrapper.write_only;
    let mut examples = wrapper.examples.clone();
    examples.extend(member.examples);
    member.examples = examples;
    for (k, v) in &wrapper.extensions {
        member.extensions.insert(k.clone(), v.clone());
    }
    crate::keywords::carry(&mut member, wrapper);
    member
}

/// Whether a value described by `s` may be `null`, following `$ref`s and
/// single-member `allOf` wrappers.
pub(crate) fn is_nullable(ctx: &mut Ctx<'_>, s: &Schema) -> bool {
    if let Some(&cached) = ctx.nullable_cache.get(&s.pointer) {
        return cached;
    }
    // Guard against `$ref` loops while computing.
    ctx.nullable_cache.insert(s.pointer.clone(), false);
    let folded = fold(ctx, s);
    let mut result = folded.nullable;
    if !result {
        let core = &folded.schema;
        if resolve::is_pure_ref(core) {
            if let Some(r) = resolve::resolve(ctx, core) {
                result = is_nullable(ctx, &r.schema);
            }
        } else if let Some(members) = &core.all_of
            && core.properties.is_empty()
            && members.len() == 1
        {
            let m = members[0].clone();
            result = is_nullable(ctx, &m);
        }
    }
    ctx.nullable_cache.insert(s.pointer.clone(), result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use geirs_openapi::load_bytes;

    fn with_schema(json: &str, f: impl FnOnce(&mut Ctx<'_>, &Schema)) {
        let spec = format!(
            r#"{{"openapi":"3.1.0","info":{{"title":"t","version":"1"}},"paths":{{}},
            "components":{{"schemas":{{"S":{json},"N":{{"type":["string","null"]}}}}}}}}"#
        );
        let out = load_bytes(spec.as_bytes(), None);
        let doc = out.document.unwrap();
        let mut ctx = Ctx::new(&doc);
        let s = doc.components.schemas["S"].clone();
        f(&mut ctx, &s);
    }

    #[test]
    fn type_array() {
        with_schema(r#"{"type":["integer","null"]}"#, |ctx, s| {
            let f = fold(ctx, s);
            assert!(f.nullable);
            assert_eq!(f.schema.types, [SchemaType::Integer]);
        });
    }

    #[test]
    fn openapi_30_flag_and_enum_null() {
        with_schema(r#"{"type":"string","enum":["a",null]}"#, |ctx, s| {
            let f = fold(ctx, s);
            assert!(f.nullable);
            assert_eq!(f.schema.enum_values.unwrap().len(), 1);
        });
    }

    #[test]
    fn one_of_wrapper_keeps_wrapper_annotations() {
        with_schema(
            r##"{"description":"outer","oneOf":[{"type":"null"},{"$ref":"#/components/schemas/N","description":"inner"}]}"##,
            |ctx, s| {
                let f = fold(ctx, s);
                assert!(f.nullable);
                assert_eq!(
                    f.schema.reference.as_deref(),
                    Some("#/components/schemas/N")
                );
                assert_eq!(f.schema.description.as_deref(), Some("outer"));
                assert_eq!(ctx.report.unions[&s.pointer], UnionClass::Nullable);
            },
        );
    }

    #[test]
    fn any_of_with_two_members_stays_a_union() {
        with_schema(
            r#"{"anyOf":[{"type":"string"},{"type":"integer"},{"type":"null"}]}"#,
            |ctx, s| {
                let f = fold(ctx, s);
                assert!(f.nullable);
                assert_eq!(f.schema.any_of.unwrap().len(), 2);
                assert!(ctx.report.unions.is_empty());
            },
        );
    }

    #[test]
    fn null_only_warns() {
        with_schema(r#"{"type":"null"}"#, |ctx, s| {
            let f = fold(ctx, s);
            assert!(f.null_only && f.nullable);
            assert_eq!(ctx.diags.0[0].code, "W-SCHEMA-NULL-ONLY");
        });
    }

    #[test]
    fn nullable_through_refs_and_allof() {
        with_schema(
            r##"{"allOf":[{"$ref":"#/components/schemas/N"}]}"##,
            |ctx, s| {
                assert!(is_nullable(ctx, s));
            },
        );
        with_schema(r#"{"type":"string"}"#, |ctx, s| {
            assert!(!is_nullable(ctx, s));
        });
    }
}
