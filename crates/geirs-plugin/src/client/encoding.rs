//! How a parameter value goes on the wire: which text it becomes, and which
//! of `style`, `explode` and `allowReserved` the runtime call for its
//! location and shape takes. A transport only spells the result.

use geirs_core::{Ir, Param, ParamLocation, ParamStyle, TypeRef};

use super::types::{ParamShape, shape_and_hops};

/// The planned wire encoding of one parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamEncoding<'a> {
    pub location: ParamLocation,
    pub value: ValueEncoding<'a>,
    pub args: WireArgs,
}

/// What the value is turned into before it is placed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueEncoding<'a> {
    /// One text: the parameter value itself.
    Text(TextForm),
    /// One text per array item.
    Items {
        /// The item type, without its outer `Nullable`.
        item: &'a TypeRef,
        /// Items may be null; a null item is left out.
        skip_null: bool,
        form: TextForm,
        /// Aliases between the parameter type and the array, for languages
        /// that wrap an alias in a type of its own.
        alias_hops: usize,
    },
    /// Key/value pairs taken from the JSON of the parameter value.
    Pairs,
}

/// How one value becomes text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextForm {
    /// The codec's text form (`encode_text`).
    Text,
    /// The codec's JSON (`encode_json`).
    Json,
}

/// The arguments the runtime call takes besides the name and value. `None`:
/// the call has no such argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireArgs {
    pub style: Option<ParamStyle>,
    pub explode: Option<bool>,
    pub allow_reserved: Option<bool>,
}

/// The wire encoding of `p`.
pub fn param_encoding<'a>(ir: &'a Ir, p: &'a Param) -> ParamEncoding<'a> {
    let (shape, hops) = shape_and_hops(ir, &p.ty);
    let value = match shape {
        ParamShape::Scalar => ValueEncoding::Text(TextForm::Text),
        ParamShape::Json => ValueEncoding::Text(TextForm::Json),
        ParamShape::Object => ValueEncoding::Pairs,
        ParamShape::Array(items) => {
            let (item, skip_null) = match items {
                TypeRef::Nullable { inner } => (inner.as_ref(), true),
                other => (other, false),
            };
            ValueEncoding::Items {
                item,
                skip_null,
                form: text_form(ir, item),
                alias_hops: hops,
            }
        }
    };
    let single = matches!(value, ValueEncoding::Text(_));
    let style = Some(p.style);
    let explode = Some(p.explode);
    let reserved = Some(p.allow_reserved);
    let args = match (p.location, single) {
        (ParamLocation::Path, true) => wire_args(style, None, None),
        (ParamLocation::Path, false) => wire_args(style, explode, None),
        (ParamLocation::Query, true) => wire_args(None, None, reserved),
        (ParamLocation::Query, false) => wire_args(style, explode, reserved),
        (ParamLocation::Header, _) if !matches!(value, ValueEncoding::Pairs) => {
            wire_args(None, None, None)
        }
        (ParamLocation::Header, _) => wire_args(None, explode, None),
        (ParamLocation::Cookie, true) => wire_args(None, None, None),
        (ParamLocation::Cookie, false) => wire_args(None, explode, None),
    };
    ParamEncoding {
        location: p.location,
        value,
        args,
    }
}

fn text_form(ir: &Ir, ty: &TypeRef) -> TextForm {
    match shape_and_hops(ir, ty).0 {
        ParamShape::Scalar => TextForm::Text,
        _ => TextForm::Json,
    }
}

fn wire_args(
    style: Option<ParamStyle>,
    explode: Option<bool>,
    allow_reserved: Option<bool>,
) -> WireArgs {
    WireArgs {
        style,
        explode,
        allow_reserved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The IR of a spec with one operation whose parameters are `params`
    /// (YAML list items) and whose component schemas are `schemas`.
    fn ir(params: &str, schemas: &str) -> Ir {
        let spec = format!(
            "openapi: 3.1.0\ninfo: {{title: t, version: '1'}}\npaths:\n  /x/{{p}}:\n    get:\n      operationId: op\n      parameters:\n{params}      responses: {{'204': {{description: ok}}}}\ncomponents:\n  schemas:\n    Unused: {{type: string}}\n{schemas}"
        );
        let loaded = geirs_openapi::load_bytes(spec.as_bytes(), Some(geirs_openapi::Format::Yaml));
        let doc = loaded.document.expect("spec loads");
        let out = geirs_normalize::normalize(&doc, &Default::default());
        assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
        out.ir
    }

    /// The path parameter `p` plus `extra`, a parameter named `q`.
    fn with_q(extra: &str, schemas: &str) -> Ir {
        ir(
            &format!(
                "        - {{name: p, in: path, required: true, schema: {{type: string}}}}\n        - {{name: q, {extra}}}\n"
            ),
            schemas,
        )
    }

    fn encoding<'a>(ir: &'a Ir, wire: &str) -> ParamEncoding<'a> {
        let p = ir.operations[0]
            .params
            .iter()
            .find(|p| p.wire_name == wire)
            .expect("param");
        param_encoding(ir, p)
    }

    fn value_of(extra: &str, schemas: &str) -> String {
        let ir = with_q(extra, schemas);
        format!("{:?}", encoding(&ir, "q").value)
    }

    #[test]
    fn scalars_and_enums_are_text() {
        let text = "Text(Text)";
        assert_eq!(value_of("in: query, schema: {type: integer}", ""), text);
        assert_eq!(
            value_of("in: query, schema: {type: [string, 'null']}", ""),
            text
        );
        assert_eq!(
            value_of(
                "in: query, schema: {$ref: '#/components/schemas/E'}",
                "    E: {type: string, enum: [a, b]}\n"
            ),
            text
        );
    }

    #[test]
    fn unions_and_any_values_are_json() {
        let json = "Text(Json)";
        assert_eq!(
            value_of(
                "in: query, schema: {oneOf: [{type: string}, {type: integer}]}",
                ""
            ),
            json
        );
        assert_eq!(value_of("in: query, schema: {}", ""), json);
    }

    #[test]
    fn maps_and_structs_are_pairs() {
        assert_eq!(
            value_of(
                "in: query, schema: {type: object, additionalProperties: {type: string}}",
                ""
            ),
            "Pairs"
        );
        assert_eq!(
            value_of(
                "in: query, schema: {$ref: '#/components/schemas/S'}",
                "    S: {type: object, properties: {a: {type: string}}}\n"
            ),
            "Pairs"
        );
    }

    #[test]
    fn aliases_to_a_map_are_pairs() {
        let ir = with_q(
            "in: query, style: deepObject, schema: {$ref: '#/components/schemas/D'}",
            "    D: {type: object, additionalProperties: {type: string}}\n",
        );
        assert_eq!(format!("{:?}", encoding(&ir, "q").value), "Pairs");
    }

    #[test]
    fn array_items_carry_their_text_form() {
        let ir = with_q(
            "in: query, schema: {type: array, items: {type: string}}",
            "",
        );
        let ValueEncoding::Items {
            item,
            skip_null,
            form,
            alias_hops,
        } = encoding(&ir, "q").value
        else {
            panic!("not items")
        };
        assert!(matches!(item, TypeRef::Primitive(_)));
        assert!(!skip_null);
        assert_eq!(form, TextForm::Text);
        assert_eq!(alias_hops, 0);

        let ir = with_q(
            "in: query, schema: {type: array, items: {type: object, properties: {a: {type: string}}}}",
            "",
        );
        let ValueEncoding::Items { form, .. } = encoding(&ir, "q").value else {
            panic!("not items")
        };
        assert_eq!(form, TextForm::Json);
    }

    #[test]
    fn null_items_are_skipped_and_unwrapped() {
        let ir = with_q(
            "in: query, schema: {type: array, items: {type: [integer, 'null']}}",
            "",
        );
        let ValueEncoding::Items {
            item, skip_null, ..
        } = encoding(&ir, "q").value
        else {
            panic!("not items")
        };
        assert!(skip_null);
        assert!(!matches!(item, TypeRef::Nullable { .. }));
    }

    #[test]
    fn aliases_to_an_array_are_counted() {
        let hops = |target: &str| {
            let ir = with_q(
                &format!("in: query, schema: {{$ref: '#/components/schemas/{target}'}}"),
                "    A: {type: array, items: {type: string}}\n    B: {$ref: '#/components/schemas/A', description: b}\n",
            );
            match encoding(&ir, "q").value {
                ValueEncoding::Items { alias_hops, .. } => alias_hops,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(hops("A"), 1);
        assert_eq!(hops("B"), 2);
    }

    #[test]
    fn each_call_takes_only_its_arguments() {
        fn args(location: &str, schema: &str) -> WireArgs {
            let extra = format!(
                "in: {location}, style: {style}, explode: true, schema: {schema}",
                style = if location == "query" || location == "cookie" {
                    "form"
                } else {
                    "simple"
                }
            );
            let extra = if location == "query" {
                format!("{extra}, allowReserved: true")
            } else {
                extra
            };
            let ir = if location == "path" {
                ir(
                    &format!("        - {{name: p, required: true, {extra}}}\n"),
                    "",
                )
            } else {
                with_q(&extra, "")
            };
            let wire = if location == "path" { "p" } else { "q" };
            encoding(&ir, wire).args
        }
        let scalar = "{type: string}";
        let array = "{type: array, items: {type: string}}";
        let object = "{type: object, additionalProperties: {type: string}}";
        let simple = Some(ParamStyle::Simple);
        let form = Some(ParamStyle::Form);
        let all = |s| wire_args(s, Some(true), Some(true));
        let cases = [
            ("path", scalar, wire_args(simple, None, None)),
            ("path", array, wire_args(simple, Some(true), None)),
            ("path", object, wire_args(simple, Some(true), None)),
            ("query", scalar, wire_args(None, None, Some(true))),
            ("query", array, all(form)),
            ("query", object, all(form)),
            ("header", scalar, wire_args(None, None, None)),
            ("header", array, wire_args(None, None, None)),
            ("header", object, wire_args(None, Some(true), None)),
            ("cookie", scalar, wire_args(None, None, None)),
            ("cookie", array, wire_args(None, Some(true), None)),
            ("cookie", object, wire_args(None, Some(true), None)),
        ];
        for (location, schema, want) in cases {
            assert_eq!(args(location, schema), want, "{location} {schema}");
        }
    }

    #[test]
    fn json_text_takes_scalar_arguments() {
        let ir = with_q(
            "in: query, allowReserved: true, schema: {oneOf: [{type: string}, {type: integer}]}",
            "",
        );
        assert_eq!(encoding(&ir, "q").args, wire_args(None, None, Some(true)));
    }
}
