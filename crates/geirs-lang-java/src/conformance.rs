//! The Java conformance runner: a class in the generated client's package
//! (`GeirsConformance`, so it can use the package-private `GeirsJson`) that
//! runs the scenarios of one spec (`docs/conformance.md` §3) against
//! `geirs-mock`.
//!
//! ```text
//! java <package>.GeirsConformance scenarios.json http://127.0.0.1:PORT
//!     prints `FAIL <spec>/<scenario>: …` per failure, exits 1 on failure
//! ```
//!
//! `scenarios.json` is a `geirs_testkit::scenario::ScenarioFile` as JSON. The
//! calls are generated from the same plan as the client
//! ([`crate::httpclient::plan`]), so every call is type-checked by `javac`.
//! Inputs are decoded from the scenario's JSON with the models' decoders;
//! results are re-encoded with the models' encoders and compared
//! semantically.

use std::fmt::Write as _;

use geirs_config::Target;
use geirs_core::Ir;
use geirs_plugin::client::value_type;
use geirs_plugin::{EmitCtx, Naming};

use crate::JavaNaming;
use crate::httpclient::plan::{
    BodyPlan, BodyPlanKind, Companions, Holder, MethodPlan, OpPlan, PartPlan, PartValue, Payload,
    ResponsePlan, SchemeKind, Shape, StreamKind, StreamPayload, plan,
};
use crate::jackson::Exprs;
use crate::roundtrip::SAME;

const MAIN: &str = include_str!("conformance_main.java.txt");

/// Reading a `FileUpload` part (only when the package has the class).
const UPLOAD: &str = r#"    static FileUpload uploadPart(com.fasterxml.jackson.databind.JsonNode part) {
        byte[] data = part.has("bytes_base64")
                ? java.util.Base64.getDecoder().decode(GeirsJson.stringValue(part.get("bytes_base64")))
                : part.path("text").asText().getBytes(java.nio.charset.StandardCharsets.UTF_8);
        String fileName = part.has("file_name") ? GeirsJson.stringValue(part.get("file_name")) : null;
        String contentType = part.has("content_type") ? GeirsJson.stringValue(part.get("content_type")) : null;
        return new FileUpload(data, fileName, contentType);
    }

"#;

/// Reading a `Nullable` part (only when the package has the class).
const NULLABLE: &str = r#"
    static <T> Nullable<T> partNullable(java.util.List<com.fasterxml.jackson.databind.JsonNode> parts, String name, java.util.function.Function<com.fasterxml.jackson.databind.JsonNode, T> read) {
        java.util.List<com.fasterxml.jackson.databind.JsonNode> all = named(parts, name);
        if (all.isEmpty()) {
            return Nullable.absent();
        }
        com.fasterxml.jackson.databind.JsonNode p = all.get(0);
        if (p.has("json") && p.get("json").isNull()) {
            return Nullable.ofNull();
        }
        return Nullable.of(read.apply(p));
    }

    static <T> Nullable<java.util.List<T>> partAllNullable(java.util.List<com.fasterxml.jackson.databind.JsonNode> parts, String name, java.util.function.Function<com.fasterxml.jackson.databind.JsonNode, T> read) {
        java.util.List<T> all = partAll(parts, name, read);
        return all.isEmpty() ? Nullable.absent() : Nullable.of(all);
    }
"#;

pub fn with_emit_ctx<R>(ir: &Ir, target: &Target, f: impl FnOnce(&EmitCtx) -> R) -> R {
    geirs_plugin::with_emit_ctx(&crate::JAVA, ir, target, f)
}

/// The text of `<package>/GeirsConformance.java` for the client generated
/// with `cx`. `has_upload` / `has_nullable`: the package declares
/// `FileUpload` / `Nullable`.
pub fn harness(cx: &EmitCtx, has_upload: bool, has_nullable: bool) -> String {
    let x = Exprs::new(cx);
    let plan = plan(cx);
    let mut arms = String::new();
    for op in &plan.ops {
        for (i, m) in op.methods.iter().enumerate() {
            arms.push_str(&arm(&x, op, m, &op.response, i == 0, false));
        }
        if let Some(v) = &op.stream {
            for (i, m) in v.methods.iter().enumerate() {
                arms.push_str(&arm(&x, op, m, &v.response, i == 0, true));
            }
        }
    }
    let naming = JavaNaming;
    let mut auth = String::new();
    for s in &plan.schemes {
        let id = naming.string_literal(&s.id);
        match &s.kind {
            SchemeKind::Bearer => {
                let _ = writeln!(
                    auth,
                    "                case {id}:\n                    b.bearerToken(value);\n                    break;"
                );
            }
            SchemeKind::Basic => {
                let _ = writeln!(
                    auth,
                    "                case {id}: {{\n                    int at = value.indexOf(':');\n                    b.basicAuth(at < 0 ? value : value.substring(0, at), at < 0 ? \"\" : value.substring(at + 1));\n                    break;\n                }}"
                );
            }
            SchemeKind::ApiKey { .. } => {
                let _ = writeln!(
                    auth,
                    "                case {id}:\n                    b.apiKey({id}, value);\n                    break;"
                );
            }
            SchemeKind::MutualTls => {}
        }
    }
    let mut main = MAIN.to_owned();
    // The client's own names, when a model took the usual one.
    for (name, actual) in &plan.fixed {
        if *name != actual.as_str() {
            main = rename_ident(&main, name, actual);
        }
    }
    x.flavor.adapt(
        &main
            .replace("__SAME__", SAME)
            .replace("//__UPLOAD__\n", if has_upload { UPLOAD } else { "" })
            .replace("//__NULLABLE__\n", if has_nullable { NULLABLE } else { "" })
            .replace("__PACKAGE__", &x.package)
            .replace("//__AUTH__\n", &auth)
            .replace("//__ARMS__\n", &arms),
    )
}

/// `text` with the whole identifier `name` replaced by `actual`.
fn rename_ident(text: &str, name: &str, actual: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(name) {
        let end = i + name.len();
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let before = rest[..i].chars().next_back().is_none_or(|c| !word(c));
        let after = rest[end..].chars().next().is_none_or(|c| !word(c));
        out.push_str(&rest[..i]);
        out.push_str(if before && after { actual } else { name });
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn lit(s: &str) -> String {
    JavaNaming.string_literal(s)
}

fn arm(
    x: &Exprs,
    op: &OpPlan,
    m: &MethodPlan,
    resp: &ResponsePlan,
    first: bool,
    stream: bool,
) -> String {
    let id = &op.op.id;
    let tail = if stream { "|stream" } else { "" };
    let mut s = String::new();
    let _ = writeln!(s, "            case {}:", lit(&format!("{id}|{tail}")));
    if let Some(c) = m.content {
        if first {
            // Without a content type, the first method.
        } else {
            s.clear();
        }
        let _ = writeln!(
            s,
            "            case {}:",
            lit(&format!("{id}|{}{tail}", c.content_type))
        );
    }
    s.push_str("            {\n");
    let mut args = Vec::new();
    for (i, pp) in op.params.iter().filter(|p| p.required).enumerate() {
        let var = format!("a{i}");
        let read = if pp.holder == Holder::Optional {
            "opt"
        } else {
            "req"
        };
        let _ = writeln!(
            s,
            "                {} {var} = {read}(input, {}, {});",
            pp.decl_ty,
            lit(&pp.param.wire_name),
            param_dec(x, pp)
        );
        args.push(var);
    }
    if let Some(class) = &op.params_type {
        let _ = writeln!(s, "                {class} params = new {class}();");
        for pp in op.params.iter().filter(|p| !p.required) {
            let wire = lit(&pp.param.wire_name);
            let _ = writeln!(
                s,
                "                if (has(input, {wire})) {{\n                    params.{}(opt(input, {wire}, {}));\n                }}",
                pp.name,
                param_dec(x, pp)
            );
        }
        args.push("params".to_owned());
    }
    if let Some(b) = &m.body {
        s.push_str(&body(x, b));
        args.push(b.arg.to_owned());
    }
    args.push("ropts".to_owned());
    let call = if x
        .cx
        .options::<crate::httpclient::HttpclientOptions>()
        .unwrap_or_default()
        .r#async
        == crate::httpclient::AsyncMode::Async
    {
        // Only the asynchronous methods exist.
        format!("await(client.{}({}))", m.async_name(), args.join(", "))
    } else {
        format!("client.{}({})", m.name, args.join(", "))
    };
    s.push_str("                try {\n");
    s.push_str(&convert(x, resp, &call));
    s.push_str("                } catch (ApiException e) {\n                    return failed(e);\n                }\n");
    s.push_str("            }\n");
    s
}

fn param_dec(x: &Exprs, pp: &crate::httpclient::plan::ParamPlan) -> String {
    if x.cx.has_pointer_override(&pp.param.source) {
        x.override_dec(&pp.value_ty.to_string())
    } else {
        x.dec_fn(&pp.param.ty, &[])
    }
}

fn body(x: &Exprs, b: &BodyPlan) -> String {
    let mut s = String::new();
    let ty = &b.decl_ty;
    match &b.kind {
        BodyPlanKind::Json { ty: t, .. } => {
            let f = if b.optional {
                "bodyJsonOpt"
            } else {
                "bodyJson"
            };
            let _ = writeln!(
                s,
                "                {ty} body = {f}(input, {});",
                x.dec_fn(t, &[])
            );
        }
        BodyPlanKind::Text => {
            let f = if b.optional {
                "bodyTextOpt"
            } else {
                "bodyText"
            };
            let _ = writeln!(s, "                String body = {f}(input);");
        }
        BodyPlanKind::Bytes => {
            let f = if b.optional {
                "bodyBytesOpt"
            } else {
                "bodyBytes"
            };
            let _ = writeln!(s, "                byte[] body = {f}(input);");
        }
        BodyPlanKind::Form { id, parts, .. } => {
            s.push_str(
                "                java.util.List<com.fasterxml.jackson.databind.JsonNode> parts = bodyParts(input);\n",
            );
            // The canonical constructor (a record may have no builder):
            // every component in order, from its part or absent.
            let mut values: Vec<String> = Vec::new();
            if let Some(geirs_core::TypeKind::Struct(st)) = x.cx.ir.types.get(*id).map(|d| &d.kind)
            {
                for f in st.fields.iter().filter(|f| f.fixed.is_none()) {
                    values.push(
                        match parts.iter().find(|p| p.part.wire_name == f.wire_name) {
                            Some(p) => part(x, p),
                            None if f.presence == geirs_core::Presence::Optional && f.nullable => {
                                "Nullable.absent()".to_owned()
                            }
                            None => "null".to_owned(),
                        },
                    );
                }
                if st.additional.is_some() {
                    values.push("null".to_owned());
                }
            }
            let values: Vec<String> = values
                .into_iter()
                .map(|v| format!("\n                        {v}"))
                .collect();
            let mut init = format!("new {ty}({})", values.join(","));
            if b.optional {
                init = format!("parts.isEmpty() ? null : {init}");
            }
            let _ = writeln!(s, "                {ty} {} = {init};", b.arg);
        }
        BodyPlanKind::Inline { parts, .. } => {
            s.push_str(
                "                java.util.List<com.fasterxml.jackson.databind.JsonNode> parts = bodyParts(input);\n",
            );
            let values: Vec<String> = parts
                .iter()
                .map(|p| format!("\n                        {}", part(x, p)))
                .collect();
            let mut init = format!("new {ty}({})", values.join(","));
            if b.optional {
                init = format!("parts.isEmpty() ? null : {init}");
            }
            let _ = writeln!(s, "                {ty} {} = {init};", b.arg);
        }
    }
    s
}

/// The expression reading one field of the form from the parts.
fn part(x: &Exprs, p: &PartPlan) -> String {
    let wire = lit(&p.part.wire_name);
    let read = match p.value {
        PartValue::Upload => "GeirsConformance::uploadPart".to_owned(),
        PartValue::RawBytes => "p -> decodePart(p, GeirsJson::decodeBytes)".to_owned(),
        PartValue::Other => format!("p -> decodePart(p, {})", x.dec_fn(p.item, &[])),
    };
    let f = match (p.holder, p.array) {
        (Holder::Value, false) => "partOne",
        (Holder::Value, true) => "partAll",
        (Holder::Optional, false) => "partMaybe",
        (Holder::Optional, true) => "partAllMaybe",
        (Holder::Nullable, false) => "partNullable",
        (Holder::Nullable, true) => "partAllNullable",
    };
    format!("{f}(parts, {wire}, {read})")
}

/// Reads a stream to its end and reports it as `{"events": [...]}` /
/// `{"lines": [...]}` (`docs/conformance.md`); a failure while reading
/// propagates as the call's error.
fn collect_stream(x: &Exprs, stream: &StreamPayload, call: &str) -> String {
    let ind = "                    ";
    let mut s = format!(
        "{ind}var r = {call};\n{ind}com.fasterxml.jackson.databind.node.ArrayNode items = GeirsJson.MAPPER.createArrayNode();\n{ind}com.fasterxml.jackson.databind.node.ObjectNode meta = GeirsJson.object();\n"
    );
    let data = |expr: &str| match stream.item_type() {
        Some(t) => x.enc_call(&t, expr, &[]),
        None => format!("GeirsJson.encodeString({expr})"),
    };
    match stream.kind {
        StreamKind::Sse => {
            let kind = if stream.item_type().is_some() {
                "json"
            } else {
                "text"
            };
            let _ = write!(
                s,
                "{ind}try (r) {{\n{ind}    try {{\n{ind}    for (var e : r) {{\n{ind}        com.fasterxml.jackson.databind.node.ObjectNode item = GeirsJson.object();\n{ind}        item.put(\"event\", e.event());\n{ind}        com.fasterxml.jackson.databind.node.ObjectNode data = GeirsJson.object();\n{ind}        data.set(\"{kind}\", {});\n{ind}        item.set(\"data\", data);\n{ind}        if (e.id() != null) {{\n{ind}            item.put(\"id\", e.id());\n{ind}        }}\n{ind}        if (e.retry() != null) {{\n{ind}            item.put(\"retry\", e.retry());\n{ind}        }}\n{ind}        items.add(item);\n{ind}    }}\n{ind}    }} catch (ApiTransportException e) {{\n{ind}        streamMeta(meta, r.statusCode(), r.headers());\n{ind}        r.lastEventId().ifPresent(v -> meta.put(\"last_event_id\", v));\n{ind}        r.retry().ifPresent(v -> meta.put(\"retry\", v));\n{ind}        return transport(meta);\n{ind}    }}\n{ind}    streamMeta(meta, r.statusCode(), r.headers());\n{ind}    r.lastEventId().ifPresent(v -> meta.put(\"last_event_id\", v));\n{ind}    r.retry().ifPresent(v -> meta.put(\"retry\", v));\n{ind}}}\n{ind}com.fasterxml.jackson.databind.node.ObjectNode all = GeirsJson.object();\n{ind}all.set(\"events\", items);\n",
                data("e.data()")
            );
        }
        StreamKind::Lines => {
            let _ = write!(
                s,
                "{ind}try (r) {{\n{ind}    try {{\n{ind}    for (var e : r) {{\n{ind}        items.add({});\n{ind}    }}\n{ind}    }} catch (ApiTransportException e) {{\n{ind}        streamMeta(meta, r.statusCode(), r.headers());\n{ind}        return transport(meta);\n{ind}    }}\n{ind}    streamMeta(meta, r.statusCode(), r.headers());\n{ind}}}\n{ind}com.fasterxml.jackson.databind.node.ObjectNode all = GeirsJson.object();\n{ind}all.set(\"lines\", items);\n",
                data("e")
            );
        }
    }
    let _ = writeln!(s, "{ind}return okStream(all, meta);");
    s
}

fn convert(x: &Exprs, r: &ResponsePlan, call: &str) -> String {
    let ind = "                    ";
    match &r.shape {
        Shape::Nothing => format!("{ind}{call};\n{ind}return okNone();\n"),
        Shape::Value(_) | Shape::Stream { .. } => {
            if let Some(Payload::Stream(stream)) = r.success.first().map(|i| &i.payload) {
                return collect_stream(x, stream, call);
            }
            let ok = match r.success.first().map(|i| &i.payload) {
                Some(Payload::Text) => "okText(r)".to_owned(),
                Some(Payload::Bytes) => "okBytes(r)".to_owned(),
                Some(Payload::Json { ty, nullable }) => {
                    format!(
                        "okJson({})",
                        x.enc_call(&value_type(ty, *nullable), "r", &[])
                    )
                }
                _ => "okNone()".to_owned(),
            };
            format!("{ind}var r = {call};\n{ind}return {ok};\n")
        }
        Shape::Struct { name, .. } => {
            let mut s = format!("{ind}var r = {call};\n{ind}var b = r.body();\n");
            for item in &r.success {
                let ret = match &item.payload {
                    Payload::None => "okNone()".to_owned(),
                    Payload::Json { ty, nullable } => {
                        format!(
                            "okJson({})",
                            x.enc_call(&value_type(ty, *nullable), "v.value()", &[])
                        )
                    }
                    Payload::Text => "okText(v.value())".to_owned(),
                    Payload::Bytes | Payload::Stream(_) => "okBytes(v.value())".to_owned(),
                };
                let _ = writeln!(
                    s,
                    "{ind}if (b instanceof {name}.{} v) {{\n{ind}    return {ret};\n{ind}}}",
                    item.case
                );
            }
            let _ = writeln!(
                s,
                "{ind}throw new IllegalStateException(\"unknown body \" + b);"
            );
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_whole_identifiers() {
        assert_eq!(
            rename_ident(
                "ApiClient() ApiClientX ApiClient.Builder",
                "ApiClient",
                "ApiClient2"
            ),
            "ApiClient2() ApiClientX ApiClient2.Builder"
        );
    }
}
