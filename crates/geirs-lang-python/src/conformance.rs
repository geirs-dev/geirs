//! The Python conformance runner (`docs/conformance.md` §3) for the
//! `httpx2` transport: one script ([`RUNNER`]) plus, per spec, a dispatch
//! file ([`dispatch`]) that says which client method serves each operation
//! and how scenario inputs map to its arguments.
//!
//! ```text
//! <work>/<package>/src/             the generated package (models + client)
//! <work>/<package>-conformance/
//!     dispatch.json                 from `dispatch`
//!     scenarios.json                the spec's `ScenarioFile` as JSON
//! python run.py <mock> <src> <dispatch.json> <scenarios.json> [more triples...]
//! ```
//!
//! The dispatch is built from the transport's own plan
//! (`transports::plan`), so it names exactly the methods and
//! arguments the client defines. Values are converted by type inference: the
//! runner reads each method's annotations (`typing.get_type_hints`, keys of
//! a `**params: Unpack[TypedDict]` included) and validates the scenario's
//! JSON into them, like the Rust runner's `serde_json::from_value`. Every
//! scenario runs with the blocking `Client` and with the `AsyncClient`.
//!
//! With the `dataclasses` models ([`dispatch_for`]), the dispatch also holds
//! the decoder expression of every input (`"decoder"`: a parameter, the
//! body, a part, a form field), evaluated in the package's `models` module,
//! and the runner re-encodes results with `_model_runtime.encode_json`: it then
//! needs no third-party package besides httpx2.

use geirs_core::{BodyKind, Ir, Presence, SecurityKind, TypeKind};
use geirs_plugin::Naming;
use serde_json::{Value, json};

use crate::PythonNaming;
use crate::transports::plan::{Source, StreamKind, is_bytes, part_item, plan_all, scheme_names};

/// The runner script (`run.py`), the same for every spec.
pub const RUNNER: &str = include_str!("conformance_runner.py.txt");

/// The dispatch file of a spec whose client is the package `package`
/// (`pydantic2` models). `modes` lists the clients to run (`false`:
/// `Client`, `true`: `AsyncClient`).
pub fn dispatch(ir: &Ir, spec: &str, package: &str, modes: &[bool]) -> Value {
    dispatch_for(ir, spec, package, modes, "pydantic2")
}

/// [`dispatch`] for a package generated with the model backend `models`.
pub fn dispatch_for(ir: &Ir, spec: &str, package: &str, modes: &[bool], models: &str) -> Value {
    let naming = PythonNaming;
    let dataclasses = models == crate::dataclasses::ID;
    // The decoder of a value of `ty` (dataclasses only).
    let decoder = |ty: &geirs_core::TypeRef| -> Value {
        if dataclasses {
            json!(crate::dataclasses::codec::decoder_for_ir(ir, ty, ""))
        } else {
            Value::Null
        }
    };
    let plans = plan_all(ir, &naming);
    let mut methods = Vec::new();
    for plan in &plans {
        for (i, m) in plan.methods.iter().enumerate() {
            let mut params = serde_json::Map::new();
            let mut decoders = serde_json::Map::new();
            for input in &m.inputs {
                if let Source::Param(p) = input.source {
                    params.insert(p.wire_name.clone(), json!(input.name));
                    decoders.insert(input.name.clone(), decoder(&p.ty));
                }
            }
            let body = m.content.map(|c| match &c.kind {
                BodyKind::Json { ty, nullable } => {
                    let ty = if *nullable {
                        geirs_core::TypeRef::nullable(ty.clone())
                    } else {
                        ty.clone()
                    };
                    json!({"kind": "json", "arg": "body", "decoder": decoder(&ty)})
                }
                BodyKind::Text => json!({"kind": "text", "arg": "body"}),
                BodyKind::Binary => json!({"kind": "bytes", "arg": "body"}),
                BodyKind::Multipart { id: Some(id), .. }
                | BodyKind::FormUrlEncoded { id: Some(id), .. } => {
                    let fields: Vec<Value> = match ir.types.get(id).map(|d| &d.kind) {
                        Some(TypeKind::Struct(s)) => s
                            .fields
                            .iter()
                            .map(|f| {
                                let (item, array) = match &f.ty {
                                    geirs_core::TypeRef::Array { items } => (items.as_ref(), true),
                                    other => (other, false),
                                };
                                json!({
                                    "wire": f.wire_name,
                                    "name": naming.field_name(&f.name),
                                    "file": is_bytes(item),
                                    "array": array,
                                    "required": f.presence == Presence::Required,
                                    "decoder": decoder(item),
                                })
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                    json!({"kind": "form", "arg": "form", "fields": fields})
                }
                BodyKind::Multipart { .. } | BodyKind::FormUrlEncoded { .. } => {
                    let parts: Vec<Value> = m
                        .inputs
                        .iter()
                        .filter_map(|input| match input.source {
                            Source::Part(p) => {
                                let (item, array) = part_item(p);
                                Some(json!({
                                    "wire": p.wire_name,
                                    "arg": input.name,
                                    "file": is_bytes(item),
                                    "array": array,
                                    "decoder": decoder(item),
                                }))
                            }
                            _ => None,
                        })
                        .collect();
                    json!({"kind": "parts", "parts": parts})
                }
            });
            let mut variants = vec![(m.name.clone(), &plan.response, false)];
            if let Some(alt) = &plan.stream {
                variants.push((alt.names[i].clone(), &alt.response, true));
            }
            for (name, response, alternative) in variants {
                methods.push(json!({
                    "operation": plan.op.id,
                    "content_type": m.content.map(|c| c.content_type.clone()),
                    "first": i == 0,
                    "alternative": alternative,
                    "method": name,
                    "params": params,
                    "decoders": decoders,
                    "body": body,
                    "headers": response.headers,
                    "stream": response.stream.as_ref().map(|s| json!({
                        "kind": if s.kind == StreamKind::Sse { "sse" } else { "lines" },
                        "text": s.item_type().is_none(),
                    })),
                }));
            }
        }
    }
    let mut auth = serde_json::Map::new();
    for (id, key) in scheme_names(ir, &naming, &plans) {
        let basic = ir
            .security_schemes
            .iter()
            .any(|s| s.id.as_str() == id && matches!(s.kind, SecurityKind::HttpBasic));
        auth.insert(id, json!({"key": key, "basic": basic}));
    }
    json!({
        "spec": spec,
        "package": package,
        "models": models,
        "modes": modes,
        "methods": methods,
        "auth": auth,
    })
}
