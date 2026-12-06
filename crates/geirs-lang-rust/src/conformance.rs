//! The Rust conformance runner: a small binary crate that depends on a
//! generated client crate and runs the scenarios of a spec
//! (`docs/conformance.md` §3) against `geirs-mock`.
//!
//! ```text
//! <harness>/Cargo.toml     depends on the generated crate by path
//! <harness>/src/main.rs    one match arm per (operation, request content), from the plan
//! <harness> scenarios.json http://127.0.0.1:PORT
//!                          prints `FAIL <spec>/<scenario>: …` per failure, exits 1 on failure
//! ```
//!
//! `scenarios.json` is a `geirs_testkit::scenario::ScenarioFile` serialized as
//! JSON. The arms are generated from the same plan as the client
//! (`transports::reqwest::plan`), so they call exactly the methods the client
//! defines. Argument values are built by type inference
//! (`serde_json::from_value` into the parameter's own type), so the runner
//! does not need the type expressions.

use std::fmt::Write as _;

use geirs_core::{
    BodyKind, FormPart, Ir, Presence, Primitive, SecurityKind, TypeId, TypeKind, TypeRef,
};
use geirs_plugin::Naming;

use crate::RustNaming;
use crate::transports::reqwest::plan::{
    MethodPlan, OpPlan, Payload, ResponsePlan, plan_all, scheme_names,
};
use geirs_plugin::client::{StreamKind, StreamPayload, uses_event_stream, uses_json_lines};

const MAIN: &str = include_str!("conformance_main.rs.txt");

/// `(path, content)` of the runner crate for the generated crate
/// `crate_name` found at `crate_path` (relative to the runner directory).
pub fn harness(ir: &Ir, crate_name: &str, crate_path: &str) -> Vec<(String, String)> {
    let ident = crate_name.replace('-', "_");
    let g = Harness { ir, ident: &ident };
    let plans = plan_all(ir, &RustNaming);
    let mut arms = String::new();
    for plan in &plans {
        for (i, m) in plan.methods.iter().enumerate() {
            arms.push_str(&g.arm(plan, m, &m.name, &plan.response, i == 0, false));
        }
        if let Some(v) = &plan.stream {
            for (i, (m, name)) in plan.methods.iter().zip(&v.names).enumerate() {
                arms.push_str(&g.arm(plan, m, name, &v.response, i == 0, true));
            }
        }
    }
    let schemes = scheme_names(ir, &RustNaming, &plans);
    let mut auth = String::new();
    for s in &ir.security_schemes {
        let Some(n) = schemes.get(s.id.as_str()) else {
            continue;
        };
        let call = if matches!(s.kind, SecurityKind::HttpBasic) {
            format!(
                "{{ let (u, p) = value.split_once(':').unwrap_or((value, \"\")); b.{}(u, p) }}",
                n.method
            )
        } else if matches!(s.kind, SecurityKind::MutualTls) {
            continue;
        } else {
            format!("b.{}(value)", n.method)
        };
        let _ = writeln!(auth, "            {:?} => {call},", s.id.as_str());
    }
    let streams = uses_event_stream(ir) || uses_json_lines(ir);
    let main = strip_section(MAIN, "STREAM", streams);
    let main = strip_section(&main, "NOSTREAM", !streams);
    let main = strip_section(&main, "FILES", needs_files(ir))
        .replace("__IDENT__", &ident)
        .replace("//__AUTH__", &auth)
        .replace("//__ARMS__", &arms);
    let cargo = format!(
        "[package]\nname = \"{crate_name}-conformance\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\n{crate_name} = {{ path = {crate_path:?} }}\nbase64 = \"0.22\"\nbytes = \"1\"\nreqwest = {{ version = \"0.12\", default-features = false, features = [\"json\"] }}\nserde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\ntokio = {{ version = \"1\", features = [\"rt\", \"macros\"] }}\n{}",
        if streams {
            "futures-core = \"0.3\"\n"
        } else {
            ""
        }
    );
    vec![
        ("Cargo.toml".to_owned(), cargo),
        ("src/main.rs".to_owned(), main),
    ]
}

struct Harness<'a> {
    ir: &'a Ir,
    ident: &'a str,
}

fn is_bytes(ty: &TypeRef) -> bool {
    matches!(ty, TypeRef::Primitive(Primitive::Binary))
}

impl Harness<'_> {
    fn arm(
        &self,
        plan: &OpPlan,
        m: &MethodPlan,
        method: &str,
        resp: &ResponsePlan,
        first: bool,
        stream: bool,
    ) -> String {
        let op = plan.op;
        let ident = self.ident;
        let pattern = match (m.content, first) {
            (None, _) => format!("({:?}, _, {stream})", op.id.as_str()),
            (Some(c), true) => {
                format!(
                    "({:?}, None | Some({:?}), {stream})",
                    op.id.as_str(),
                    c.content_type
                )
            }
            (Some(c), false) => format!(
                "({:?}, Some({:?}), {stream})",
                op.id.as_str(),
                c.content_type
            ),
        };
        let mut lets = String::new();
        // (name, expression, optional parameter)
        let mut inputs: Vec<(String, String, bool)> = Vec::new();
        let mut ordered: Vec<_> = plan.params.iter().collect();
        ordered.sort_by_key(|p| !p.required);
        for pp in ordered {
            let p = pp.param;
            let wire = format!("{:?}", p.wire_name);
            let expr = if p.presence.is_required() && !p.nullable {
                format!("req(&params, {wire})?")
            } else {
                format!("opt(&params, {wire})?")
            };
            inputs.push((pp.name.clone(), expr, !pp.required));
        }
        let required_body = op.body.as_ref().is_some_and(|b| b.presence.is_required());
        if let Some(c) = m.content {
            match &c.kind {
                BodyKind::Json { .. } => {
                    if required_body {
                        lets.push_str("let __body = body_json(&input)?;\n");
                        inputs.push(("body".into(), "&__body".into(), false));
                    } else {
                        lets.push_str("let __body = body_json_opt(&input)?;\n");
                        inputs.push(("body".into(), "__body.as_ref()".into(), false));
                    }
                }
                BodyKind::Text => {
                    if required_body {
                        lets.push_str("let __body = body_text(&input)?;\n");
                        inputs.push(("body".into(), "&__body".into(), false));
                    } else {
                        lets.push_str("let __body = body_text_opt(&input)?;\n");
                        inputs.push(("body".into(), "__body.as_deref()".into(), false));
                    }
                }
                BodyKind::Binary => {
                    if required_body {
                        lets.push_str("let __body = bytes::Bytes::from(body_bytes(&input)?);\n");
                        inputs.push(("body".into(), "__body".into(), false));
                    } else {
                        lets.push_str(
                            "let __body = body_bytes_opt(&input)?.map(bytes::Bytes::from);\n",
                        );
                        inputs.push(("body".into(), "__body".into(), false));
                    }
                }
                BodyKind::Multipart { id, parts } | BodyKind::FormUrlEncoded { id, parts } => {
                    lets.push_str("let __parts = body_parts(&input);\n");
                    match id {
                        Some(id) => {
                            let literal = self.form_literal(id);
                            if required_body {
                                let _ = writeln!(lets, "let __form = {literal};");
                                inputs.push(("form".into(), "&__form".into(), false));
                            } else {
                                let _ = writeln!(
                                    lets,
                                    "let __form = if __parts.is_empty() {{ None }} else {{ Some({literal}) }};"
                                );
                                inputs.push(("form".into(), "__form.as_ref()".into(), false));
                            }
                        }
                        None => {
                            for (part, arg) in parts.iter().zip(&m.part_args) {
                                let presence = if part.presence.is_required() && !part.nullable {
                                    Presence::Required
                                } else {
                                    Presence::Optional
                                };
                                inputs.push((
                                    arg.name.clone(),
                                    part_expr(part, presence, false),
                                    false,
                                ));
                            }
                        }
                    }
                }
            }
        }

        let args = if let Some(name) = &m.args_type {
            let fields: Vec<String> = inputs
                .iter()
                .map(|(n, e, _)| format!("{n}: {}", owned(n, e)))
                .collect();
            format!("{ident}::client::{name} {{ {} }}", fields.join(", "))
        } else {
            let mut list: Vec<String> = inputs
                .iter()
                .filter(|(_, _, opt)| !opt)
                .map(|(_, e, _)| e.clone())
                .collect();
            if let Some(p) = &plan.params_type {
                let fields: Vec<String> = inputs
                    .iter()
                    .filter(|(_, _, opt)| *opt)
                    .map(|(n, e, _)| format!("{n}: {e}"))
                    .collect();
                list.push(format!("{ident}::client::{p} {{ {} }}", fields.join(", ")));
            }
            list.join(", ")
        };
        format!(
            "        {pattern} => {{\n{lets}            let r = client.{}({args}).await;\n{}\n        }}\n",
            method,
            self.convert(resp)
        )
    }

    /// The form model built from the input parts.
    fn form_literal(&self, id: &TypeId) -> String {
        let name = self
            .ir
            .types
            .get(id)
            .map_or_else(String::new, |d| RustNaming.type_name(&d.name));
        let mut fields = Vec::new();
        if let Some(TypeKind::Struct(s)) = self.ir.types.get(id).map(|d| &d.kind) {
            for f in &s.fields {
                let part = FormPart {
                    wire_name: f.wire_name.clone(),
                    name: f.name.clone(),
                    ty: f.ty.clone(),
                    presence: f.presence,
                    nullable: f.nullable,
                    content_type: None,
                    doc: geirs_core::Doc::default(),
                    constraints: geirs_core::Constraints::default(),
                };
                let expr = part_expr(&part, f.presence, f.nullable);
                fields.push(format!("{}: {expr}", RustNaming.field_name(&f.name)));
            }
        }
        format!("{}::models::{name} {{ {} }}", self.ident, fields.join(", "))
    }

    fn payload(p: &Payload, var: &str) -> String {
        match p {
            Payload::None => "None".to_owned(),
            Payload::Json { .. } => {
                format!("Some(Val::Json(serde_json::to_value(&{var}).map_err(|e| e.to_string())?))")
            }
            Payload::Text => format!("Some(Val::Text({var}))"),
            Payload::Bytes | Payload::Stream(_) => format!("Some(Val::Bytes({var}.to_vec()))"),
        }
    }

    /// Reads a stream to the end and reports it as `{"events": [..]}` or
    /// `{"lines": [..]}` (`docs/conformance.md` §4.1). A decode error of an
    /// item is the outcome `Decode`.
    fn collect_stream(ident: &str, s: &StreamPayload, var: &str) -> String {
        let encode = match (s.kind, s.item_type().is_some()) {
            (StreamKind::Sse, false) => {
                "events.push(event_value(&e.event, serde_json::json!({ \"text\": e.data }), e.id, e.retry));"
            }
            (StreamKind::Sse, true) => {
                "events.push(event_value(&e.event, serde_json::json!({ \"json\": serde_json::to_value(&e.data).map_err(|e| e.to_string())? }), e.id, e.retry));"
            }
            (StreamKind::Lines, _) => {
                "events.push(serde_json::to_value(&e).map_err(|e| e.to_string())?);"
            }
        };
        let (key, meta) = match s.kind {
            StreamKind::Sse => (
                "events",
                "stream_meta(stream.status(), stream.headers(), stream.last_event_id(), stream.retry())",
            ),
            StreamKind::Lines => (
                "lines",
                "stream_meta(stream.status(), stream.headers(), None, None)",
            ),
        };
        format!(
            "{{\n                let mut stream = {var};\n                let mut events: Vec<Value> = Vec::new();\n                while let Some(item) = next_item(&mut stream).await {{\n                    match item {{\n                        Ok(e) => {{ {encode} }}\n                        Err({ident}::client::StreamError::Decode(_)) => return Ok(Outcome::Decode),\n                        Err({ident}::client::StreamError::Transport(_)) => return Ok(Outcome::Transport({meta})),\n                        Err(e) => return Err(e.to_string()),\n                    }}\n                }}\n                let mut report = {meta};\n                report.insert({key:?}.to_owned(), Value::Array(events));\n                Some(Val::Json(Value::Object(report)))\n            }}"
        )
    }

    fn convert(&self, r: &ResponsePlan) -> String {
        let ident = self.ident;
        let value = if r.headers { "v.body" } else { "v" };
        let ok = match (r.success.len(), &r.response_enum) {
            (0, _) => "None".to_owned(),
            (1, _) => match &r.success[0].payload {
                Payload::Stream(s) => Self::collect_stream(ident, s, value),
                other => Self::payload(other, value),
            },
            (_, Some(name)) => {
                let mut s = format!("match {value} {{\n");
                for item in &r.success {
                    let (pat, conv) = match item.payload {
                        Payload::None => (item.variant.clone(), "None".to_owned()),
                        _ => (
                            format!("{}(x)", item.variant),
                            Self::payload(&item.payload, "x"),
                        ),
                    };
                    let _ = writeln!(s, "{ident}::client::{name}::{pat} => {conv},");
                }
                s.push('}');
                s
            }
            _ => "None".to_owned(),
        };
        let mut out = String::from("            match r {\n");
        let _ = writeln!(out, "                Ok(v) => Ok(Outcome::Ok({ok})),");
        if let Some(name) = &r.error_enum {
            out.push_str("                Err(");
            let _ = writeln!(out, "{ident}::client::Error::Api(e)) => {{");
            out.push_str("                    let status = e.status.as_u16();\n");
            out.push_str("                    let body = match e.body {\n");
            for item in &r.errors {
                let (pat, conv) = match item.payload {
                    Payload::None => (item.variant.clone(), "None".to_owned()),
                    _ => (
                        format!("{}(x)", item.variant),
                        Self::payload(&item.payload, "x"),
                    ),
                };
                let _ = writeln!(
                    out,
                    "                        {ident}::client::{name}::{pat} => {conv},"
                );
            }
            out.push_str("                    };\n");
            out.push_str("                    Ok(Outcome::Status(status, body))\n");
            out.push_str("                }\n");
        }
        let _ = writeln!(
            out,
            "                Err({ident}::client::Error::UnexpectedStatus(u)) => Ok(Outcome::Status(u.status.as_u16(), Some(Val::Raw(u.body.to_vec())))),"
        );
        let _ = writeln!(
            out,
            "                Err({ident}::client::Error::Decode(_)) => Ok(Outcome::Decode),"
        );
        out.push_str("                Err(e) => Err(e.to_string()),\n            }");
        out
    }
}

/// An owned input for an `Args` struct field (references become values).
fn owned(_name: &str, expr: &str) -> String {
    if let Some(inner) = expr.strip_prefix('&') {
        inner.to_owned()
    } else if let Some(inner) = expr.strip_suffix(".as_ref()") {
        inner.to_owned()
    } else if let Some(inner) = expr.strip_suffix(".as_deref()") {
        inner.to_owned()
    } else {
        expr.to_owned()
    }
}

/// The expression building one multipart/form part's value from `__parts`,
/// for a field with this presence and nullability.
fn part_expr(part: &FormPart, presence: Presence, nullable: bool) -> String {
    let name = format!("{:?}", part.wire_name);
    let array = matches!(part.ty, TypeRef::Array { .. });
    let bytes = is_bytes(geirs_plugin::client::part_item(part));
    let helper = match (bytes, array) {
        (true, false) => "file",
        (true, true) => "files",
        (false, false) => "part",
        (false, true) => "parts_vec",
    };
    match (presence, nullable) {
        (Presence::Required, false) => format!("{helper}_req(&__parts, {name})?"),
        (Presence::Required, true) | (Presence::Optional, false) => {
            format!("{helper}_opt(&__parts, {name})?")
        }
        (Presence::Optional, true) => format!("{helper}_opt(&__parts, {name})?.map(Some)"),
    }
}

/// `true` when the generated crate has `model_runtime::FileUpload`.
fn needs_files(ir: &Ir) -> bool {
    fn has_bytes(ty: &TypeRef) -> bool {
        let mut found = false;
        geirs_core::walk_type_ref(ty, &mut |r, _| found |= is_bytes(r));
        found
    }
    let in_models = ir.types.values().any(|d| {
        d.usage.form
            && !d.usage.json
            && matches!(&d.kind, TypeKind::Struct(s) if s.fields.iter().any(|f| has_bytes(&f.ty)))
    });
    let inline = ir.operations.iter().any(|op| {
        op.body
            .iter()
            .flat_map(|b| &b.contents)
            .any(|c| match &c.kind {
                BodyKind::Multipart { id: None, parts }
                | BodyKind::FormUrlEncoded { id: None, parts } => {
                    parts.iter().any(|p| has_bytes(&p.ty))
                }
                _ => false,
            })
    });
    in_models || inline
}

/// Keeps or drops the `//__<name>_BEGIN__` .. `//__<name>_END__` section.
fn strip_section(main: &str, name: &str, keep: bool) -> String {
    let (begin, end) = (format!("//__{name}_BEGIN__"), format!("//__{name}_END__"));
    let mut out = String::new();
    let mut skipping = false;
    for line in main.lines() {
        if line.trim() == begin {
            skipping = !keep;
            continue;
        }
        if line.trim() == end {
            skipping = false;
            continue;
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}
