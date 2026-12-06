//! The Go conformance runner: a `main` package that imports a generated
//! `nethttp` client and runs the scenarios of one spec
//! (`docs/conformance.md` §3) against `geirs-mock`.
//!
//! ```text
//! <runner>/main.go         one `case` per (operation, request content), from the client's plan
//! runner scenarios.json http://127.0.0.1:PORT
//!                          prints `FAIL <spec>/<scenario>: …` per failure, exits 1 on failure
//! ```
//!
//! `scenarios.json` is a `geirs_testkit::scenario::ScenarioFile` as JSON. The
//! calls are generated from the same plan as the client
//! (`transports::nethttp::plan`), with the same type expressions, so every
//! call is type-checked by the Go compiler. Inputs are decoded from the
//! scenario's JSON into the parameter, body and part types with
//! `encoding/json/v2`; results are re-encoded with `json.Marshal` (the models'
//! codec) and compared semantically.
//!
//! With `nullable = "pointer"` an optional nullable field cannot hold an
//! explicit `null` ([`pointer_mode_scenario`] adapts a scenario to that
//! documented limit, or skips it when the request itself needs the `null`).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use geirs_config::Target;
use geirs_core::{
    BodyKind, Ir, Presence, StatusCode, TagStyle, TypeId, TypeKind, TypeRef, VariantPayload,
};
use geirs_plugin::client::{StreamKind, uses_event_stream, uses_json_lines};
use geirs_plugin::{Code, EmitCtx, Output};
use serde_json::Value;

use crate::naming::quote;
use crate::roundtrip::pointer_mode_limits;
use crate::transports::nethttp::plan::{
    BodyPlan, BodyPlanKind, GoHolder, Holder, MethodPlan, OpPlan, PartPlan, PartValue, Payload,
    ResponsePlan, SchemeKind, Shape, plan,
};

const MAIN: &str = include_str!("conformance_main.go.txt");

/// Imports the fixed part of the runner has.
const FIXED_IMPORTS: &[&str] = &[
    "bytes",
    "context",
    "encoding/base64",
    "encoding/json/jsontext",
    "encoding/json/v2",
    "errors",
    "fmt",
    "io",
    "net/http",
    "os",
    "reflect",
    "strings",
];

pub fn with_emit_ctx<R>(ir: &Ir, target: &Target, f: impl FnOnce(&EmitCtx) -> R) -> R {
    geirs_plugin::with_emit_ctx(&crate::GO, ir, target, f)
}

/// The text of the runner's `main.go` for the client generated into `out`
/// (the whole generated tree, with the names its models declare) with
/// `cx`, imported as `import_path`.
pub fn harness(cx: &EmitCtx, out: &Output, import_path: &str) -> String {
    let plan = plan(cx, out);
    let mut h = Harness {
        imports: BTreeSet::new(),
    };
    h.imports.extend(plan.imports.iter().cloned());
    let mut arms = String::new();
    for op in &plan.ops {
        for (i, m) in op.methods.iter().enumerate() {
            arms.push_str(&h.arm(op, m, &m.name, &op.response, i == 0, false));
        }
        if let Some(v) = &op.stream {
            for (i, (m, name)) in op
                .methods
                .iter()
                .zip(v.methods.iter().map(|s| &s.name))
                .enumerate()
            {
                arms.push_str(&h.arm(op, m, name, &v.response, i == 0, true));
            }
        }
    }
    let mut auth = String::new();
    for s in &plan.schemes {
        let id = quote(&s.id);
        let line = match &s.kind {
            SchemeKind::Bearer => format!(
                "\t\tcase {id}:\n\t\t\topts = append(opts, api.{}(value))\n",
                plan.name("WithBearerToken")
            ),
            SchemeKind::Basic => format!(
                "\t\tcase {id}:\n\t\t\tuser, password, _ := strings.Cut(value, \":\")\n\t\t\topts = append(opts, api.{}(user, password))\n",
                plan.name("WithBasicAuth")
            ),
            SchemeKind::ApiKey { .. } => format!(
                "\t\tcase {id}:\n\t\t\topts = append(opts, api.{}({id}, value))\n",
                plan.name("WithAPIKey")
            ),
            SchemeKind::MutualTls => continue,
        };
        auth.push_str(&line);
    }
    // Only the type expressions' imports the arms use (by package name).
    let mut extra = String::new();
    for spec in &h.imports {
        if FIXED_IMPORTS.contains(&spec.as_str()) {
            continue;
        }
        let name = spec.rsplit('/').next().unwrap_or(spec);
        if arms.contains(&format!("{name}.")) {
            let _ = writeln!(extra, "\t\"{spec}\"");
        }
    }
    let streams = uses_event_stream(cx.ir) || uses_json_lines(cx.ir);
    let mut text = strip_section(MAIN, "STREAM", streams);
    text = strip_section(&text, "SSE", uses_event_stream(cx.ir));
    text = strip_section(&text, "LINES", uses_json_lines(cx.ir));
    text = text
        .replace("//__IMPORTS__\n", &extra)
        .replace("__PKG__", import_path)
        .replace("//__AUTH__\n", &auth)
        .replace("//__ARMS__\n", &arms);
    // `__<name>__` in the template is the client's fixed name `<name>`.
    for (name, actual) in &plan.fixed {
        text = text.replace(&format!("__{name}__"), actual);
    }
    text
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

/// `ty` as the runner, outside the generated package, writes it.
fn qualify(ty: &Code) -> String {
    ty.render(&|_, name| format!("api.{name}"))
}

struct Harness {
    imports: BTreeSet<String>,
}

const CHECK: &str = "\t\tif err != nil {\n\t\t\treturn nil, err\n\t\t}\n";

impl Harness {
    fn arm(
        &mut self,
        op: &OpPlan,
        m: &MethodPlan,
        method: &str,
        resp: &ResponsePlan,
        first: bool,
        stream: bool,
    ) -> String {
        let id = &op.op.id;
        let tail = if stream { "|stream" } else { "" };
        let pattern = match (m.content, first) {
            (None, _) => quote(&format!("{id}|{tail}")),
            (Some(c), true) => format!(
                "{}, {}",
                quote(&format!("{id}|{tail}")),
                quote(&format!("{id}|{}{tail}", c.content_type))
            ),
            (Some(c), false) => quote(&format!("{id}|{}{tail}", c.content_type)),
        };
        let mut s = format!("\tcase {pattern}:\n\t\tvar err error\n");
        let mut args = Vec::new();
        // Required parameters, as arguments.
        for (i, pp) in op.params.iter().filter(|p| p.required).enumerate() {
            let var = format!("a{i}");
            let call = match pp.go_holder() {
                Holder::Value => format!("req[{}]", qualify(&pp.value_ty)),
                Holder::Pointer => format!("opt[{}]", qualify(&pp.value_ty)),
                Holder::Nilable | Holder::Nullable => format!("orZero[{}]", qualify(&pp.decl_ty)),
            };
            let _ = write!(
                s,
                "\t\t{var}, err := {call}(in, {})\n{CHECK}",
                quote(&pp.param.wire_name)
            );
            args.push(var);
        }
        // Optional parameters, as fields of `Params`.
        if let Some(t) = &op.params_type {
            let _ = writeln!(s, "\t\tprm := &api.{t}{{}}");
            for pp in op.params.iter().filter(|p| !p.required) {
                let call = match pp.go_holder() {
                    Holder::Pointer => format!("opt[{}]", qualify(&pp.value_ty)),
                    _ => format!("orZero[{}]", qualify(&pp.decl_ty)),
                };
                let _ = write!(
                    s,
                    "\t\tif prm.{}, err = {call}(in, {}); err != nil {{\n\t\t\treturn nil, err\n\t\t}}\n",
                    pp.name,
                    quote(&pp.param.wire_name)
                );
            }
            args.push("prm".to_owned());
        }
        if let Some(b) = &m.body {
            s.push_str(&self.body(b));
            args.push("body".to_owned());
        }
        args.push("ropts...".to_owned());
        let call = format!("client.{method}(ctx, {})", args.join(", "));
        s.push_str(&Self::convert(resp, &call));
        s
    }

    fn body(&mut self, b: &BodyPlan) -> String {
        let mut s = String::new();
        match &b.kind {
            BodyPlanKind::Json { value_ty, .. } => {
                let call = if b.optional {
                    format!("bodyJSONOpt[{}]", qualify(value_ty))
                } else {
                    format!("bodyJSON[{}]", qualify(&b.decl_ty))
                };
                let _ = write!(s, "\t\tbody, err := {call}(in)\n{CHECK}");
            }
            BodyPlanKind::Text => {
                let call = if b.optional {
                    "bodyTextOpt"
                } else {
                    "bodyText"
                };
                let _ = write!(s, "\t\tbody, err := {call}(in)\n{CHECK}");
            }
            BodyPlanKind::Bytes => {
                let _ = write!(s, "\t\tbody, err := bodyReader(in)\n{CHECK}");
            }
            BodyPlanKind::Form { parts, .. } | BodyPlanKind::Inline { parts, .. } => {
                let decl = qualify(&b.decl_ty);
                let ty = decl.strip_prefix('*').unwrap_or(&decl);
                let _ = write!(
                    s,
                    "\t\tparts, err := bodyParts(in)\n{CHECK}\t\tvar value {ty}\n"
                );
                for p in parts {
                    s.push_str(&Self::part(p));
                }
                if b.optional {
                    let _ = write!(
                        s,
                        "\t\tvar body *{ty}\n\t\tif len(parts) > 0 {{\n\t\t\tbody = &value\n\t\t}}\n"
                    );
                } else {
                    s.push_str("\t\tbody := value\n");
                }
            }
        }
        s
    }

    /// The statement filling one field of the form value from the parts.
    fn part(p: &PartPlan) -> String {
        let wire = quote(&p.part.wire_name);
        let dec = if p.value == PartValue::Upload {
            "decodeFile"
        } else {
            "decodeValue"
        };
        let dst = format!("&value.{}", p.field);
        let call = match (p.go_holder(), p.array) {
            (Holder::Value, false) => format!("setValue({dst}, parts, {wire}, {dec}, true)"),
            (Holder::Nullable, false) => format!("setValue({dst}, parts, {wire}, {dec}, false)"),
            (Holder::Pointer, false) => format!("setPtr({dst}, parts, {wire}, {dec})"),
            (Holder::Pointer, true) => format!("setSlicePtr({dst}, parts, {wire}, {dec})"),
            (Holder::Value | Holder::Nilable, true) | (Holder::Nilable, false) => {
                format!("setSlice({dst}, parts, {wire}, {dec})")
            }
            (Holder::Nullable, true) => {
                return format!(
                    "\t\t{{\n\t\t\tvar all []{item}\n\t\t\tif err := setSlice(&all, parts, {wire}, {dec}); err != nil {{\n\t\t\t\treturn nil, err\n\t\t\t}}\n\t\t\tif all != nil {{\n\t\t\t\tvalue.{field} = api.NullableValue(all)\n\t\t\t}}\n\t\t}}\n",
                    item = qualify(&p.item_ty),
                    field = p.field,
                );
            }
        };
        format!("\t\tif err := {call}; err != nil {{\n\t\t\treturn nil, err\n\t\t}}\n")
    }

    fn convert(r: &ResponsePlan, call: &str) -> String {
        match &r.shape {
            Shape::Nothing => format!("\t\t_ = err\n\t\treturn okNone({call})\n"),
            Shape::Stream { .. } => {
                let (helper, extra) = match r.success.first().map(|i| &i.payload) {
                    Some(Payload::Stream(s)) if s.kind == StreamKind::Lines => ("okLines", ""),
                    Some(Payload::Stream(s)) if s.item_type().is_none() => ("okEvents", ", true"),
                    _ => ("okEvents", ", false"),
                };
                format!("\t\ts, err := {call}\n\t\treturn {helper}(s, err{extra})\n")
            }
            Shape::Value(_) => {
                let helper = match r.success.first().map(|i| &i.payload) {
                    Some(Payload::Text) => "okText",
                    Some(Payload::Bytes) => "okReader",
                    _ => "okJSON",
                };
                format!("\t\t_ = err\n\t\treturn {helper}({call})\n")
            }
            Shape::Struct { .. } => {
                let mut s = format!(
                    "\t\tres, err := {call}\n\t\tif err != nil {{\n\t\t\treturn failed(err)\n\t\t}}\n\t\tswitch {{\n"
                );
                for item in &r.success {
                    let cond = match item.status {
                        StatusCode::Code { code } => format!("res.StatusCode == {code}"),
                        StatusCode::Range { first_digit: class } => {
                            format!("res.StatusCode/100 == {class}")
                        }
                        StatusCode::Default => "true".to_owned(),
                    };
                    let f = &item.case;
                    let ret = match item.payload {
                        Payload::None => "okNone(nil)".to_owned(),
                        Payload::Json { .. } => format!("okJSON(res.{f}, nil)"),
                        Payload::Text => format!("okTextPtr(res.{f}, nil)"),
                        Payload::Bytes | Payload::Stream(_) => format!("okReader(res.{f}, nil)"),
                    };
                    let _ = write!(s, "\t\tcase {cond}:\n\t\t\treturn {ret}\n");
                }
                s.push_str("\t\t}\n\t\treturn okNone(nil)\n");
                s
            }
        }
    }
}

// -- pointer mode -------------------------------------------------------------

/// Adapts a scenario (a `geirs_testkit::scenario::Scenario` as JSON) to
/// `nullable = "pointer"`, where an optional nullable field holds `nil` for
/// both absent and `null` (a documented limit of the models): an explicit
/// `null` in such a field of an expected value is removed (the client
/// re-encodes it as absent). Returns `None` when the request itself needs
/// that `null` (the client cannot send it); the caller skips the scenario.
pub fn pointer_mode_scenario(ir: &Ir, scenario: &Value) -> Option<Value> {
    let op_id = scenario.get("operation")?.as_str()?;
    let op = ir.operations.iter().find(|o| o.id == op_id)?;
    let input = scenario.get("input");
    if let Some(json) = input.and_then(|i| i.pointer("/body/json"))
        && let Some(body) = &op.body
    {
        let content = match input
            .and_then(|i| i.get("content_type"))
            .and_then(Value::as_str)
        {
            Some(ct) => body.contents.iter().find(|c| c.content_type == ct),
            None => body.contents.first(),
        };
        if let Some(BodyKind::Json { ty, .. }) = content.map(|c| &c.kind)
            && pointer_mode_limits(ir, ty, json)
        {
            return None;
        }
    }
    let status = u16::try_from(scenario.pointer("/response/status")?.as_u64()?).ok()?;
    let response = op
        .responses
        .iter()
        .find(|r| r.status == StatusCode::Code { code: status })
        .or_else(|| {
            op.responses.iter().find(|r| {
                r.status
                    == StatusCode::Range {
                        first_digit: u8::try_from(status / 100).unwrap_or(0),
                    }
            })
        })
        .or_else(|| {
            (!(200..300).contains(&status))
                .then(|| {
                    op.responses
                        .iter()
                        .find(|r| r.status == StatusCode::Default)
                })
                .flatten()
        });
    let ty = response.and_then(|r| {
        r.contents.iter().find_map(|c| match &c.kind {
            geirs_core::ResponseKind::Json { ty, .. } => Some(ty),
            _ => None,
        })
    });
    let mut out = scenario.clone();
    if let Some(ty) = ty {
        for at in ["/expect/ok/json", "/expect/error/body/json"] {
            if let Some(v) = out.pointer_mut(at) {
                *v = strip_pointer_nulls(ir, ty, v);
            }
        }
    }
    Some(out)
}

/// `json` (a value of `ty`) without the explicit `null`s of optional
/// nullable fields.
pub fn strip_pointer_nulls(ir: &Ir, ty: &TypeRef, json: &Value) -> Value {
    match (ty, json) {
        (_, Value::Null) => Value::Null,
        (TypeRef::Nullable { inner }, v) => strip_pointer_nulls(ir, inner, v),
        (TypeRef::Array { items }, Value::Array(a)) => Value::Array(
            a.iter()
                .map(|x| strip_pointer_nulls(ir, items, x))
                .collect(),
        ),
        (TypeRef::Map { values }, Value::Object(o)) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), strip_pointer_nulls(ir, values, x)))
                .collect(),
        ),
        (TypeRef::Named { id }, v) => strip_named(ir, id, v, 0),
        (_, v) => v.clone(),
    }
}

fn strip_named(ir: &Ir, id: &TypeId, json: &Value, depth: usize) -> Value {
    let Some(def) = ir.types.get(id) else {
        return json.clone();
    };
    if depth > 64 {
        return json.clone();
    }
    match (&def.kind, json) {
        (TypeKind::Struct(s), Value::Object(o)) => {
            let mut out = serde_json::Map::new();
            for (k, x) in o {
                match s.fields.iter().find(|f| &f.wire_name == k) {
                    Some(f) if x.is_null() && f.presence == Presence::Optional && f.nullable => {}
                    Some(f) => {
                        out.insert(k.clone(), strip_pointer_nulls(ir, &f.ty, x));
                    }
                    None => {
                        let v = match &s.additional {
                            Some(a) => strip_pointer_nulls(ir, a, x),
                            None => x.clone(),
                        };
                        out.insert(k.clone(), v);
                    }
                }
            }
            Value::Object(out)
        }
        (TypeKind::Alias(a), v) => strip_pointer_nulls(ir, &a.target, v),
        (TypeKind::Tuple(t), Value::Array(a)) if a.len() == t.items.len() => Value::Array(
            t.items
                .iter()
                .zip(a)
                .map(|(item, x)| strip_pointer_nulls(ir, &item.ty, x))
                .collect(),
        ),
        (TypeKind::TaggedUnion(u), Value::Object(o)) => {
            let tag_of = |key: &str| o.get(key).and_then(Value::as_str).map(str::to_owned);
            let (tag, content_key): (Option<String>, Option<String>) = match &u.style {
                TagStyle::Internal { tag } => (tag_of(tag), None),
                TagStyle::Adjacent { tag, content } => (tag_of(tag), Some(content.clone())),
                TagStyle::External if o.len() == 1 => {
                    (o.keys().next().cloned(), o.keys().next().cloned())
                }
                TagStyle::External => (None, None),
            };
            let Some(variant) = tag
                .as_deref()
                .and_then(|t| u.variants.iter().find(|v| v.tag_value == t))
            else {
                return json.clone();
            };
            let strip = |v: &Value| match &variant.payload {
                VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                    strip_named(ir, id, v, depth + 1)
                }
                VariantPayload::Value { ty } => strip_pointer_nulls(ir, ty, v),
                VariantPayload::Unit => v.clone(),
            };
            match content_key {
                None => strip(json),
                Some(k) => {
                    let mut o = o.clone();
                    if let Some(v) = o.get(&k).map(strip) {
                        o.insert(k, v);
                    }
                    Value::Object(o)
                }
            }
        }
        _ => json.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_names_only_fixed_client_names() {
        use crate::transports::nethttp::plan::{FIXED_NAMES, LINES_NAMES, SSE_NAMES};
        let fixed: Vec<&str> = [FIXED_NAMES, SSE_NAMES, LINES_NAMES].concat();
        for piece in MAIN.split("api.__").skip(1) {
            let name = piece.split("__").next().unwrap_or_default();
            assert!(fixed.contains(&name), "{name}");
        }
    }

    #[test]
    fn qualifies_package_names() {
        let pet = Code::model(&TypeId("Pet".to_owned()), "Pet");
        assert_eq!(qualify(&Code::wrap("[]", &pet, "")), "[]api.Pet");
        assert_eq!(
            qualify(&Code::new("map[string]jsontext.Value")),
            "map[string]jsontext.Value"
        );
        let nullable = Code::concat([&Code::generated("Nullable"), &Code::wrap("[", &pet, "]")]);
        assert_eq!(qualify(&nullable), "api.Nullable[api.Pet]");
        assert_eq!(qualify(&Code::new("int64")), "int64");
    }
}
