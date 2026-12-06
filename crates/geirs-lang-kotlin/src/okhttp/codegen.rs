//! Renders the `okhttp` client: `src/main/kotlin/<package>/Client.kt`.
//!
//! The plan (`plan.rs`) decides names, argument lists and response shapes;
//! this module writes the statements. Values reach the models only through
//! `cx.codec()` snippets (`encodeText(T.serializer(), v)`,
//! `defaultJson.encodeToString(T.serializer(), v)`,
//! `defaultJson.decodeFromString(T.serializer(), text)`, `form.field`); the
//! file is in the models' package, so the snippets need no qualification.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use geirs_core::diag::codes;
use geirs_core::{
    ApiKeyLocation, Diagnostic, Ir, ParamLocation, ParamStyle, PathSegment, StatusCode, TypeId,
    TypeRef,
};
use geirs_plugin::client::{
    ErrorValue, StreamKind, StreamPayload, accept_header, event_decl_table, status_label,
    uses_event_stream, uses_event_union, uses_json_lines, value_type,
};
use geirs_plugin::{EmitCtx, Output, PartKind, Result, Snippet};
use serde::Serialize;

use super::plan::{
    BodyPlan, BodyPlanKind, Holder, MethodPlan, OpPlan, ParamPlan, PartPlan, PartValue, Payload,
    Plan, ResponseItem, ResponsePlan, SchemeKind, Shape, StatusTest, TextForm, ValueEncoding,
    pattern, plan,
};
use crate::docs;
use crate::naming::package_code;
use crate::naming::unescape;
use crate::options::KotlinOptions;
use crate::types::KotlinTypes;

/// The imports every client has: the coroutine bridge and OkHttp's
/// extension functions (OkHttp types are written with their package, so
/// that a model of the same name is never hidden).
const IMPORTS: &[&str] = &[
    "okhttp3.HttpUrl.Companion.toHttpUrlOrNull",
    "okhttp3.MediaType.Companion.toMediaTypeOrNull",
    "okhttp3.RequestBody.Companion.toRequestBody",
];

/// The `@Deprecated` message of a deprecated operation's method.
pub const DEPRECATED_OPERATION: &str = "this operation is deprecated in the API description";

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
    n: std::collections::BTreeMap<&'static str, String>,
    vis: &'static str,
    ivis: &'static str,
    package: String,
    file_annotations: Vec<String>,
    imports: Vec<String>,
    client_doc: Vec<String>,
    credentials: bool,
    bearer: Option<SchemeListView>,
    basic: Option<SchemeListView>,
    api_key: Option<SchemeListView>,
    schemes: Vec<SchemeRowView>,
    multipart: bool,
    form: bool,
    stream: bool,
    sse: bool,
    lines: bool,
    event_union: bool,
    operations: Vec<String>,
    types: Vec<String>,
}

#[derive(Serialize)]
struct OperationView {
    doc: Vec<String>,
    attrs: Vec<String>,
    signature: Vec<String>,
    body: Vec<String>,
}

#[derive(Serialize)]
struct BlockView {
    head: Vec<String>,
    header: Vec<String>,
    body: Vec<String>,
}

/// Statement lines with four-space indentation.
struct Code {
    lines: Vec<String>,
    depth: usize,
    /// The next number for a local name (`_t3`).
    next: Cell<usize>,
}

impl Code {
    fn new(depth: usize) -> Self {
        Self {
            lines: Vec::new(),
            depth,
            next: Cell::new(0),
        }
    }

    /// A fresh local name: `base` + a number.
    fn local(&self, base: &str) -> String {
        let n = self.next.get();
        self.next.set(n + 1);
        format!("{base}{n}")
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

pub(super) fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: KotlinOptions = cx.options()?;
    let plan = plan(cx);
    for (name, actual) in &plan.collisions {
        cx.emit(
            Diagnostic::new(
                codes::I_NAME_COLLISION,
                None,
                format!(
                    "a model is named `{name}`, like a declaration of the `okhttp` client; the client's is `{actual}`"
                ),
            )
            .with_hint("rename the schema for this target with `[targets.names]` to keep the usual name"),
        );
    }
    let vis = options.vis();
    let g = Gen {
        cx,
        ir: cx.ir,
        plan: &plan,
        imports: RefCell::new(plan.imports.clone()),
        used_models: RefCell::new(plan.models.clone()),
        vis,
        ivis: if vis == "public " { "public " } else { "" },
        options: options.clone(),
        package: package_code(&crate::project::package_name(cx, &options)),
    };
    let mut operations = Vec::new();
    let mut types = Vec::new();
    for op in &plan.ops {
        g.op(op, &mut operations, &mut types)?;
    }
    let mut imports = g.imports.borrow().clone();
    imports.extend(IMPORTS.iter().map(|s| (*s).to_owned()));
    let (sse, lines) = (uses_event_stream(cx.ir), uses_json_lines(cx.ir));
    let view = ClientView {
        n: plan.fixed.clone(),
        vis,
        ivis: g.ivis,
        package: package_code(&crate::project::package_name(cx, &options)),
        file_annotations: Vec::new(),
        imports: imports.into_iter().collect(),
        client_doc: g.client_doc(),
        credentials: plan.has_kind(|k| !matches!(k, SchemeKind::MutualTls)),
        bearer: g.scheme_list(|k| *k == SchemeKind::Bearer),
        basic: g.scheme_list(|k| *k == SchemeKind::Basic),
        api_key: g.scheme_list(|k| matches!(k, SchemeKind::ApiKey { .. })),
        schemes: g.scheme_rows(),
        multipart: g.uses_body(true),
        form: g.uses_body(false),
        stream: sse || lines,
        sse,
        lines,
        event_union: uses_event_union(cx.ir),
        operations,
        types,
    };
    // Deprecated models used in signatures or bodies would warn: suppress it
    // for the file, as `Models.kt` does (callers still get the warning).
    let deprecated = g.used_models.borrow().iter().any(|id| {
        cx.ir.types.get(id).is_some_and(|d| d.deprecated) && cx.type_override(id).is_none()
    });
    let view = if deprecated {
        ClientView {
            file_annotations: vec!["@file:Suppress(\"DEPRECATION\")".to_owned()],
            ..view
        }
    } else {
        view
    };
    let dir = crate::project::source_dir(cx, &options);
    out.add(
        format!("{dir}/Client.kt"),
        cx.render("okhttp/client.kt.jinja", &view)?,
    )?;
    out.add(
        format!("{dir}/TransportRuntime.kt"),
        cx.render("okhttp/transport_runtime.kt.jinja", &view)?,
    )?;
    let o: super::OkhttpOptions = cx.options()?;
    out.require_dependency("com.squareup.okhttp3:okhttp", o.okhttp)?;
    out.require_dependency(
        "org.jetbrains.kotlinx:kotlinx-coroutines-core",
        o.coroutines,
    )?;
    Ok(())
}

struct Gen<'c, 'a> {
    cx: &'c EmitCtx<'a>,
    ir: &'a Ir,
    plan: &'c Plan<'a>,
    /// Imports of the type expressions and snippets used.
    imports: RefCell<BTreeSet<String>>,
    /// The model types named by the types and snippets used.
    used_models: RefCell<BTreeSet<TypeId>>,
    vis: &'static str,
    ivis: &'static str,
    options: KotlinOptions,
    package: String,
}

impl Gen<'_, '_> {
    fn lit(&self, s: &str) -> String {
        self.cx.naming().string_literal(s)
    }

    fn name(&self, name: &str) -> String {
        self.plan.name(name)
    }

    fn wire(&self) -> String {
        self.name("GeirsWire")
    }

    /// A snippet's code; records its imports and the models it names.
    fn snip(&self, s: &Snippet) -> String {
        self.imports.borrow_mut().extend(s.imports.iter().cloned());
        self.used_models
            .borrow_mut()
            .extend(s.code.models().into_iter().map(|(id, _)| id.clone()));
        s.code.to_string()
    }

    /// `val var = <snippet>`.
    fn bind(&self, c: &mut Code, var: &str, s: &Snippet) {
        let code = self.snip(s);
        c.line(format!("val {var} = {code}"));
    }

    fn client_doc(&self) -> Vec<String> {
        let info = &self.ir.info;
        let client = self.name("Client");
        let paragraphs = [
            format!(
                "[{client}] calls the operations of {} {}: one suspending method per operation, on OkHttp.",
                info.title.replace('\n', " "),
                info.version.replace('\n', " ")
            ),
            format!(
                "A [{client}] is immutable and safe to use from any coroutine or thread; it sends the requests with the `OkHttpClient` it was given. `baseUrl` is the scheme, the host and any path prefix of the API (`https://api.example.com/v1`). `defaultHeaders` are sent with every call (the operation's headers and the call's options replace those of the same name), `timeout` is the call timeout of every call (`null`: the `OkHttpClient`'s), `cookies` are sent with every request next to those of the operations' parameters and credentials (values as given; an `OkHttpClient` cookie jar that has cookies for the URL replaces the `Cookie` header)."
            ),
            format!(
                "Every method ends with `options: {}`, settings of that call only: its `headers` and `timeout` win over the client's. Canceling the calling coroutine cancels the call. Responses are read whole on OkHttp's threads, so the methods can be called from any dispatcher, the main one included.",
                self.name("RequestOptions")
            ),
        ];
        let wrapped: Vec<String> = paragraphs.iter().map(|p| wrap(p, 77).join("\n")).collect();
        docs::comment("", &geirs_core::Doc::default(), &wrapped)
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
        let doc = schemes
            .iter()
            .flat_map(|s| {
                let what = s.describe(|n| format!("`{n}`"));
                let summary = s
                    .doc
                    .summary
                    .as_deref()
                    .or(s.doc.description.as_deref())
                    .and_then(first_paragraph)
                    .map(|l| format!(" ({})", l.trim()))
                    .unwrap_or_default();
                let line = format!("- `{}`: {what}{summary}", s.id);
                wrap(&line, 90)
                    .into_iter()
                    .enumerate()
                    .map(|(i, l)| if i == 0 { l } else { format!("  {l}") })
                    .collect::<Vec<_>>()
            })
            .collect();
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

    // -- one operation ------------------------------------------------------------

    fn op(
        &self,
        plan: &OpPlan,
        operations: &mut Vec<String>,
        types: &mut Vec<String>,
    ) -> Result<()> {
        for m in &plan.methods {
            let mut code = self.method(plan, m, &m.name, &plan.response, None)?;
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
                types.push(
                    self.inline_class(m, type_name, *multipart, parts)?
                        .trim_end()
                        .to_owned(),
                );
            }
        }
        if let Some(v) = &plan.stream {
            for (m, name) in plan.methods.iter().zip(v.methods.iter().map(|s| &s.name)) {
                let code = self.method(plan, m, name, &v.response, Some(&v.accept))?;
                operations.push(code.trim_end().to_owned());
            }
        }
        if let Shape::Struct {
            name,
            body: Some(body),
        } = &plan.response.shape
        {
            types.push(self.response_types(plan, name, body)?.trim_end().to_owned());
        }
        Ok(())
    }

    fn method_names(&self, plan: &OpPlan) -> String {
        let client = self.name("Client");
        let names: Vec<String> = plan
            .methods
            .iter()
            .map(|m| format!("[{client}.{}]", unescape(&m.name)))
            .collect();
        match names.as_slice() {
            [one] => one.clone(),
            [init @ .., last] => format!("{} and {last}", init.join(", ")),
            [] => String::new(),
        }
    }

    fn block(&self, head: Vec<String>, header: Vec<String>, body: Vec<String>) -> Result<String> {
        self.cx
            .render("okhttp/block.kt.jinja", &BlockView { head, header, body })
    }

    fn response_types(&self, plan: &OpPlan, name: &str, body_name: &str) -> Result<String> {
        let vis = self.vis;
        let mut header = vec![format!("{vis}class {name}(")];
        for (field, ty, what) in [
            ("statusCode", "Int".to_owned(), "The HTTP status code."),
            (
                "headers",
                "okhttp3.Headers".to_owned(),
                "The response headers.",
            ),
            (
                "body",
                body_name.to_owned(),
                "The body of the response, by the status that came back.",
            ),
        ] {
            header.push(format!("    /** {what} */"));
            header.push(format!("    {vis}val {field}: {ty},"));
        }
        header.push(")".to_owned());
        let mut out = self.block(
            docs::comment(
                "",
                &geirs_core::Doc::default(),
                &[format!(
                    "The successful response of {}: its status, its headers and its body.",
                    self.method_names(plan)
                )],
            ),
            header,
            Vec::new(),
        )?;
        let cases: Vec<String> = plan
            .response
            .success
            .iter()
            .map(|i| i.case.clone())
            .collect();
        let mut body = Vec::new();
        for (i, item) in plan.response.success.iter().enumerate() {
            if i > 0 {
                body.push(String::new());
            }
            let what = format!(
                "The body when the status is {}.{}",
                status_label(item.status, |c| format!("`{c}`")),
                if matches!(item.status, StatusCode::Range { .. }) {
                    " The exact status is in `statusCode`."
                } else {
                    ""
                }
            );
            body.push(format!("    /** {what} */"));
            let ivis = self.ivis;
            body.push(match &item.payload {
                Payload::None => format!("    {ivis}data object {} : {body_name}", item.case),
                Payload::Json { ty, nullable } => format!(
                    "    {ivis}data class {}({vis}val value: {}) : {body_name}",
                    item.case,
                    KotlinTypes::render_in(
                        self.cx,
                        &self.options,
                        &self.package,
                        &value_type(ty, *nullable),
                        &cases,
                    )
                ),
                _ => format!(
                    "    {ivis}data class {}({vis}val value: {}) : {body_name}",
                    item.case, item.value_ty
                ),
            });
        }
        out.push('\n');
        out.push_str(&self.block(
            docs::comment(
                "",
                &geirs_core::Doc::default(),
                &[format!(
                    "The body of a [{name}]: one variant per documented success status."
                )],
            ),
            vec![format!("{vis}sealed interface {body_name}")],
            body,
        )?);
        Ok(out)
    }

    fn inline_class(
        &self,
        m: &MethodPlan,
        name: &str,
        multipart: bool,
        parts: &[PartPlan],
    ) -> Result<String> {
        let vis = self.vis;
        let media = m.content.map_or("", |c| c.content_type.as_str());
        let head = docs::comment(
            "",
            &geirs_core::Doc::default(),
            &[format!(
                "The {media} body of [{}.{}].",
                self.name("Client"),
                unescape(&m.name)
            )],
        );
        if parts.is_empty() {
            return self.block(head, vec![format!("{vis}class {name}")], Vec::new());
        }
        let mut header = vec![format!("{vis}data class {name}(")];
        for (i, p) in parts.iter().enumerate() {
            let what = if multipart { "part" } else { "field" };
            let mut extra = vec![format!("Sent as the {what} `{}`.", p.part.wire_name)];
            if let Some(c) = docs::constraints_line(&p.part.constraints) {
                extra.push(c);
            }
            if i > 0 {
                header.push(String::new());
            }
            header.extend(docs::comment("    ", &p.part.doc, &extra));
            let default = match (p.holder, p.array, p.part.presence.is_required()) {
                (Holder::Optional, _, _) => " = null",
                (Holder::Nullable, _, _) => " = Nullable.Absent",
                (Holder::Value, true, false) => " = emptyList()",
                _ => "",
            };
            header.push(format!(
                "    {vis}val {}: {}{default},",
                p.field,
                p.decl_ty()
            ));
        }
        header.push(")".to_owned());
        self.block(head, header, Vec::new())
    }

    // -- one method ---------------------------------------------------------------

    fn param_doc(&self, pp: &ParamPlan) -> String {
        let p = pp.param;
        let location = match p.location {
            ParamLocation::Path => "path",
            ParamLocation::Query => "query",
            ParamLocation::Header => "header",
            ParamLocation::Cookie => "cookie",
        };
        let own = p
            .doc
            .summary
            .as_deref()
            .or(p.doc.description.as_deref())
            .and_then(first_paragraph)
            .map(|l| format!("{} (", l.trim_end_matches('.')))
            .unwrap_or_default();
        let sent = format!("sent as the {location} parameter `{}`", p.wire_name);
        let close = if own.is_empty() { "" } else { ")" };
        let mut text = format!("{own}{sent}{close}");
        if p.deprecated {
            text.push_str("; deprecated");
        }
        format!("@param {} {text}.", unescape(&pp.name))
    }

    /// One method: `name` with the responses `resp`; `stream_accept` is the
    /// `Accept` header of a `<op> stream` method.
    fn method(
        &self,
        plan: &OpPlan,
        m: &MethodPlan,
        name: &str,
        resp: &ResponsePlan,
        stream_accept: Option<&str>,
    ) -> Result<String> {
        let op = plan.op;
        let shape = &resp.shape;
        let wire = self.wire();
        let mut c = Code::new(2);
        c.line(format!(
            "val _rb = {wire}.Builder({})",
            self.lit(op.method.as_http())
        ));
        self.auth(&mut c, plan);
        let sent = match stream_accept {
            Some(a) => Some(a.to_owned()),
            None => accept_header(op).or_else(|| accept(op)),
        };
        if let Some(accept) = sent {
            c.line(format!(
                "_rb.headers.set(\"Accept\", {})",
                self.lit(&accept)
            ));
        }
        if op.path.segments.is_empty() {
            c.line("_rb.addPath(\"/\")");
        }
        for seg in &op.path.segments {
            match seg {
                PathSegment::Literal { value } => {
                    c.line(format!("_rb.addPath({})", self.lit(value)));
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
        self.responses(&mut c, resp);

        // Signature.
        let mut args: Vec<String> = plan
            .params
            .iter()
            .map(|pp| match pp.default() {
                Some(d) => format!("{} = {d}", pp.signature()),
                None => pp.signature(),
            })
            .collect();
        if let Some(b) = &m.body {
            let default = if b.optional { " = null" } else { "" };
            args.push(format!("{}: {}{default}", b.arg, b.decl_ty));
        }
        let options = self.name("RequestOptions");
        args.push(format!("options: {options} = {options}()"));
        let ret = match shape {
            Shape::Nothing => String::new(),
            Shape::Value(t) => format!(": {t}"),
            Shape::Stream { item, kind, .. } => match kind {
                StreamKind::Sse => format!(": {}<{item}>", self.name("EventStream")),
                StreamKind::Lines => format!(": {}<{item}>", self.name("JsonLines")),
            },
            Shape::Struct { name, .. } => format!(": {name}"),
        };
        let mut signature = vec![format!("    {}suspend fun {name}(", self.vis)];
        for a in &args {
            signature.push(format!("        {a},"));
        }
        signature.push(format!("    ){ret} {{"));

        // Docs.
        let mut extra = Vec::new();
        if let Some(content) = m.content
            && plan.methods.len() > 1
        {
            extra.push(format!("Sends the body as {}.", content.content_type));
        }
        if m.body.is_some() && matches!(op.method.as_http(), "GET" | "HEAD") {
            // `Request.Builder.method` throws for these methods with a body.
            self.cx.warn(
                codes::W_SPEC_IGNORED,
                Some(&op.source),
                format!(
                    "{} {} has a request body, which OkHttp refuses to send: `{}` throws `IllegalArgumentException`",
                    op.method.as_http(),
                    op.path.template,
                    unescape(name)
                ),
            );
            extra.push(format!(
                "OkHttp refuses a request body on {}: this call throws `IllegalArgumentException` when it has one.",
                op.method.as_http()
            ));
        }
        if let Some(s) = self.stream_of(resp) {
            extra.push(self.stream_doc(op, s, stream_accept.is_some()));
        }
        let mut lines = vec![format!(
            "Sends `{} {}`.",
            op.method.as_http(),
            op.path.template.replace('`', "'")
        )];
        let rest = docs::paragraphs(&op.doc, &extra);
        if !rest.is_empty() {
            lines.push(String::new());
            lines.extend(rest);
        }
        lines.push(String::new());
        lines.extend(plan.params.iter().map(|pp| self.param_doc(pp)));
        if let Some(b) = &m.body {
            lines.push(format!("@param {} the request body.", b.arg));
        }
        lines.push("@param options settings of this call only.".to_owned());
        lines.push(format!(
            "@throws {} for a documented error status, [{}] for another status, [{}] for a success body that does not decode; `java.io.IOException` from OkHttp as it is (a timeout is a `java.io.InterruptedIOException`).",
            self.name("ApiException"),
            self.name("UnexpectedStatusException"),
            self.name("DecodeException")
        ));
        let mut doc = vec!["    /**".to_owned()];
        for l in lines {
            if l.is_empty() {
                doc.push("     *".to_owned());
            } else if l.starts_with('@') {
                // Our own lines (spec text keeps its line breaks).
                for (i, w) in wrap(&l, 100).into_iter().enumerate() {
                    let indent = if i == 0 { "" } else { "    " };
                    doc.push(format!("     * {indent}{w}"));
                }
            } else {
                doc.push(format!("     * {l}"));
            }
        }
        doc.push("     */".to_owned());

        let mut attrs = Vec::new();
        if op.deprecated {
            attrs.push(format!(
                "    @Deprecated({})",
                self.lit(DEPRECATED_OPERATION)
            ));
        }
        self.cx.render(
            "okhttp/operation.kt.jinja",
            &OperationView {
                doc,
                attrs,
                signature,
                body: c.lines,
            },
        )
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
                    "listOf({})",
                    a.iter().map(|s| self.lit(s)).collect::<Vec<_>>().join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        c.line(format!(
            "_authorize(_rb, {}, {anonymous}, listOf({list}))",
            self.lit(op.id.as_str())
        ));
    }

    // -- parameters ---------------------------------------------------------------

    /// Lines setting a new local to `expr` (of type `ty`) as text in
    /// `form`; returns the local's name.
    fn text(&self, c: &mut Code, ty: &TypeRef, form: TextForm, expr: &str) -> String {
        let codec = self.cx.codec();
        let var = c.local("_t");
        match form {
            TextForm::Text => self.bind(c, &var, &codec.encode_text(self.cx, ty, expr)),
            TextForm::Json => self.bind(c, &var, &codec.encode_json(self.cx, ty, expr)),
        }
        var
    }

    fn param(&self, c: &mut Code, pp: &ParamPlan) {
        let p = pp.param;
        let wire = self.lit(&p.wire_name);
        let w = self.wire();
        let name = &pp.name;
        let guarded = pp.holder == Holder::Optional;
        if guarded {
            c.open(format!("if ({name} != null) {{"));
        }
        let enc = &pp.encoding;
        let style = enc
            .args
            .style
            .map_or(String::new(), |s| format!("{w}.Style.{}", style_const(s)));
        let explode = enc.args.explode.unwrap_or_default();
        let reserved = enc.args.allow_reserved.unwrap_or_default();
        match enc.value {
            ValueEncoding::Text(form) => {
                let t = self.text(c, &p.ty, form, name);
                c.line(match enc.location {
                    ParamLocation::Path => format!("_rb.pathScalar({style}, {wire}, {t})"),
                    ParamLocation::Query => format!("_rb.addQuery({wire}, {t}, {reserved})"),
                    ParamLocation::Header => format!("_rb.headers.set({wire}, {t})"),
                    ParamLocation::Cookie => format!("_rb.addCookie({wire}, {t})"),
                });
            }
            ValueEncoding::Items {
                item,
                skip_null,
                form,
                ..
            } => {
                let items = c.local("_items");
                let it = c.local("_item");
                c.line(format!("val {items} = mutableListOf<String>()"));
                c.open(format!("for ({it} in {name}) {{"));
                if skip_null {
                    c.open(format!("if ({it} == null) {{"));
                    c.line("continue");
                    c.close();
                }
                let t = self.text(c, item, form, &it);
                c.line(format!("{items}.add({t})"));
                c.close();
                c.line(match enc.location {
                    ParamLocation::Path => {
                        format!("_rb.pathArray({style}, {wire}, {items}, {explode})")
                    }
                    ParamLocation::Query => {
                        format!("_rb.queryArray({wire}, {items}, {style}, {explode}, {reserved})")
                    }
                    ParamLocation::Header => {
                        format!("_rb.headers.set({wire}, {w}.headerArray({items}))")
                    }
                    ParamLocation::Cookie => {
                        format!("_rb.cookieArray({wire}, {items}, {explode})")
                    }
                });
            }
            ValueEncoding::Pairs => {
                let codec = self.cx.codec();
                let json = c.local("_json");
                self.bind(c, &json, &codec.encode_json(self.cx, &p.ty, name));
                let pairs = c.local("_pairs");
                c.line(format!("val {pairs} = {w}.objectPairs({json})"));
                c.line(match enc.location {
                    ParamLocation::Path => {
                        format!("_rb.pathObject({style}, {wire}, {pairs}, {explode})")
                    }
                    ParamLocation::Query => {
                        format!("_rb.queryObject({wire}, {pairs}, {style}, {explode}, {reserved})")
                    }
                    ParamLocation::Header => {
                        format!("_rb.headers.set({wire}, {w}.headerObject({pairs}, {explode}))")
                    }
                    ParamLocation::Cookie => {
                        format!("_rb.cookieObject({wire}, {pairs}, {explode})")
                    }
                });
            }
        }
        if guarded {
            c.close();
        }
    }

    // -- request body -------------------------------------------------------------

    fn body(&self, c: &mut Code, m: &MethodPlan, b: &BodyPlan) {
        let codec = self.cx.codec();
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
        }
        match &b.kind {
            BodyPlanKind::Json { ty, .. } => {
                if let Some(check) = codec.validate(self.cx, ty, arg) {
                    let code = self.snip(&check);
                    c.line(code);
                }
                let json = c.local("_json");
                self.bind(c, &json, &codec.encode_json(self.cx, ty, arg));
                c.line(format!(
                    "_rb.setBody({json}.encodeToByteArray(), {})",
                    self.lit(&media(codec.json_media_type()))
                ));
            }
            BodyPlanKind::Text => {
                c.line(format!(
                    "_rb.setBody({arg}.encodeToByteArray(), {})",
                    self.lit(&media("text/plain"))
                ));
            }
            BodyPlanKind::Bytes => {
                c.line(format!(
                    "_rb.setBody({arg}, {})",
                    self.lit(&media("application/octet-stream"))
                ));
            }
            BodyPlanKind::Form {
                id,
                multipart,
                parts,
            } => {
                let field = |p: &PartPlan| self.snip(&codec.form_field(self.cx, id, p.part, arg));
                self.form(c, parts, *multipart, &field);
            }
            BodyPlanKind::Inline {
                multipart, parts, ..
            } => {
                let field = |p: &PartPlan| format!("{arg}.{}", p.field);
                self.form(c, parts, *multipart, &field);
            }
        }
        if b.optional {
            c.close();
        }
    }

    /// The statements writing every part of a form body into the builder
    /// (multipart) or a list of pairs (urlencoded), then setting the body.
    fn form(
        &self,
        c: &mut Code,
        parts: &[PartPlan],
        multipart: bool,
        field: &dyn Fn(&PartPlan) -> String,
    ) {
        let codec = self.cx.codec();
        let w = self.wire();
        let form = c.local("_form");
        if multipart {
            c.line("_rb.startMultipart()");
        } else {
            c.line(format!("val {form} = mutableListOf<{w}.Member>()"));
        }
        for p in parts {
            let wire = self.lit(&p.part.wire_name);
            let expr = field(p);
            let mut opened = 0;
            let value = match p.holder {
                Holder::Value => expr,
                Holder::Optional => {
                    let v = c.local("_v");
                    c.line(format!("val {v} = {expr}"));
                    c.open(format!("if ({v} != null) {{"));
                    opened += 1;
                    v
                }
                Holder::Nullable => {
                    let v = c.local("_v");
                    c.line(format!("val {v} = {expr}"));
                    c.open(format!("if ({v} is Nullable.Value) {{"));
                    opened += 1;
                    format!("{v}.value")
                }
            };
            let value = if p.array {
                let it = c.local("_item");
                c.open(format!("for ({it} in {value}) {{"));
                opened += 1;
                it
            } else {
                value
            };
            let snippet = codec.form_part(self.cx, p.part, &value);
            match snippet.kind {
                PartKind::File => {
                    let v = self.snip(&snippet.value);
                    let default = snippet
                        .content_type
                        .clone()
                        .unwrap_or_else(|| "application/octet-stream".to_owned());
                    let (name, ct, data) = match p.value {
                        PartValue::Upload => (
                            format!("{v}.filename"),
                            format!("{v}.contentType ?: {}", self.lit(&default)),
                            format!("{v}.bytes"),
                        ),
                        PartValue::RawBytes | PartValue::Other => {
                            ("null".to_owned(), self.lit(&default), v)
                        }
                    };
                    if multipart {
                        c.line(format!("_rb.part({wire}, {name}, {ct}, {data})"));
                    } else {
                        c.line(format!(
                            "{form}.add({w}.Member({wire}, {data}.decodeToString()))"
                        ));
                    }
                }
                PartKind::Text => {
                    let t = c.local("_t");
                    self.bind(c, &t, &snippet.value);
                    if multipart {
                        let ct = snippet
                            .content_type
                            .as_deref()
                            .map_or_else(|| "null".to_owned(), |ct| self.lit(ct));
                        c.line(format!(
                            "_rb.part({wire}, null, {ct}, {t}.encodeToByteArray())"
                        ));
                    } else {
                        c.line(format!("{form}.add({w}.Member({wire}, {t}))"));
                    }
                }
                PartKind::Json => {
                    let j = c.local("_json");
                    self.bind(c, &j, &snippet.value);
                    if multipart {
                        let ct = snippet
                            .content_type
                            .clone()
                            .unwrap_or_else(|| codec.json_media_type().to_owned());
                        c.line(format!(
                            "_rb.part({wire}, null, {}, {j}.encodeToByteArray())",
                            self.lit(&ct)
                        ));
                    } else {
                        c.line(format!("{form}.add({w}.Member({wire}, {j}))"));
                    }
                }
            }
            for _ in 0..opened {
                c.close();
            }
        }
        if !multipart {
            c.line(format!(
                "_rb.setBody({w}.formEncode({form}), \"application/x-www-form-urlencoded\")"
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
            Shape::Nothing => c.line("return"),
            Shape::Value(_) | Shape::Stream { .. } => {
                c.line(format!("return {}", value.unwrap_or("_value")))
            }
            Shape::Struct { name, body } => {
                let body = body.as_deref().unwrap_or_default();
                let variant = match value {
                    Some(v) => format!("{body}.{}({v})", item.case),
                    None => format!("{body}.{}", item.case),
                };
                c.line(format!("return {name}(_raw.code, _raw.headers, {variant})"));
            }
        }
    }

    /// The streaming payload of the one success response of `resp`.
    fn stream_of<'p>(&self, resp: &'p ResponsePlan) -> Option<&'p StreamPayload> {
        if !matches!(resp.shape, Shape::Stream { .. }) {
            return None;
        }
        resp.success.iter().find_map(|i| match &i.payload {
            Payload::Stream(s) => Some(s),
            _ => None,
        })
    }

    /// The doc paragraph of a streaming method: what it returns and which
    /// declared response headers can be read from the handle.
    fn stream_doc(
        &self,
        op: &geirs_core::Operation,
        s: &StreamPayload,
        alternative: bool,
    ) -> String {
        let (what, handle) = match s.kind {
            StreamKind::Sse => (
                "server-sent events",
                format!(
                    "[{}] (a `Flow` of events that also has `status`, `headers`, `lastEventId` and `retry`, the last event ID and reconnection time seen so far)",
                    self.name("EventStream")
                ),
            ),
            StreamKind::Lines => (
                "JSON lines",
                format!(
                    "[{}] (a `Flow` of items that also has `status` and `headers`)",
                    self.name("JsonLines")
                ),
            ),
        };
        let lead = if alternative {
            format!(
                "Streams the response as {what} (`{}`) instead of returning it as JSON",
                s.content_type
            )
        } else {
            format!("Streams {what} (the `Accept` header is set)")
        };
        let mut text = format!(
            "{lead}: returns a {handle} once the status is known (a status error is thrown before); the flow is cold and must be collected exactly once (it holds the response open until it completes, fails or is canceled, which closes it), an item that does not decode ends it with a [{}], a read failure with the `java.io.IOException`.",
            self.name("DecodeException")
        );
        if s.kind == StreamKind::Sse {
            text.push_str(
                " Resume a broken event stream by passing `Last-Event-ID` in `options.headers`.",
            );
        }
        let declared: Vec<String> = op
            .responses
            .iter()
            .filter(|r| r.status.is_success())
            .flat_map(|r| r.headers.iter().map(|h| format!("`{}`", h.wire_name)))
            .collect();
        if !declared.is_empty() {
            text.push_str(&format!(
                " Declared headers (read them from `headers`): {}.",
                declared.join(", ")
            ));
        }
        text
    }

    /// The expression that turns the open response `_raw` into the flow.
    fn stream_flow(&self, s: &StreamPayload) -> String {
        let wire = self.wire();
        let decode = |item: &TypeRef, expr: &str| {
            let snip = self.cx.codec().decode_json(self.cx, item, expr);
            self.snip(&snip)
        };
        match s.kind {
            StreamKind::Lines => {
                let code = s
                    .item_type()
                    .map_or_else(|| "_d".to_owned(), |t| decode(&t, "_d"));
                format!("{wire}.lines(_raw) {{ _d -> {code} }}")
            }
            StreamKind::Sse => match s.item_type() {
                None => format!("{wire}.events(_raw) {{ _, _d -> _d }}"),
                Some(t) if s.by_event() => {
                    let rows: Vec<String> = event_decl_table(&s.events)
                        .into_iter()
                        .map(|(name, kind)| format!("{} to {}", self.lit(&name), self.lit(kind)))
                        .collect();
                    let json = format!("{wire}.eventObject(_n, _d, mapOf({}))", rows.join(", "));
                    let code = decode(&t, &json);
                    format!("{wire}.events(_raw) {{ _n, _d -> {code} }}")
                }
                Some(t) => {
                    let code = decode(&t, "_d");
                    format!("{wire}.events(_raw) {{ _, _d -> {code} }}")
                }
            },
        }
    }

    fn responses(&self, c: &mut Code, r: &ResponsePlan) {
        let codec = self.cx.codec();
        let shape = &r.shape;
        let streamed = r.success.iter().find_map(|i| match &i.payload {
            Payload::Stream(_) if matches!(shape, Shape::Stream { .. }) => Some(i.status),
            _ => None,
        });
        match streamed {
            Some(status) => {
                let test = match StatusTest::of(status) {
                    StatusTest::Exact(code) => format!("it == {code}"),
                    test => format!("it {}", pattern(test)),
                };
                c.line(format!("val _raw = _open(_rb, options) {{ {test} }}"));
            }
            None => c.line("val _raw = _send(_rb, options)"),
        }
        c.open("when (_raw.code) {");
        for (item, success) in r.ordered() {
            let pattern = pattern(StatusTest::of(item.status));
            if success {
                match &item.payload {
                    Payload::None if matches!(shape, Shape::Nothing) => {
                        c.line(format!("{pattern} -> return"));
                        continue;
                    }
                    _ => c.open(format!("{pattern} -> {{")),
                }
                match &item.payload {
                    Payload::None => self.success_return(c, shape, item, None),
                    Payload::Bytes => self.success_return(c, shape, item, Some("_raw.body")),
                    Payload::Stream(s) => {
                        let flow = self.stream_flow(s);
                        self.success_return(c, shape, item, Some(&flow))
                    }
                    Payload::Text => self.success_return(c, shape, item, Some("_raw.text()")),
                    Payload::Json { ty, nullable } => {
                        let ty = &value_type(ty, *nullable);
                        let s = codec.decode_json(self.cx, ty, "_raw.text()");
                        let code = self.snip(&s);
                        c.open("val _value = try {");
                        c.line(code);
                        c.depth -= 1;
                        c.open("} catch (_e: Exception) {");
                        c.line(format!(
                            "throw {}(_raw.code, _raw.headers, _raw.body, _e)",
                            self.name("DecodeException")
                        ));
                        c.close();
                        self.success_return(c, shape, item, Some("_value"));
                    }
                }
                c.close();
            } else {
                let parsed = match item.payload.error_value() {
                    ErrorValue::Absent => "null".to_owned(),
                    ErrorValue::Text => "_raw.text()".to_owned(),
                    ErrorValue::Json(ty) => {
                        let s = codec.decode_json(self.cx, &ty, "_raw.text()");
                        format!("runCatching {{ {} }}.getOrNull()", self.snip(&s))
                    }
                };
                c.line(format!(
                    "{pattern} -> throw {}(_raw.code, _raw.headers, _raw.body, {parsed})",
                    self.name("ApiException")
                ));
            }
        }
        if r.any_2xx_succeeds() {
            c.line("in 200..299 -> return");
        }
        c.line(format!(
            "else -> throw {}(_raw.code, _raw.headers, _raw.body)",
            self.name("UnexpectedStatusException")
        ));
        c.close();
    }
}

/// The first paragraph of spec text, on one line (`None` when empty).
fn first_paragraph(text: &str) -> Option<String> {
    let lines: Vec<String> = docs::sanitize(text)
        .into_iter()
        .take_while(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_owned())
        .collect();
    (!lines.is_empty()).then(|| lines.join(" "))
}

/// `text` split into lines of at most `width` characters, at spaces (a
/// longer word stays whole).
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

/// The `Accept` header of an operation: the media types of its documented
/// responses, in order, once each; `None` when no response has content.
fn accept(op: &geirs_core::Operation) -> Option<String> {
    let mut seen: Vec<&str> = Vec::new();
    for c in op.responses.iter().flat_map(|r| &r.contents) {
        let media = c.content_type.trim();
        if !media.is_empty() && !seen.iter().any(|s| s.eq_ignore_ascii_case(media)) {
            seen.push(media);
        }
    }
    (!seen.is_empty()).then(|| seen.join(", "))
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
