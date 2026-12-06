//! Renders the `httpclient` client: `ApiClient.java`, its support classes
//! and the per-operation classes.
//!
//! The plan (`plan.rs`) decides names, argument lists and response shapes;
//! this module writes the statements. Values reach the models only through
//! `cx.codec()` snippets (`GeirsJson.toText(…)`, `GeirsJson.toBytes(…)`,
//! `GeirsJson.fromBytes(bytes, Pet::decodeJson)`, `form.file()`); the files
//! live in the models' package, so the snippets need no qualification.

use std::collections::BTreeMap;

use geirs_core::diag::codes;
use geirs_core::{
    ApiKeyLocation, Diagnostic, Ir, Operation, ParamLocation, ParamStyle, PathSegment, StatusCode,
    TypeRef,
};
use geirs_plugin::client::{
    ErrorValue, StatusTest, StreamKind, StreamPayload, TextForm, ValueEncoding, accept_header,
    event_decl_table, status_label, uses_event_stream, uses_event_union, uses_json_lines,
    value_type,
};
use geirs_plugin::{EmitCtx, Output, PartKind, Result};
use serde::Serialize;

use super::AsyncMode;
use super::plan::{
    BodyPlan, BodyPlanKind, Companions, Holder, MethodPlan, OpPlan, ParamPlan, PartPlan, PartValue,
    Payload, Plan, ResponseItem, ResponsePlan, SchemeKind, Shape, body_is_nullable, plan,
    stream_payload,
};
use crate::docs::{self, SUPPRESS_DEPRECATION};
use geirs_plugin::client::mentions_deprecated;

use crate::options::JavaOptions;
use crate::types::{is_primitive, type_in};

/// What a method returns: the primary responses or the stream alternative.
struct Variant<'p> {
    response: &'p ResponsePlan,
    stream: Option<StreamPayload>,
    accept: Option<String>,
    alternative: bool,
}

#[derive(Serialize)]
struct SchemeListView {
    doc: Vec<String>,
}

#[derive(Serialize)]
struct SchemeRowView {
    id: String,
    kind: &'static str,
    place: &'static str,
    name: String,
}

#[derive(Serialize)]
struct ClientView {
    package: String,
    n: BTreeMap<&'static str, String>,
    annotations: Vec<String>,
    client_doc: Vec<String>,
    bearer: Option<SchemeListView>,
    basic: Option<SchemeListView>,
    api_key: Option<SchemeListView>,
    schemes: Vec<SchemeRowView>,
    api_key_ids: Vec<String>,
    operations: Vec<String>,
    /// Some operation streams: the client has the streaming senders.
    streams: bool,
}

#[derive(Serialize)]
struct SupportView<'v> {
    package: &'v str,
    n: &'v BTreeMap<&'static str, String>,
    class: &'static str,
    schemes: bool,
    multipart: bool,
    form: bool,
    /// Some operation streams (`GeirsHttp` has the stream helpers).
    streams: bool,
    /// Some operation streams named events.
    events: bool,
}

#[derive(Serialize)]
struct FileView {
    package: String,
    doc: Vec<String>,
    annotations: Vec<String>,
    header: String,
    body: Vec<String>,
    footer: String,
}

/// Statement lines with four-space indentation.
struct Code {
    lines: Vec<String>,
    depth: usize,
}

impl Code {
    fn new(depth: usize) -> Self {
        Self {
            lines: Vec::new(),
            depth,
        }
    }

    fn line(&mut self, s: impl AsRef<str>) {
        self.lines
            .push(format!("{}{}", "    ".repeat(self.depth), s.as_ref()));
    }

    /// A line ending in `{`; what follows is nested.
    fn open(&mut self, s: impl AsRef<str>) {
        self.line(s);
        self.depth += 1;
    }

    fn close(&mut self) {
        self.depth = self.depth.saturating_sub(1);
        self.line("}");
    }
}

/// The exception classes, in file order.
const EXCEPTIONS: &[&str] = &[
    "ApiException",
    "ApiStatusException",
    "UnexpectedStatusException",
    "ResponseDecodeException",
    "MissingCredentialsException",
    "ApiTransportException",
];

pub(super) fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: JavaOptions = cx.options()?;
    let package = crate::project::package_name(cx, &options);
    let plan = plan(cx);
    for (name, actual) in &plan.collisions {
        cx.emit(
            Diagnostic::new(
                codes::I_NAME_COLLISION,
                None,
                format!(
                    "a model is named `{name}`, like a class of the `httpclient` client; the client's is `{actual}`"
                ),
            )
            .with_hint("rename the schema for this target with `[targets.names]` to keep the usual name"),
        );
    }
    let g = Gen {
        cx,
        ir: cx.ir,
        plan: &plan,
        options,
        package: package.clone(),
    };
    let mut operations = Vec::new();
    for op in &plan.ops {
        g.op(op, &mut operations, out)?;
    }
    let sse = uses_event_stream(cx.ir);
    let lines = uses_json_lines(cx.ir);
    let streams = sse || lines;
    let schemes = g.scheme_rows();
    let api_key_ids = plan
        .schemes
        .iter()
        .filter(|s| matches!(s.kind, SchemeKind::ApiKey { .. }))
        .map(|s| g.lit(&s.id))
        .collect();
    let view = ClientView {
        package: package.clone(),
        n: plan.fixed.clone(),
        annotations: Vec::new(),
        client_doc: g.client_doc(),
        bearer: g.scheme_list(|k| *k == SchemeKind::Bearer),
        basic: g.scheme_list(|k| *k == SchemeKind::Basic),
        api_key: g.scheme_list(|k| matches!(k, SchemeKind::ApiKey { .. })),
        schemes,
        api_key_ids,
        operations,
        streams,
    };
    out.add(
        g.file_path(&plan.name("ApiClient")),
        cx.render("httpclient/ApiClient.java.jinja", &view)?,
    )?;
    let has_schemes = plan.has_kind(|k| !matches!(k, SchemeKind::MutualTls));
    let support = |class: &'static str| SupportView {
        package: &package,
        n: &plan.fixed,
        class,
        schemes: has_schemes,
        multipart: g.uses_body(true),
        form: g.uses_body(false),
        streams,
        events: uses_event_union(cx.ir),
    };
    out.add(
        g.file_path(&plan.name("RequestOptions")),
        cx.render(
            "httpclient/RequestOptions.java.jinja",
            &support("RequestOptions"),
        )?,
    )?;
    for class in EXCEPTIONS {
        if *class == "MissingCredentialsException" && !has_schemes {
            continue;
        }
        out.add(
            g.file_path(&plan.name(class)),
            cx.render("httpclient/exceptions.java.jinja", &support(class))?,
        )?;
    }
    for (class, used) in [
        ("SseEvent", sse),
        ("EventStream", sse),
        ("JsonLines", lines),
    ] {
        if used {
            out.add(
                g.file_path(&plan.name(class)),
                cx.render("httpclient/streams.java.jinja", &support(class))?,
            )?;
        }
    }
    out.add(
        g.file_path(&plan.name("GeirsHttp")),
        cx.render("httpclient/GeirsHttp.java.jinja", &support("GeirsHttp"))?,
    )?;
    Ok(())
}

struct Gen<'c, 'a> {
    cx: &'c EmitCtx<'a>,
    ir: &'a Ir,
    plan: &'c Plan<'a>,
    options: JavaOptions,
    package: String,
}

impl Gen<'_, '_> {
    fn lit(&self, s: &str) -> String {
        self.cx.naming().string_literal(s)
    }

    fn name(&self, name: &str) -> String {
        self.plan.name(name)
    }

    fn file_path(&self, class: &str) -> String {
        crate::project::source_file(self.cx, &self.options, class)
    }

    fn client_doc(&self) -> Vec<String> {
        let info = &self.ir.info;
        let client = self.name("ApiClient");
        docs::javadoc(
            "",
            &geirs_core::Doc::default(),
            &[
                format!(
                    "{client} calls the operations of {} {}: one method per operation.",
                    docs::escape(&info.title.replace('\n', " ")),
                    docs::escape(&info.version.replace('\n', " "))
                ),
                format!(
                    "Build one with {{@link #builder(String)}}; it is immutable and safe to share between threads. Every method has an overload ending with {{@link {}}}, settings of that call only: its headers and timeout win over the client's. Errors are unchecked: {{@link {}}} and its subclasses.",
                    self.name("RequestOptions"),
                    self.name("ApiException")
                ),
            ],
            &[],
        )
    }

    fn uses_body(&self, multipart: bool) -> bool {
        self.plan.ops.iter().any(|o| {
            o.methods.iter().any(|m| {
                matches!(&m.body, Some(BodyPlan { kind: BodyPlanKind::Form { multipart: mp, .. } | BodyPlanKind::Inline { multipart: mp, .. }, .. }) if *mp == multipart)
            })
        })
    }

    fn scheme_list(&self, f: impl Fn(&SchemeKind) -> bool) -> Option<SchemeListView> {
        let schemes: Vec<_> = self.plan.schemes.iter().filter(|s| f(&s.kind)).collect();
        if schemes.is_empty() {
            return None;
        }
        let mut doc = vec!["* <ul>".to_owned()];
        for s in schemes {
            let what = s.describe(docs::code);
            let summary = s
                .doc
                .summary
                .as_deref()
                .or(s.doc.description.as_deref())
                .and_then(|d| d.lines().next())
                .map(|l| format!(" ({})", docs::escape(l.trim())))
                .unwrap_or_default();
            doc.push(format!("* <li>{}: {what}{summary}</li>", docs::code(&s.id)));
        }
        doc.push("* </ul>".to_owned());
        Some(SchemeListView { doc })
    }

    fn scheme_rows(&self) -> Vec<SchemeRowView> {
        self.plan
            .schemes
            .iter()
            .filter_map(|s| {
                let (kind, place, name) = match &s.kind {
                    SchemeKind::Bearer => ("bearer", "HEADER", String::new()),
                    SchemeKind::Basic => ("basic", "HEADER", String::new()),
                    SchemeKind::ApiKey {
                        location,
                        wire_name,
                    } => (
                        "apiKey",
                        match location {
                            ApiKeyLocation::Header => "HEADER",
                            ApiKeyLocation::Query => "QUERY",
                            ApiKeyLocation::Cookie => "COOKIE",
                        },
                        wire_name.clone(),
                    ),
                    SchemeKind::MutualTls => return None,
                };
                Some(SchemeRowView {
                    id: self.lit(&s.id),
                    kind,
                    place,
                    name: self.lit(&name),
                })
            })
            .collect()
    }

    fn file(&self, class: &str, view: &FileView, out: &mut Output) -> Result<()> {
        out.add(
            self.file_path(class),
            self.cx.render("httpclient/file.java.jinja", view)?,
        )?;
        Ok(())
    }

    // -- one operation ------------------------------------------------------------

    fn op(&self, plan: &OpPlan, operations: &mut Vec<String>, out: &mut Output) -> Result<()> {
        let primary = Variant {
            response: &plan.response,
            stream: stream_payload(&plan.response),
            accept: accept_header(plan.op),
            alternative: false,
        };
        for m in &plan.methods {
            let mut code = self.method(plan, m, &primary);
            let extra = self.cx.after_operation(plan.op)?;
            code.push_str(&extra);
            operations.push(code.trim_end().to_owned());
            if let Some(BodyPlan {
                kind:
                    BodyPlanKind::Inline {
                        type_name,
                        multipart,
                        parts,
                    },
                ..
            }) = &m.body
            {
                self.inline_record(m, type_name, *multipart, parts, out)?;
            }
        }
        if let Some(alt) = &plan.stream {
            let v = Variant {
                response: &alt.response,
                stream: stream_payload(&alt.response),
                accept: Some(alt.accept.clone()),
                alternative: true,
            };
            for m in &alt.methods {
                let mut code = self.method(plan, m, &v);
                code.push_str(&self.cx.after_operation(plan.op)?);
                operations.push(code.trim_end().to_owned());
            }
        }
        if let Some(class) = &plan.params_type {
            self.params_class(plan, class, out)?;
        }
        if let Shape::Struct { name, .. } = &plan.response.shape {
            self.response_record(plan, name, out)?;
        }
        Ok(())
    }

    fn method_names(plan: &OpPlan) -> String {
        let names: Vec<String> = plan.methods.iter().map(|m| docs::code(&m.name)).collect();
        match names.as_slice() {
            [one] => one.clone(),
            [init @ .., last] => format!("{} and {last}", init.join(", ")),
            [] => String::new(),
        }
    }

    fn deprecation(&self, uses: bool) -> Vec<String> {
        if uses {
            vec![SUPPRESS_DEPRECATION.to_owned()]
        } else {
            Vec::new()
        }
    }

    fn params_class(&self, plan: &OpPlan, class: &str, out: &mut Output) -> Result<()> {
        let mut body = Vec::new();
        let props: Vec<&ParamPlan> = plan.params.iter().filter(|p| !p.required).collect();
        for p in &props {
            body.push(format!("    private {} {};", p.value_ty, p.name));
        }
        body.push(String::new());
        body.push("    /** No parameters set: none is sent. */".into());
        body.push(format!("    public {class}() {{}}"));
        for p in &props {
            body.push(String::new());
            body.push("    /**".into());
            body.push(format!("     * Sets {}.", self.param_text(p)));
            body.push("     *".into());
            body.push(format!(
                "     * @param {} the value; {{@code null}} sends nothing",
                p.name
            ));
            body.push("     * @return these parameters".into());
            body.push("     */".into());
            body.push(format!(
                "    public {class} {0}({1} {0}) {{",
                p.name, p.value_ty
            ));
            body.push(format!("        this.{0} = {0};", p.name));
            body.push("        return this;".into());
            body.push("    }".into());
            body.push(String::new());
            body.push("    /**".into());
            body.push(format!("     * The value of {}.", self.param_text(p)));
            body.push("     *".into());
            body.push("     * @return the value, or {@code null} when not set".into());
            body.push("     */".into());
            body.push(format!("    public {} {}() {{", p.value_ty, p.name));
            body.push(format!("        return this.{};", p.name));
            body.push("    }".into());
        }
        let uses = props
            .iter()
            .any(|p| mentions_deprecated(self.ir, &p.param.ty));
        self.file(
            class,
            &FileView {
                package: self.package.clone(),
                doc: docs::javadoc(
                    "",
                    &geirs_core::Doc::default(),
                    &[format!(
                        "The optional parameters of {}: the ones not set are not sent.",
                        Self::method_names(plan)
                    )],
                    &[],
                ),
                annotations: self.deprecation(uses),
                header: format!("public final class {class} {{"),
                body,
                footer: "}".into(),
            },
            out,
        )
    }

    fn response_record(&self, plan: &OpPlan, name: &str, out: &mut Output) -> Result<()> {
        let items = &plan.response.success;
        let mut shadow: Vec<String> = items.iter().map(|i| i.case.clone()).collect();
        shadow.push("Body".into());
        let mut body = Vec::new();
        let permits: Vec<String> = items.iter().map(|i| format!("{name}.{}", i.case)).collect();
        body.push(format!(
            "    /** The body of a {{@link {name}}}: one record per documented success status. */"
        ));
        body.push(format!(
            "    public sealed interface Body permits {} {{}}",
            permits.join(", ")
        ));
        let mut uses = false;
        for item in items {
            let what = format!(
                "The body when the status is {}.{}",
                status_label(item.status, |c| format!("{{@code {c}}}")),
                if matches!(item.status, StatusCode::Range { .. }) {
                    " The exact status is in {@code statusCode}."
                } else {
                    ""
                }
            );
            body.push(String::new());
            match &item.payload {
                Payload::None => {
                    body.push(format!("    /** {what} */"));
                    body.push(format!(
                        "    public record {}() implements Body {{}}",
                        item.case
                    ));
                }
                p => {
                    let ty = match p {
                        Payload::Json { ty, nullable } => {
                            let ty = &value_type(ty, *nullable);
                            uses |= mentions_deprecated(self.ir, ty);
                            type_in(self.cx, ty, &shadow, &self.package)
                        }
                        Payload::Text => "String".to_owned(),
                        _ => "byte[]".to_owned(),
                    };
                    body.push("    /**".into());
                    body.push(format!("     * {what}"));
                    body.push("     *".into());
                    body.push("     * @param value the body".into());
                    body.push("     */".into());
                    body.push(format!(
                        "    public record {}({ty} value) implements Body {{}}",
                        item.case
                    ));
                }
            }
        }
        self.file(
            name,
            &FileView {
                package: self.package.clone(),
                doc: docs::javadoc(
                    "",
                    &geirs_core::Doc::default(),
                    &[format!(
                        "The successful response of {}: its status, its headers and its body.",
                        Self::method_names(plan)
                    )],
                    &[
                        "@param statusCode the HTTP status code".into(),
                        "@param headers the response headers".into(),
                        "@param body the body, by the status that came back".into(),
                    ],
                ),
                annotations: self.deprecation(uses),
                header: format!(
                    "public record {name}(int statusCode, java.net.http.HttpHeaders headers, {name}.Body body) {{"
                ),
                body,
                footer: "}".into(),
            },
            out,
        )
    }

    fn inline_record(
        &self,
        m: &MethodPlan,
        name: &str,
        multipart: bool,
        parts: &[PartPlan],
        out: &mut Output,
    ) -> Result<()> {
        let mut params = Vec::new();
        let mut components = Vec::new();
        let mut checks = Vec::new();
        for p in parts {
            let what = if multipart { "part" } else { "field" };
            let mut text = vec![format!(
                "sent as the {what} {}",
                docs::code(&p.part.wire_name)
            )];
            if p.holder != Holder::Value {
                text.push("({@code null}: not sent)".into());
            }
            if let Some(c) = docs::constraints_line(&p.part.constraints) {
                text.push(c);
            }
            params.push(format!("@param {} {}", p.field, text.join(" ")));
            let decl = p.decl_ty();
            if p.holder == Holder::Value && !is_primitive(&decl.to_string()) {
                checks.push(format!(
                    "        java.util.Objects.requireNonNull({0}, {1});",
                    p.field,
                    self.lit(&p.field)
                ));
            }
            components.push(format!("{decl} {}", p.field));
        }
        let mut body = Vec::new();
        if !checks.is_empty() {
            body.push("    /**".into());
            body.push("     * Checks the required parts.".into());
            body.push("     */".into());
            body.push(format!("    public {name} {{"));
            body.extend(checks);
            body.push("    }".into());
        }
        let media = m.content.map_or("", |c| c.content_type.as_str());
        self.file(
            name,
            &FileView {
                package: self.package.clone(),
                doc: docs::javadoc(
                    "",
                    &geirs_core::Doc::default(),
                    &[format!(
                        "The {} body of {}.",
                        docs::escape(media),
                        docs::code(&m.name)
                    )],
                    &params,
                ),
                annotations: self
                    .deprecation(parts.iter().any(|p| mentions_deprecated(self.ir, p.item))),
                header: format!("public record {name}({}) {{", components.join(", ")),
                body,
                footer: "}".into(),
            },
            out,
        )
    }

    // -- one method ---------------------------------------------------------------

    /// The doc paragraph of a streaming method.
    fn stream_doc(&self, op: &Operation, s: &StreamPayload, alternative: bool) -> String {
        let mut doc = String::from(
            "Streams the response; the stream has {@code statusCode()} and {@code headers()}",
        );
        if s.kind == StreamKind::Sse {
            doc.push_str(
                ", and {@code lastEventId()} and {@code retry()} for what the server sent (to resume, pass {@code Last-Event-ID} with {@code RequestOptions.header}; the client does not reconnect)",
            );
        }
        doc.push('.');
        let mut declared: Vec<String> = op
            .responses
            .iter()
            .filter(|r| r.status.is_success())
            .flat_map(|r| r.headers.iter().map(|h| docs::code(&h.wire_name)))
            .collect();
        declared.dedup();
        if !declared.is_empty() {
            doc.push_str(&format!(" Declared headers: {}.", declared.join(", ")));
        }
        if alternative {
            doc.push_str(" This method streams the response instead of returning it as JSON.");
        }
        doc
    }

    fn param_text(&self, pp: &ParamPlan) -> String {
        let p = pp.param;
        let location = match p.location {
            ParamLocation::Path => "path",
            ParamLocation::Query => "query",
            ParamLocation::Header => "header",
            ParamLocation::Cookie => "cookie",
        };
        format!("the {location} parameter {}", docs::code(&p.wire_name))
    }

    fn param_doc(&self, pp: &ParamPlan) -> String {
        let p = pp.param;
        let own = p
            .doc
            .summary
            .as_deref()
            .or(p.doc.description.as_deref())
            .and_then(|d| d.lines().map(str::trim).find(|l| !l.is_empty()))
            .map(|l| format!("{} (", docs::escape(l.trim_end_matches('.'))))
            .unwrap_or_default();
        let close = if own.is_empty() { "" } else { ")" };
        let mut text = format!("{own}sent as {}{close}", self.param_text(pp));
        if pp.holder == Holder::Optional {
            text.push_str("; {@code null} sends nothing");
        }
        if p.deprecated {
            text.push_str("; deprecated");
        }
        format!("@param {} {text}", pp.name)
    }

    /// The method and its overloads.
    fn method(&self, plan: &OpPlan, m: &MethodPlan, v: &Variant) -> String {
        let op = plan.op;
        let shape = &v.response.shape;
        let http = self.name("GeirsHttp");
        let options_ty = self.name("RequestOptions");
        let mut c = Code::new(2);
        // Required references are checked before anything is built.
        for pp in plan
            .params
            .iter()
            .filter(|p| p.required && p.holder != Holder::Optional)
        {
            if !is_primitive(&pp.decl_ty.to_string()) {
                c.line(format!(
                    "java.util.Objects.requireNonNull({0}, {1});",
                    pp.name,
                    self.lit(&pp.name)
                ));
            }
        }
        if let Some(b) = &m.body
            && !b.optional
            && !body_is_nullable(b)
        {
            c.line(format!(
                "java.util.Objects.requireNonNull({0}, {1});",
                b.arg,
                self.lit(b.arg)
            ));
        }
        c.line(format!(
            "{http}.Request _rb = new {http}.Request({});",
            self.lit(op.method.as_http())
        ));
        self.auth(&mut c, plan);
        if let Some(accept) = &v.accept {
            c.line(format!(
                "_rb.headers.set(\"Accept\", {});",
                self.lit(accept)
            ));
        }
        if op.path.segments.is_empty() {
            c.line("_rb.addPath(\"/\");");
        }
        for seg in &op.path.segments {
            match seg {
                PathSegment::Literal { value } => {
                    c.line(format!("_rb.addPath({});", self.lit(value)));
                }
                PathSegment::Param { wire_name } => {
                    if let Some(pp) = plan
                        .params
                        .iter()
                        .find(|p| geirs_plugin::client::is_path_param(p.param, wire_name))
                    {
                        self.param(&mut c, pp);
                    }
                }
            }
        }
        for pp in &plan.params {
            if pp.param.location != ParamLocation::Path {
                self.param(&mut c, pp);
            }
        }
        if let Some(b) = &m.body {
            self.body(&mut c, m, b);
        }
        c.line("return _rb;");
        let mut r = Code::new(2);
        self.responses(&mut r, plan, v);
        let stream = v.stream.as_ref();
        let (send, send_async, resp_ty) = if stream.is_some() {
            (
                "geirsSendStream",
                "geirsSendStreamAsync",
                "java.net.http.HttpResponse<java.io.InputStream>",
            )
        } else {
            (
                "geirsSend",
                "geirsSendAsync",
                "java.net.http.HttpResponse<byte[]>",
            )
        };
        let mode = self.async_mode();

        // Signatures.
        let mut args: Vec<(String, String)> = plan
            .params
            .iter()
            .filter(|p| p.required)
            .map(|p| (p.decl_ty.to_string(), p.name.clone()))
            .collect();
        let params_arg = plan
            .params_type
            .as_ref()
            .map(|c| (c.clone(), "params".to_owned()));
        let mut with_params = args.clone();
        if let Some(p) = &params_arg {
            with_params.push(p.clone());
        }
        if let Some(b) = &m.body {
            args.push((b.decl_ty.to_string(), b.arg.to_owned()));
            with_params.push((b.decl_ty.to_string(), b.arg.to_owned()));
        }
        let mut full = with_params.clone();
        full.push((options_ty.clone(), "options".to_owned()));
        let ret = match shape {
            Shape::Nothing => "void".to_owned(),
            Shape::Value(t) | Shape::Stream { value: t, .. } => t.clone(),
            Shape::Struct { name, .. } => name.clone(),
        };
        // What the response helper returns (`Void` for no value).
        let value_ty = if ret == "void" {
            "Void".to_owned()
        } else {
            ret.clone()
        };
        let future_ty = format!("java.util.concurrent.CompletableFuture<{value_ty}>");

        // Docs.
        let mut extra = Vec::new();
        if let Some(s) = stream {
            extra.push(self.stream_doc(op, s, v.alternative));
        }
        if let Some(content) = m.content
            && plan.methods.len() > 1
        {
            extra.push(format!(
                "Sends the body as {}.",
                docs::escape(&content.content_type)
            ));
        }
        let mut doc = vec![format!(
            "    /**\n     * Sends {} {}.",
            op.method.as_http(),
            docs::escape(&op.path.template)
        )];
        let rest = docs::javadoc("    ", &op.doc, &extra, &[]);
        // Splice the operation's own doc after the first line.
        if rest.len() > 2 {
            doc.push("     *".to_owned());
            for (i, l) in rest[1..rest.len() - 1].iter().enumerate() {
                if i == 0 {
                    let text = l.trim_start().trim_start_matches("* ").to_owned();
                    doc.push(format!("     * <p>{text}"));
                } else {
                    doc.push(l.clone());
                }
            }
        }
        let tags: Vec<String> = plan
            .params
            .iter()
            .filter(|p| p.required)
            .map(|pp| self.param_doc(pp))
            .collect();
        let params_tag = plan.params_type.as_ref().map(|class| {
            format!(
                "@param params the optional parameters ({{@link {class}}}), or {{@code null}} for none"
            )
        });
        let body_tag = m.body.as_ref().map(|b| {
            let opt = if b.optional {
                "; {@code null} sends none"
            } else if body_is_nullable(b) {
                "; {@code null} is sent as JSON {@code null}"
            } else {
                ""
            };
            format!("@param {} the request body{opt}", b.arg)
        });
        let ret_tag = match shape {
            Shape::Nothing => None,
            Shape::Stream { .. } => Some(
                "@return the stream; iterate it and close it (try-with-resources), which ends the response".to_owned(),
            ),
            Shape::Value(_) => Some("@return the response body".to_owned()),
            Shape::Struct { .. } => {
                Some("@return the status, the headers and the body of the response".to_owned())
            }
        };
        let async_ret_tag = match shape {
            Shape::Nothing => "@return a future completed with {@code null} on success".to_owned(),
            Shape::Stream { .. } => {
                "@return a future of the stream, completed when the response headers arrive; close the stream".to_owned()
            }
            Shape::Value(_) => "@return a future of the response body".to_owned(),
            Shape::Struct { .. } => {
                "@return a future of the status, the headers and the body of the response"
                    .to_owned()
            }
        };
        let decode_what = if stream.is_some() {
            "for an item that does not decode (thrown while iterating)"
        } else {
            "for a success body that does not decode"
        };
        let throws = [
            format!(
                "@throws {} for a documented error status",
                self.name("ApiStatusException")
            ),
            format!(
                "@throws {} for another status",
                self.name("UnexpectedStatusException")
            ),
            format!(
                "@throws {} {decode_what}",
                self.name("ResponseDecodeException")
            ),
            format!(
                "@throws {} when the exchange fails",
                self.name("ApiTransportException")
            ),
        ];
        let deprecated_tag = op
            .deprecated
            .then(|| "@deprecated this operation is deprecated in the API description".to_owned());
        let mut annotations = Vec::new();
        if op.deprecated {
            annotations.push("    @Deprecated".to_owned());
        }
        if m.uses_deprecated && !op.deprecated {
            annotations.push(format!("    {SUPPRESS_DEPRECATION}"));
        }
        let helper_annotations: Vec<String> = if m.uses_deprecated {
            vec![format!("    {SUPPRESS_DEPRECATION}")]
        } else {
            Vec::new()
        };

        let render_doc = |with_options: bool, with_params: bool, is_async: bool| {
            let mut all = tags.clone();
            if with_params && let Some(t) = &params_tag {
                all.push(t.clone());
            }
            all.extend(body_tag.iter().cloned());
            if with_options {
                all.push("@param options settings of this call only".to_owned());
            }
            if is_async {
                all.push(async_ret_tag.clone());
            } else {
                all.extend(ret_tag.iter().cloned());
                all.extend(throws.iter().cloned());
            }
            all.extend(deprecated_tag.iter().cloned());
            let mut lines = doc.clone();
            if is_async {
                lines.push("     *".to_owned());
                lines.push(format!(
                    "     * <p>Asynchronous: on {{@code HttpClient.sendAsync}}. The future completes exceptionally with the same {{@link {}}} subclasses the synchronous method throws; canceling it cancels the request.",
                    self.name("ApiException")
                ));
            }
            lines.push("     *".to_owned());
            for t in all {
                lines.push(format!("     * {t}"));
            }
            lines.push("     */".to_owned());
            lines
        };

        let signature = |ret: &str, name: &str, list: &[(String, String)]| -> String {
            let one = list
                .iter()
                .map(|(t, n)| format!("{t} {n}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("    public {ret} {name}({one})")
        };
        let names_of = |list: &[(String, String)]| -> Vec<String> {
            list.iter().map(|(_, n)| n.clone()).collect()
        };
        let call =
            |name: &str, list: &[(String, String)], extra_params: bool, ret: &str| -> String {
                let mut names = names_of(list);
                if extra_params {
                    // The `params` argument goes before the body.
                    let at = plan.params.iter().filter(|p| p.required).count();
                    names.insert(at, "null".to_owned());
                }
                names.push(format!("{options_ty}.none()"));
                let ret_kw = if ret == "void" { "" } else { "return " };
                format!("        {ret_kw}{name}({});", names.join(", "))
            };
        let request_call = format!("{}({})", m.request_fn(), names_of(&with_params).join(", "));
        let mut s = String::new();
        let emit = |s: &mut String,
                    doc: Vec<String>,
                    annotations: &[String],
                    sig: String,
                    body: &[String]| {
            for l in doc.iter().chain(annotations) {
                s.push_str(l);
                s.push('\n');
            }
            s.push_str(&sig);
            s.push_str(" {\n");
            for l in body {
                s.push_str(l);
                s.push('\n');
            }
            s.push_str("    }\n");
        };
        let mut first = true;
        let mut sep = |s: &mut String| {
            if !first {
                s.push('\n');
            }
            first = false;
        };
        if mode != AsyncMode::Async {
            let ret_kw = if ret == "void" { "" } else { "return " };
            sep(&mut s);
            emit(
                &mut s,
                render_doc(true, true, false),
                &annotations,
                signature(&ret, &m.name, &full),
                &[format!(
                    "        {ret_kw}{}({send}({request_call}, options, {}));",
                    m.response_fn(),
                    self.lit(op.id.as_str())
                )],
            );
            sep(&mut s);
            emit(
                &mut s,
                render_doc(false, true, false),
                &annotations,
                signature(&ret, &m.name, &with_params),
                &[call(&m.name, &with_params, false, &ret)],
            );
            if params_arg.is_some() {
                sep(&mut s);
                emit(
                    &mut s,
                    render_doc(false, false, false),
                    &annotations,
                    signature(&ret, &m.name, &args),
                    &[call(&m.name, &args, true, &ret)],
                );
            }
        }
        if mode != AsyncMode::Sync {
            sep(&mut s);
            emit(
                &mut s,
                render_doc(true, true, true),
                &annotations,
                signature(&future_ty, m.async_name(), &full),
                &[format!(
                    "        return {send_async}(() -> {request_call}, options, {}, this::{});",
                    self.lit(op.id.as_str()),
                    m.response_fn()
                )],
            );
            sep(&mut s);
            emit(
                &mut s,
                render_doc(false, true, true),
                &annotations,
                signature(&future_ty, m.async_name(), &with_params),
                &[call(m.async_name(), &with_params, false, &future_ty)],
            );
            if params_arg.is_some() {
                sep(&mut s);
                emit(
                    &mut s,
                    render_doc(false, false, true),
                    &annotations,
                    signature(&future_ty, m.async_name(), &args),
                    &[call(m.async_name(), &args, true, &future_ty)],
                );
            }
        }
        // The helpers both variants share.
        let params_list = with_params
            .iter()
            .map(|(t, n)| format!("{t} {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        sep(&mut s);
        emit(
            &mut s,
            vec![format!(
                "    /** Builds the request of {}. */",
                docs::code(&m.name)
            )],
            &helper_annotations,
            format!(
                "    private {}.Request {}({params_list})",
                self.name("GeirsHttp"),
                m.request_fn()
            ),
            &c.lines,
        );
        sep(&mut s);
        emit(
            &mut s,
            vec![format!(
                "    /** Decodes the response of {}. */",
                docs::code(&m.name)
            )],
            &helper_annotations,
            format!(
                "    private {value_ty} {}({resp_ty} _resp)",
                m.response_fn()
            ),
            &r.lines,
        );
        s
    }

    /// Option `async`.
    fn async_mode(&self) -> AsyncMode {
        let o: super::HttpclientOptions = self.cx.options().unwrap_or_default();
        o.r#async
    }

    // -- authentication -----------------------------------------------------------

    fn auth(&self, c: &mut Code, plan: &OpPlan) {
        let op = plan.op;
        let Some(auth) = &plan.auth else {
            return;
        };
        let anonymous = auth.anonymous;
        let list = auth
            .sets
            .iter()
            .map(|a| {
                format!(
                    "java.util.List.of({})",
                    a.iter().map(|s| self.lit(s)).collect::<Vec<_>>().join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        c.line(format!(
            "geirsAuthorize(_rb, {}, {anonymous}, java.util.List.of({list}));",
            self.lit(op.id.as_str())
        ));
    }

    // -- parameters ---------------------------------------------------------------

    /// `expr` (of type `ty`) as text in `form`.
    fn text(&self, ty: &TypeRef, form: TextForm, expr: &str) -> String {
        let codec = self.cx.codec();
        match form {
            TextForm::Text => codec.encode_text(self.cx, ty, expr).code.to_string(),
            TextForm::Json => format!(
                "{}.text({})",
                self.name("GeirsHttp"),
                codec.encode_json(self.cx, ty, expr).code
            ),
        }
    }

    fn param(&self, c: &mut Code, pp: &ParamPlan) {
        let p = pp.param;
        let wire = self.lit(&p.wire_name);
        let h = self.name("GeirsHttp");
        let value = if pp.required {
            if pp.holder == Holder::Optional {
                c.open(format!("if ({} != null) {{", pp.name));
            } else {
                c.open("{");
            }
            pp.name.clone()
        } else {
            c.open(format!(
                "if (params != null && params.{}() != null) {{",
                pp.name
            ));
            c.line(format!("var _p = params.{}();", pp.name));
            "_p".to_owned()
        };
        let enc = &pp.encoding;
        let style = enc
            .args
            .style
            .map_or(String::new(), |s| format!("{h}.Style.{}", style_const(s)));
        let explode = enc.args.explode.unwrap_or_default();
        let reserved = enc.args.allow_reserved.unwrap_or_default();
        match enc.value {
            ValueEncoding::Text(form) => {
                c.line(format!("String _t = {};", self.text(&p.ty, form, &value)));
                c.line(match enc.location {
                    ParamLocation::Path => format!("_rb.pathScalar({style}, {wire}, _t);"),
                    ParamLocation::Query => format!("_rb.addQuery({wire}, _t, {reserved});"),
                    ParamLocation::Header => format!("_rb.headers.set({wire}, _t);"),
                    ParamLocation::Cookie => format!("_rb.addCookie({wire}, _t);"),
                });
            }
            ValueEncoding::Items {
                item,
                skip_null,
                form,
                alias_hops,
            } => {
                let list = format!("{value}{}", ".value()".repeat(alias_hops));
                c.line("java.util.List<String> _items = new java.util.ArrayList<>();");
                c.open(format!("for (var _item : {list}) {{"));
                if skip_null {
                    c.open("if (_item == null) {");
                    c.line("continue;");
                    c.close();
                }
                c.line(format!("_items.add({});", self.text(item, form, "_item")));
                c.close();
                c.line(match enc.location {
                    ParamLocation::Path => {
                        format!("_rb.pathArray({style}, {wire}, _items, {explode});")
                    }
                    ParamLocation::Query => {
                        format!("_rb.queryArray({wire}, _items, {style}, {explode}, {reserved});")
                    }
                    ParamLocation::Header => {
                        format!("_rb.headers.set({wire}, {h}.headerArray(_items));")
                    }
                    ParamLocation::Cookie => {
                        format!("_rb.cookieArray({wire}, _items, {explode});")
                    }
                });
            }
            ValueEncoding::Pairs => {
                let codec = self.cx.codec();
                c.line(format!(
                    "java.util.List<{h}.Pair> _pairs = {h}.objectPairs({});",
                    codec.encode_json(self.cx, &p.ty, &value).code
                ));
                c.line(match enc.location {
                    ParamLocation::Path => {
                        format!("_rb.pathObject({style}, {wire}, _pairs, {explode});")
                    }
                    ParamLocation::Query => {
                        format!("_rb.queryObject({wire}, _pairs, {style}, {explode}, {reserved});")
                    }
                    ParamLocation::Header => {
                        format!("_rb.headers.set({wire}, {h}.headerObject(_pairs, {explode}));")
                    }
                    ParamLocation::Cookie => {
                        format!("_rb.cookieObject({wire}, _pairs, {explode});")
                    }
                });
            }
        }
        c.close();
    }

    // -- request body -------------------------------------------------------------

    fn body(&self, c: &mut Code, m: &MethodPlan, b: &BodyPlan) {
        let codec = self.cx.codec();
        let h = self.name("GeirsHttp");
        let declared = m.content.map_or("", |ct| ct.content_type.trim());
        let media = |fallback: &'static str| {
            if declared.is_empty() || declared.contains('*') {
                fallback.to_owned()
            } else {
                declared.to_owned()
            }
        };
        let arg = b.arg;
        if b.optional {
            c.open(format!("if ({arg} != null) {{"));
        } else {
            c.open("{");
        }
        match &b.kind {
            BodyPlanKind::Json { ty, .. } => {
                if let Some(check) = codec.validate(self.cx, ty, arg) {
                    c.line(format!("{};", check.code));
                }
                c.line(format!(
                    "_rb.setBody({}, {});",
                    codec.encode_json(self.cx, ty, arg).code,
                    self.lit(&media(codec.json_media_type()))
                ));
            }
            BodyPlanKind::Text => {
                c.line(format!(
                    "_rb.setBody({h}.bytes({arg}), {});",
                    self.lit(&media("text/plain"))
                ));
            }
            BodyPlanKind::Bytes => {
                c.line(format!(
                    "_rb.setBody({arg}, {});",
                    self.lit(&media("application/octet-stream"))
                ));
            }
            BodyPlanKind::Form {
                id,
                multipart,
                parts,
            } => {
                let field =
                    |p: &PartPlan| codec.form_field(self.cx, id, p.part, arg).code.to_string();
                self.form(c, parts, *multipart, &field);
            }
            BodyPlanKind::Inline {
                multipart, parts, ..
            } => {
                let field = |p: &PartPlan| format!("{arg}.{}()", p.field);
                self.form(c, parts, *multipart, &field);
            }
        }
        c.close();
    }

    /// The statements writing every part of a form body into `_mp`
    /// (multipart) or `_form` (urlencoded), then setting the body.
    fn form(
        &self,
        c: &mut Code,
        parts: &[PartPlan],
        multipart: bool,
        field: &dyn Fn(&PartPlan) -> String,
    ) {
        let codec = self.cx.codec();
        let h = self.name("GeirsHttp");
        if multipart {
            c.line(format!("{h}.Multipart _mp = new {h}.Multipart();"));
        } else {
            c.line(format!(
                "java.util.List<{h}.Pair> _form = new java.util.ArrayList<>();"
            ));
        }
        for p in parts {
            let wire = self.lit(&p.part.wire_name);
            let expr = field(p);
            // A block per part keeps the locals apart.
            c.open("{");
            let value = match p.holder {
                Holder::Value => {
                    c.line(format!("var _v = {expr};"));
                    c.open("{");
                    "_v".to_owned()
                }
                Holder::Optional => {
                    c.line(format!("var _v = {expr};"));
                    c.open("if (_v != null) {");
                    "_v".to_owned()
                }
                Holder::Nullable => {
                    c.line(format!("var _n = {expr};"));
                    c.open("if (_n.isPresent()) {");
                    c.line("var _v = _n.get();");
                    "_v".to_owned()
                }
            };
            let value = if p.array {
                c.open(format!("for (var _item : {value}) {{"));
                c.open("if (_item == null) {");
                c.line("continue;");
                c.close();
                "_item".to_owned()
            } else {
                value
            };
            let snippet = codec.form_part(self.cx, p.part, &value);
            match snippet.kind {
                PartKind::File => {
                    let v = snippet.value.code.to_string();
                    let default = snippet
                        .content_type
                        .clone()
                        .unwrap_or_else(|| "application/octet-stream".to_owned());
                    let (name, ct, data) = match p.value {
                        PartValue::Upload => (
                            format!("{v}.fileName()"),
                            format!(
                                "{v}.contentType() != null ? {v}.contentType() : {}",
                                self.lit(&default)
                            ),
                            format!("{v}.data()"),
                        ),
                        PartValue::RawBytes | PartValue::Other => {
                            ("null".to_owned(), self.lit(&default), v)
                        }
                    };
                    if multipart {
                        c.line(format!("_mp.part({wire}, {name}, {ct}, {data});"));
                    } else {
                        c.line(format!(
                            "_form.add(new {h}.Pair({wire}, {h}.text({data})));"
                        ));
                    }
                }
                PartKind::Text => {
                    let t = snippet.value.code.clone();
                    if multipart {
                        let ct = snippet
                            .content_type
                            .as_deref()
                            .map_or_else(|| "null".to_owned(), |ct| self.lit(ct));
                        c.line(format!("_mp.part({wire}, null, {ct}, {h}.bytes({t}));"));
                    } else {
                        c.line(format!("_form.add(new {h}.Pair({wire}, {t}));"));
                    }
                }
                PartKind::Json => {
                    let data = snippet.value.code.clone();
                    if multipart {
                        let ct = snippet
                            .content_type
                            .clone()
                            .unwrap_or_else(|| codec.json_media_type().to_owned());
                        c.line(format!(
                            "_mp.part({wire}, null, {}, {data});",
                            self.lit(&ct)
                        ));
                    } else {
                        c.line(format!(
                            "_form.add(new {h}.Pair({wire}, {h}.text({data})));"
                        ));
                    }
                }
            }
            if p.array {
                c.close();
            }
            c.close();
            c.close();
        }
        if multipart {
            c.line("_mp.finish(_rb);");
        } else {
            c.line(format!(
                "_rb.setBody({h}.formEncode(_form), \"application/x-www-form-urlencoded\");"
            ));
        }
    }

    // -- responses ----------------------------------------------------------------

    fn success_return(
        &self,
        c: &mut Code,
        shape: &Shape,
        item: &ResponseItem,
        value: Option<&str>,
    ) {
        match shape {
            Shape::Nothing => c.line("return null;"),
            Shape::Value(_) | Shape::Stream { .. } => {
                c.line(format!("return {};", value.unwrap_or("_value")))
            }
            Shape::Struct { name, .. } => {
                let case = format!("new {name}.{}({})", item.case, value.unwrap_or(""));
                c.line(format!(
                    "return new {name}(_status, _resp.headers(), {case});"
                ));
            }
        }
    }

    /// The success branch of a streaming operation: the stream takes over
    /// the body (errors are read whole, below it).
    fn stream_return(&self, c: &mut Code, plan: &OpPlan, v: &Variant, stream: &StreamPayload) {
        let codec = self.cx.codec();
        let h = self.name("GeirsHttp");
        let (Shape::Value(ty) | Shape::Stream { value: ty, .. }) = &v.response.shape else {
            return;
        };
        let Some(ok) = v.response.success.first() else {
            return;
        };
        let op = self.lit(plan.op.id.as_str());
        c.open(format!("if ({}) {{", condition(StatusTest::of(ok.status))));
        // `text` is the Java expression of the item's text.
        let expr = |text: &str| -> String {
            match stream.item_type() {
                None => text.to_owned(),
                Some(t) => {
                    let s = codec.decode_json(self.cx, &t, "_item");
                    format!("{h}.decodedItem(_resp, {text}, _item -> {})", s.code)
                }
            }
        };
        match stream.kind {
            StreamKind::Sse if stream.by_event() => {
                let rows: Vec<String> = event_decl_table(&stream.events)
                    .iter()
                    .map(|(name, kind)| {
                        format!(
                            "java.util.Map.entry({}, {})",
                            self.lit(name),
                            self.lit(kind)
                        )
                    })
                    .collect();
                c.line(format!(
                    "java.util.Map<String, String> _kinds = java.util.Map.ofEntries({});",
                    rows.join(", ")
                ));
                c.line(format!(
                    "return new {ty}(_resp, {op}, (_event, _data) -> {});",
                    expr(&format!("{h}.eventJson(_event, _data, _kinds)"))
                ));
            }
            StreamKind::Sse => {
                c.line(format!(
                    "return new {ty}(_resp, {op}, (_event, _data) -> {});",
                    expr("_data")
                ));
            }
            StreamKind::Lines => {
                c.line(format!(
                    "return new {ty}(_resp, {op}, _line -> {});",
                    expr("_line")
                ));
            }
        }
        c.close();
    }

    fn responses(&self, c: &mut Code, plan: &OpPlan, v: &Variant) {
        let codec = self.cx.codec();
        let h = self.name("GeirsHttp");
        let r = v.response;
        let shape = &r.shape;
        c.line("int _status = _resp.statusCode();");
        if let Some(stream) = &v.stream {
            self.stream_return(c, plan, v, stream);
            c.line(format!(
                "byte[] _bytes = {h}.drain(_resp.body(), {});",
                self.lit(plan.op.id.as_str())
            ));
        } else {
            c.line("byte[] _bytes = _resp.body();");
        }
        for (item, success) in r.ordered() {
            if success && v.stream.is_some() {
                continue;
            }
            c.open(format!(
                "if ({}) {{",
                condition(StatusTest::of(item.status))
            ));
            if success {
                match &item.payload {
                    Payload::None => self.success_return(c, shape, item, None),
                    Payload::Bytes | Payload::Stream(_) => {
                        self.success_return(c, shape, item, Some("_bytes"))
                    }
                    Payload::Text => {
                        self.success_return(c, shape, item, Some(&format!("{h}.text(_bytes)")));
                    }
                    Payload::Json { ty, nullable } => {
                        let ty = &value_type(ty, *nullable);
                        let s = codec.decode_json(self.cx, ty, "_bytes");
                        let value = format!("{h}.decoded(_resp, () -> {})", s.code);
                        self.success_return(c, shape, item, Some(&value));
                    }
                }
            } else {
                match item.payload.error_value() {
                    ErrorValue::Absent => c.line("Object _parsed = null;"),
                    ErrorValue::Text => c.line(format!("Object _parsed = {h}.text(_bytes);")),
                    ErrorValue::Json(ty) => {
                        let s = codec.decode_json(self.cx, &ty, "_bytes");
                        c.line(format!("Object _parsed = {h}.parsed(() -> {});", s.code));
                    }
                }
                c.line(format!(
                    "throw new {}(_status, _resp.headers(), _bytes, _parsed);",
                    self.name("ApiStatusException")
                ));
            }
            c.close();
        }
        if r.any_2xx_succeeds() {
            c.open("if (_status >= 200 && _status <= 299) {");
            c.line("return null;");
            c.close();
        }
        c.line(format!(
            "throw new {}(_status, _resp.headers(), _bytes);",
            self.name("UnexpectedStatusException")
        ));
    }
}

fn condition(test: StatusTest) -> String {
    match test {
        StatusTest::Exact(code) => format!("_status == {code}"),
        StatusTest::Range { lo, hi } => format!("_status >= {lo} && _status <= {hi}"),
        StatusTest::Outside2xx => "_status < 200 || _status > 299".to_owned(),
    }
}

fn style_const(style: ParamStyle) -> &'static str {
    match style {
        ParamStyle::Simple => "SIMPLE",
        ParamStyle::Label => "LABEL",
        ParamStyle::Matrix => "MATRIX",
        ParamStyle::Form => "FORM",
        ParamStyle::SpaceDelimited => "SPACE_DELIMITED",
        ParamStyle::PipeDelimited => "PIPE_DELIMITED",
        ParamStyle::DeepObject => "DEEP_OBJECT",
    }
}
