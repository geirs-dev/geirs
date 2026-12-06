//! Parameters that `$ref` an alias have the wire shape and features of the
//! type behind the alias.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::{Feature, Ir, ParamShape, param_shape};
use geirs_normalize::normalize;

const SCHEMAS: &str = "    Tags: {type: array, items: {type: string}}
    Dict: {type: object, additionalProperties: {type: string}}
    Thing: {type: object, properties: {a: {type: string}}}
    Chain: {$ref: '#/components/schemas/Tags', description: chained}
";

fn lower(param: &str) -> (Ir, geirs_core::Diagnostics) {
    let spec = format!(
        "openapi: 3.1.0\ninfo: {{title: t, version: '1'}}\npaths:\n  /x:\n    get:\n      operationId: op\n      parameters:\n        - {{name: q, in: query, {param}}}\n      responses: {{'204': {{description: ok}}}}\ncomponents:\n  schemas:\n{SCHEMAS}"
    );
    let loaded = geirs_openapi::load_bytes(spec.as_bytes(), Some(geirs_openapi::Format::Yaml));
    let out = normalize(&loaded.document.expect("spec loads"), &Default::default());
    (out.ir, out.diagnostics)
}

fn features(ir: &Ir) -> (bool, bool) {
    let set = ir.features();
    (
        set.contains(Feature::ArrayParams),
        set.contains(Feature::ObjectParams),
    )
}

#[test]
fn an_aliased_array_is_an_array_param() {
    for schema in [
        "{type: array, items: {type: string}}",
        "{$ref: '#/components/schemas/Tags'}",
        "{$ref: '#/components/schemas/Chain'}",
    ] {
        let (ir, diags) = lower(&format!("schema: {schema}"));
        assert!(!diags.has_errors(), "{schema}: {diags:?}");
        assert_eq!(features(&ir), (true, false), "{schema}");
        assert!(matches!(
            param_shape(&ir, &ir.operations[0].params[0].ty),
            ParamShape::Array(_)
        ));
    }
}

#[test]
fn aliased_and_inline_objects_are_object_params() {
    for schema in [
        "{type: object, additionalProperties: {type: string}}",
        "{$ref: '#/components/schemas/Dict'}",
        "{$ref: '#/components/schemas/Thing'}",
    ] {
        let (ir, diags) = lower(&format!("schema: {schema}"));
        assert!(!diags.has_errors(), "{schema}: {diags:?}");
        assert_eq!(features(&ir), (false, true), "{schema}");
    }
}

#[test]
fn deep_object_accepts_an_alias_of_an_object() {
    for target in ["Dict", "Thing"] {
        let (ir, diags) = lower(&format!(
            "style: deepObject, schema: {{$ref: '#/components/schemas/{target}'}}"
        ));
        assert!(!diags.has_errors(), "{target}: {diags:?}");
        assert!(features(&ir).1);
    }
}

#[test]
fn deep_object_rejects_an_alias_of_an_array() {
    let (_, diags) = lower("style: deepObject, schema: {$ref: '#/components/schemas/Tags'}");
    assert!(diags.has_errors());
    let d = diags.iter().find(|d| d.code == "E-PARAM-INVALID").unwrap();
    assert!(d.message.contains("`deepObject` parameter `q`"), "{d:?}");
}
