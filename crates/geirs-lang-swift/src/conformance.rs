//! The Swift conformance runner: an executable target that imports a
//! generated `urlsession` client and runs the scenarios of one spec
//! (`docs/conformance.md` §3) against `geirs-mock`.
//!
//! ```text
//! <runner>/Sources/<Runner>/Runner.swift   one `case` per (operation, request content), from the client's plan
//! <runner> scenarios.json http://127.0.0.1:PORT
//!                          prints `FAIL <spec>/<scenario>: …` per failure, exits 1 on failure
//! ```
//!
//! `scenarios.json` is a `geirs_testkit::scenario::ScenarioFile` as JSON. The
//! calls are generated from the same plan as the client
//! ([`crate::urlsession::plan`]), with the same type expressions, so every
//! call is type-checked by the Swift compiler. Inputs are decoded from the
//! scenario's JSON into the parameter, body and part types with
//! `JSONDecoder`; results are re-encoded with `JSONEncoder` (the models'
//! codec) and compared semantically.

use std::fmt::Write as _;

use geirs_config::Target;
use geirs_core::Ir;
use geirs_plugin::{EmitCtx, Naming, Output};

use crate::SwiftNaming;
use crate::options::SwiftOptions;
use crate::roundtrip::JSON_VALUE;
use crate::urlsession::plan::{
    BodyPlan, BodyPlanKind, Holder, MethodPlan, OpPlan, PartPlan, PartValue, Payload, ResponsePlan,
    SchemeKind, Shape, plan,
};
use geirs_plugin::client::{StreamKind, uses_event_stream, uses_json_lines};

const MAIN: &str = include_str!("conformance_main.swift.txt");
/// Reading a `FileUpload` part (only when the module has the type).
const UPLOAD: &str = include_str!("conformance_upload.swift.txt");
/// Reading a `Nullable` part (only when the module has the type).
const NULLABLE: &str = include_str!("conformance_nullable.swift.txt");
/// Collecting an `EventStream` (only when the module has the type).
const EVENTS: &str = include_str!("conformance_events.swift.txt");
/// Collecting a `JsonLines` (only when the module has the type).
const LINES: &str = include_str!("conformance_lines.swift.txt");

pub fn with_emit_ctx<R>(ir: &Ir, target: &Target, f: impl FnOnce(&EmitCtx) -> R) -> R {
    geirs_plugin::with_emit_ctx(&crate::SWIFT, ir, target, f)
}

/// One runner of the conformance package.
#[derive(Debug)]
pub struct Runner {
    /// The generated package's directory, relative to the conformance
    /// package (`../fx-enums`); its last component is the package identity.
    pub package_path: String,
    /// The module (and library) name of the generated package.
    pub module: String,
    /// The name of the executable target.
    pub name: String,
    /// The text of its `Runner.swift`.
    pub source: String,
}

/// `(path, content)` of the package holding `runners` (without their
/// `Runner.swift`; the caller writes `Sources/<name>/Runner.swift`).
pub fn package(runners: &[Runner]) -> String {
    let mut deps = String::new();
    let mut targets = String::new();
    for r in runners {
        let identity = r
            .package_path
            .rsplit('/')
            .next()
            .unwrap_or(&r.package_path)
            .to_lowercase();
        deps.push_str(&format!("        .package(path: {:?}),\n", r.package_path));
        targets.push_str(&format!(
            "        .executableTarget(\n            name: {n:?},\n            dependencies: [.product(name: {m:?}, package: {identity:?})]\n        ),\n",
            n = r.name,
            m = r.module,
        ));
    }
    format!(
        "// swift-tools-version: 6.0\nimport PackageDescription\n\nlet package = Package(\n    name: \"geirs-conformance\",\n    platforms: [.macOS(.v12)],\n    dependencies: [\n{deps}    ],\n    targets: [\n{targets}    ],\n    swiftLanguageModes: [.v6]\n)\n"
    )
}

/// The text of the runner's `Runner.swift` for the client generated into
/// `out` (the whole generated tree) with `cx`.
pub fn harness(cx: &EmitCtx, _out: &Output) -> String {
    let options: SwiftOptions = cx.options().unwrap_or_default();
    let module = crate::project::module_name(cx, &options);
    let plan = plan(cx);
    let mut arms = String::new();
    for op in &plan.ops {
        for (i, m) in op.methods.iter().enumerate() {
            arms.push_str(&arm(op, m, &m.name, &op.response, "", i == 0));
        }
        if let Some(v) = &op.stream {
            for (i, (m, s)) in op.methods.iter().zip(&v.methods).enumerate() {
                arms.push_str(&arm(op, m, &s.name, &v.response, "stream:", i == 0));
            }
        }
    }
    let naming = SwiftNaming;
    let mut vars = String::new();
    let mut auth = String::new();
    let mut args = String::new();
    if plan.has_kind(|k| *k == SchemeKind::Bearer) {
        vars.push_str("    var bearer: String?\n");
        args.push_str(", bearerToken: bearer");
    }
    if plan.has_kind(|k| *k == SchemeKind::Basic) {
        vars.push_str("    var basic: (user: String, password: String)?\n");
        args.push_str(", basicAuth: basic");
    }
    if plan.has_kind(|k| matches!(k, SchemeKind::ApiKey { .. })) {
        vars.push_str("    var keys: [String: String] = [:]\n");
        args.push_str(", apiKeys: keys");
    }
    for s in &plan.schemes {
        let id = naming.string_literal(&s.id);
        match &s.kind {
            SchemeKind::Bearer => {
                let _ = writeln!(auth, "        case {id}:\n            bearer = value");
            }
            SchemeKind::Basic => {
                let _ = writeln!(
                    auth,
                    "        case {id}:\n            let pair = value.split(separator: \":\", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)\n            basic = (pair[0], pair.count > 1 ? pair[1] : \"\")"
                );
            }
            SchemeKind::ApiKey { .. } => {
                let _ = writeln!(auth, "        case {id}:\n            keys[{id}] = value");
            }
            SchemeKind::MutualTls => {}
        }
    }
    let credentials = if args.is_empty() {
        String::new()
    } else {
        format!(", credentials: Credentials({})", &args[2..])
    };
    let events = if uses_event_stream(cx.ir) { EVENTS } else { "" };
    let lines = if uses_json_lines(cx.ir) { LINES } else { "" };
    // The client's own names, when a model took the usual one.
    let mut main = MAIN
        .replace("//__EVENTS__\n", events)
        .replace("//__LINES__\n", lines);
    for (name, actual) in &plan.fixed {
        if *name != actual.as_str() {
            main = rename_ident(&main, name, actual);
        }
    }
    let parts: Vec<&PartPlan> = plan
        .ops
        .iter()
        .flat_map(|o| &o.methods)
        .filter_map(|m| match m.body.as_ref().map(|b| &b.kind) {
            Some(BodyPlanKind::Form { parts, .. } | BodyPlanKind::Inline { parts, .. }) => {
                Some(parts)
            }
            _ => None,
        })
        .flatten()
        .collect();
    let upload = if parts.iter().any(|p| p.value == PartValue::Upload) {
        UPLOAD
    } else {
        ""
    };
    let nullable = if parts.iter().any(|p| p.holder == Holder::Nullable) {
        NULLABLE
    } else {
        ""
    };
    main.replace("//__JSON__\n", JSON_VALUE)
        .replace("//__UPLOAD__\n", upload)
        .replace("//__NULLABLE__\n", nullable)
        .replace("__MODULE__", &module)
        .replace("    //__CREDENTIALS_VARS__\n", &vars)
        .replace("//__AUTH__\n", &auth)
        .replace("//__CREDENTIALS__", &credentials)
        .replace("//__ARMS__\n", &arms)
}

/// An argument label as a call site writes it: only `inout`, `var` and
/// `let` keep their backticks there, Swift warns on any other escape.
fn call_label(label: &str) -> &str {
    let bare = crate::naming::unescape(label);
    if matches!(bare, "inout" | "var" | "let") {
        label
    } else {
        bare
    }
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
    SwiftNaming.string_literal(s)
}

/// The `case` of one method: `name` with the responses `response`;
/// `prefix` is `stream:` for a `<op> stream` method.
fn arm(
    op: &OpPlan,
    m: &MethodPlan,
    name: &str,
    response: &ResponsePlan,
    prefix: &str,
    first: bool,
) -> String {
    let id = format!("{prefix}{}", op.op.id);
    let pattern = match (m.content, first) {
        (None, _) => lit(&format!("{id}|")),
        (Some(c), true) => format!(
            "{}, {}",
            lit(&format!("{id}|")),
            lit(&format!("{id}|{}", c.content_type))
        ),
        (Some(c), false) => lit(&format!("{id}|{}", c.content_type)),
    };
    let mut s = format!("    case {pattern}:\n");
    let mut args = Vec::new();
    for (i, pp) in op.params.iter().enumerate() {
        let var = format!("a{i}");
        let read = if pp.holder == Holder::Value {
            "req"
        } else {
            "opt"
        };
        let _ = writeln!(
            s,
            "        let {var} = try {read}({}.self, input, {})",
            pp.value_ty,
            lit(&pp.param.wire_name)
        );
        args.push(format!("{}: {var}", call_label(&pp.label)));
    }
    if let Some(b) = &m.body {
        s.push_str(&body(b));
        args.push(format!("{}: {}", b.arg, b.arg));
    }
    args.push("options: grOptions(input)".to_owned());
    let call = format!("client.{name}({})", args.join(", "));
    s.push_str("        do {\n");
    s.push_str(&convert(response, &call));
    s.push_str("        } catch {\n            return try failed(error)\n        }\n");
    s
}

fn body(b: &BodyPlan) -> String {
    let mut s = String::new();
    match &b.kind {
        BodyPlanKind::Json { value_ty, .. } => {
            let (f, t) = if b.optional {
                ("bodyJSONOpt", value_ty)
            } else {
                ("bodyJSON", &b.decl_ty)
            };
            let _ = writeln!(s, "        let body = try {f}({t}.self, input)");
        }
        BodyPlanKind::Text => {
            let f = if b.optional {
                "bodyTextOpt"
            } else {
                "bodyText"
            };
            let _ = writeln!(s, "        let body = try {f}(input)");
        }
        BodyPlanKind::Bytes => {
            let f = if b.optional {
                "bodyDataOpt"
            } else {
                "bodyData"
            };
            let _ = writeln!(s, "        let body = try {f}(input)");
        }
        BodyPlanKind::Form { parts, .. } | BodyPlanKind::Inline { parts, .. } => {
            let decl = b.decl_ty.to_string();
            let ty = decl.trim_end_matches('?');
            s.push_str("        let parts = try bodyParts(input)\n");
            let _ = writeln!(s, "        let {}: {} = {}", b.arg, b.decl_ty, {
                let mut init = format!("{ty}(\n");
                for (i, p) in parts.iter().enumerate() {
                    let comma = if i + 1 < parts.len() { "," } else { "" };
                    let _ = writeln!(init, "            {}: {}{comma}", p.field, part(p));
                }
                init.push_str("        )");
                if b.optional {
                    format!("parts.isEmpty ? nil : {init}")
                } else {
                    init
                }
            });
        }
    }
    s
}

/// The expression reading one field of the form from the parts.
fn part(p: &PartPlan) -> String {
    let wire = lit(&p.part.wire_name);
    let read = if p.value == PartValue::Upload {
        "uploadPart".to_owned()
    } else {
        format!("{{ try decodePart($0, {}.self) }}", p.item_ty)
    };
    let f = match (p.holder, p.array) {
        (Holder::Value, false) => "partOne",
        (Holder::Value, true) => "partAll",
        (Holder::Optional, false) => "partMaybe",
        (Holder::Optional, true) => "partAllMaybe",
        (Holder::Nullable, false) => "partNullable",
        (Holder::Nullable, true) => "partAllNullable",
    };
    format!("try {f}(parts, {wire}, {read})")
}

fn convert(r: &ResponsePlan, call: &str) -> String {
    match &r.shape {
        Shape::Nothing => format!("            try await {call}\n            return okNone()\n"),
        Shape::Stream { kind, .. } => {
            let stream = r.success.iter().find_map(|i| match &i.payload {
                Payload::Stream(s) => Some(s),
                _ => None,
            });
            let collect = match (kind, stream.and_then(|s| s.item_type())) {
                (StreamKind::Lines, _) => "try await okLines(r) { try grJSONValue($0) }",
                (StreamKind::Sse, Some(_)) => "try await okEvents(r) { try grJSONData($0) }",
                (StreamKind::Sse, None) => "try await okEvents(r) { grTextData($0) }",
            };
            format!("            let r = try await {call}\n            return {collect}\n")
        }
        Shape::Value(_) => {
            let ok = match r.success.first().map(|i| &i.payload) {
                Some(Payload::Text) => "okText(r)",
                Some(Payload::Bytes) => "okBytes(r)",
                _ => "try okJSON(r)",
            };
            format!("            let r = try await {call}\n            return {ok}\n")
        }
        Shape::Struct { .. } => {
            let mut s =
                format!("            let r = try await {call}\n            switch r.body {{\n");
            for item in &r.success {
                let (pattern, ret) = match &item.payload {
                    Payload::None => (format!(".{}", item.case), "okNone()".to_owned()),
                    Payload::Json { .. } => {
                        (format!(".{}(let v)", item.case), "try okJSON(v)".to_owned())
                    }
                    Payload::Text => (format!(".{}(let v)", item.case), "okText(v)".to_owned()),
                    Payload::Bytes | Payload::Stream(_) => {
                        (format!(".{}(let v)", item.case), "okBytes(v)".to_owned())
                    }
                };
                let _ = write!(
                    s,
                    "            case {pattern}:\n                return {ret}\n"
                );
            }
            s.push_str("            }\n");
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
            rename_ident("Client() ClientX Client", "Client", "Client2"),
            "Client2() ClientX Client2"
        );
    }
}
