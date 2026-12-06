//! Usage marking (end of pass 6): where values of each type travel.
//!
//! Computed on the filtered IR from what references each type:
//!
//! - `json`: reachable from a JSON request/response body, from a standalone
//!   schema, or from nothing at all (`keep_types`): JSON wire types.
//! - `form`: reachable from a multipart or form-urlencoded body (its schema
//!   or its parts).
//! - `param`: reachable from a parameter or a response header.
//!
//! Raw bytes ([`Primitive::Binary`], `format: binary`) inside a type used as
//! JSON, or as a JSON body itself, are reported as `W-BYTES-IN-JSON`: JSON
//! has no binary encoding, and generated codecs would disagree on one.

use std::collections::HashSet;

use geirs_core::diag::codes;
use geirs_core::{
    BodyKind, Diagnostics, EventData, Ir, Primitive, ResponseKind, TypeId, TypeKind, TypeRef,
    type_refs_of_type, walk_type_ref,
};

use crate::filter::closure;

fn ids_in(t: &TypeRef, out: &mut Vec<TypeId>) {
    walk_type_ref(t, &mut |r, _| {
        if let TypeRef::Named { id } = r {
            out.push(id.clone());
        }
    });
}

fn has_bytes(t: &TypeRef) -> bool {
    let mut found = false;
    walk_type_ref(t, &mut |r, _| {
        if matches!(r, TypeRef::Primitive(Primitive::Binary)) {
            found = true;
        }
    });
    found
}

/// Sets [`geirs_core::TypeDef::usage`] on every type and reports raw bytes in
/// JSON.
pub fn apply(ir: &mut Ir, diags: &mut Diagnostics) {
    let mut json = Vec::new();
    let mut form = Vec::new();
    let mut param = Vec::new();
    for op in &ir.operations {
        for p in &op.params {
            ids_in(&p.ty, &mut param);
        }
        if let Some(body) = &op.body {
            for c in &body.contents {
                match &c.kind {
                    BodyKind::Json { ty, .. } => {
                        ids_in(ty, &mut json);
                        if has_bytes(ty) {
                            diags.emit(
                                codes::W_BYTES_IN_JSON,
                                &op.source,
                                format!("the `{}` request body contains raw bytes", c.content_type),
                            );
                        }
                    }
                    BodyKind::Multipart { id, parts } | BodyKind::FormUrlEncoded { id, parts } => {
                        form.extend(id.iter().cloned());
                        for p in parts {
                            ids_in(&p.ty, &mut form);
                        }
                    }
                    BodyKind::Binary | BodyKind::Text => {}
                }
            }
        }
        for r in &op.responses {
            for c in &r.contents {
                let ty = match &c.kind {
                    ResponseKind::Json { ty, .. } => Some(ty),
                    ResponseKind::EventStream {
                        data: EventData::Json { ty, .. },
                        ..
                    } => Some(ty),
                    ResponseKind::JsonLines { item, .. } => Some(item),
                    _ => None,
                };
                if let Some(ty) = ty {
                    ids_in(ty, &mut json);
                    if has_bytes(ty) {
                        diags.emit(
                            codes::W_BYTES_IN_JSON,
                            &op.source,
                            format!("the `{}` response body contains raw bytes", c.content_type),
                        );
                    }
                }
            }
            for h in &r.headers {
                ids_in(&h.ty, &mut param);
            }
        }
    }
    let json = closure(ir, json);
    let form = closure(ir, form);
    let param = closure(ir, param);
    // Types no operation reaches (standalone schemas, keep_types, and what
    // they reference) are JSON wire types.
    let unreached: HashSet<TypeId> = ir
        .types
        .keys()
        .filter(|id| !json.contains(*id) && !form.contains(*id) && !param.contains(*id))
        .cloned()
        .collect();
    let unreached = closure(ir, unreached);
    for (id, def) in ir.types.iter_mut() {
        def.usage.json = json.contains(id) || unreached.contains(id);
        def.usage.form = form.contains(id);
        def.usage.param_or_header = param.contains(id);
    }
    for def in ir.types.values() {
        if !def.usage.json {
            continue;
        }
        if let TypeKind::Struct(s) = &def.kind {
            for f in &s.fields {
                if has_bytes(&f.ty) {
                    diags.emit_hint(
                        codes::W_BYTES_IN_JSON,
                        &f.source,
                        format!(
                            "field `{}` holds raw bytes (`format: binary`) but `{}` is sent as JSON",
                            f.wire_name, def.name.original
                        ),
                        "use `format: byte` (base64) for binary data inside JSON",
                    );
                }
            }
        }
        for (_, t) in type_refs_of_type(&def.kind) {
            if matches!(def.kind, TypeKind::Struct(_)) {
                break;
            }
            if has_bytes(t) {
                diags.emit_hint(
                    codes::W_BYTES_IN_JSON,
                    &def.source,
                    format!(
                        "`{}` holds raw bytes (`format: binary`) but is sent as JSON",
                        def.name.original
                    ),
                    "use `format: byte` (base64) for binary data inside JSON",
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::test_util::{codes, run};

    const SPEC: &str = "openapi: 3.1.0\ninfo: {title: t, version: '1'}\npaths:\n  /up:\n    post:\n      operationId: up\n      parameters:\n        - {name: mode, in: query, schema: {$ref: '#/components/schemas/Mode'}}\n      requestBody:\n        content:\n          multipart/form-data:\n            schema: {$ref: '#/components/schemas/Form'}\n      responses:\n        '200': {description: ok, content: {application/json: {schema: {$ref: '#/components/schemas/Out'}}}}\ncomponents:\n  schemas:\n    Mode: {type: string, enum: [a]}\n    Form: {type: object, properties: {file: {type: string, format: binary}, meta: {$ref: '#/components/schemas/Shared'}}}\n    Out: {type: object, properties: {shared: {$ref: '#/components/schemas/Shared'}, raw: {type: string, format: binary}}}\n    Shared: {type: object, properties: {x: {type: string}}}\n    Loose: {type: object, properties: {y: {type: string}}}\n";

    #[test]
    fn marks_usage_and_warns_on_bytes_in_json() {
        let out = run(SPEC);
        let u = |id: &str| out.ir.types[id].usage;
        assert!(u("Form").form && !u("Form").json);
        assert!(u("Out").json && !u("Out").form);
        assert!(u("Shared").json && u("Shared").form);
        assert!(u("Mode").param_or_header && !u("Mode").json);
        assert!(u("Loose").json, "standalone schemas are JSON wire types");
        assert_eq!(codes(&out), ["W-BYTES-IN-JSON"]);
        assert_eq!(
            out.diagnostics.0[0].location.as_deref(),
            Some("#/components/schemas/Out/properties/raw")
        );
    }
}
