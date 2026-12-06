//! Renders the `urlsession` client: `Sources/<Module>/Client.swift`.
//!
//! The plan (`plan.rs`) decides names, argument lists and response shapes;
//! this module writes the statements. Values reach the models only through
//! `cx.codec()` snippets (`try encodeText(v)`, `try JSONEncoder().encode(v)`,
//! `try JSONDecoder().decode(T.self, from: bytes)`, `form.field`); the file
//! lives in the models' module, so the snippets need no qualification.

use std::cell::RefCell;
use std::collections::BTreeSet;

use geirs_core::diag::codes;
use geirs_core::{
    ApiKeyLocation, Diagnostic, Ir, ParamLocation, ParamStyle, PathSegment, StatusCode, TypeRef,
};
use geirs_plugin::client::{
    ErrorValue, StatusTest, StreamKind, StreamPayload, event_decl_table, status_label,
    uses_event_stream, uses_event_union, uses_json_lines, value_type,
};
use geirs_plugin::{EmitCtx, Output, PartKind, Result, Snippet};
use serde::Serialize;

use super::plan::{
    BodyPlan, BodyPlanKind, Holder, MethodPlan, OpPlan, ParamPlan, PartPlan, PartValue, Payload,
    Plan, ResponseItem, ResponsePlan, SchemeKind, Shape, TextForm, ValueEncoding, plan,
};
use crate::docs;
use crate::options::SwiftOptions;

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
    imports: Vec<String>,
    client_doc: Vec<String>,
    file_upload: bool,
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
    signature: String,
    body: Vec<String>,
}

#[derive(Serialize)]
struct BlockView {
    doc: Vec<String>,
    header: String,
    body: Vec<String>,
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

    /// A `case ...:` line of the enclosing `switch`.
    fn case(&mut self, s: impl AsRef<str>) {
        self.depth = self.depth.saturating_sub(1);
        self.line(s);
        self.depth += 1;
    }
}

pub(super) fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: SwiftOptions = cx.options()?;
    let module = crate::project::module_name(cx, &options);
    let runtime_has_upload = out
        .get(&format!("Sources/{module}/ModelRuntime.swift"))
        .is_some_and(|r| r.contains("struct FileUpload"));
    let plan = plan(cx);
    for (name, actual) in &plan.collisions {
        cx.emit(
            Diagnostic::new(
                codes::I_NAME_COLLISION,
                None,
                format!(
                    "a model is named `{name}`, like a declaration of the `urlsession` client; the client's is `{actual}`"
                ),
            )
            .with_hint("rename the schema for this target with `[targets.names]` to keep the usual name"),
        );
    }
    let g = Gen {
        cx,
        ir: cx.ir,
        plan: &plan,
        imports: RefCell::new(plan.imports.clone()),
        vis: options.vis(),
    };
    let mut operations = Vec::new();
    let mut types = Vec::new();
    for op in &plan.ops {
        g.op(op, &mut operations, &mut types)?;
    }
    let (sse, lines) = (uses_event_stream(cx.ir), uses_json_lines(cx.ir));
    let view = ClientView {
        n: plan.fixed.clone(),
        vis: options.vis(),
        imports: g
            .imports
            .borrow()
            .iter()
            .filter(|i| !matches!(i.as_str(), "Foundation" | "FoundationNetworking"))
            .cloned()
            .collect(),
        client_doc: g.client_doc(),
        file_upload: !runtime_has_upload && plan.inline_uploads,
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
    let client = cx.render("urlsession/client.swift.jinja", &view)?;
    out.add(format!("Sources/{module}/Client.swift"), client)?;
    out.add(
        format!("Sources/{module}/TransportRuntime.swift"),
        cx.render("urlsession/transport_runtime.swift.jinja", &view)?,
    )?;
    Ok(())
}

struct Gen<'c, 'a> {
    cx: &'c EmitCtx<'a>,
    ir: &'a Ir,
    plan: &'c Plan<'a>,
    /// Imports of the type expressions and snippets used.
    imports: RefCell<BTreeSet<String>>,
    vis: &'static str,
}

impl Gen<'_, '_> {
    fn lit(&self, s: &str) -> String {
        self.cx.naming().string_literal(s)
    }

    fn name(&self, name: &str) -> String {
        self.plan.name(name)
    }

    /// A snippet's code; records its imports.
    fn snip(&self, s: &Snippet) -> String {
        self.imports.borrow_mut().extend(s.imports.iter().cloned());
        s.code.to_string().clone()
    }

    /// `let var = <snippet>`: with `try` already in the snippet when it is
    /// fallible.
    fn bind(&self, c: &mut Code, var: &str, s: &Snippet) {
        let code = self.snip(s);
        c.line(format!("let {var} = {code}"));
    }

    fn client_doc(&self) -> Vec<String> {
        let info = &self.ir.info;
        let client = self.name("Client");
        docs::comment(
            "",
            &geirs_core::Doc::default(),
            &[
                format!(
                    "{client} calls the operations of {} {}: one method per operation.",
                    info.title.replace('\n', " "),
                    info.version.replace('\n', " ")
                ),
                format!(
                    "A {client} is a value type that is safe to use from any task; it holds the `URLSession` it was given. Every method ends with `options: {}`, settings of that call only: its `headers` and `timeout` win over the client's. Canceling the calling `Task` cancels the request.",
                    self.name("RequestOptions")
                ),
            ],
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
        let doc = schemes
            .iter()
            .map(|s| {
                let what = s.describe(|n| format!("`{n}`"));
                let summary = s
                    .doc
                    .summary
                    .as_deref()
                    .or(s.doc.description.as_deref())
                    .and_then(|d| d.lines().next())
                    .map(|l| format!(" ({})", l.trim()))
                    .unwrap_or_default();
                format!("/// - `{}`: {what}{summary}", s.id)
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
                    SchemeKind::Bearer => ("bearer", "header", String::new()),
                    SchemeKind::Basic => ("basic", "header", String::new()),
                    SchemeKind::ApiKey {
                        location,
                        wire_name,
                    } => (
                        "apiKey",
                        match location {
                            ApiKeyLocation::Header => "header",
                            ApiKeyLocation::Query => "query",
                            ApiKeyLocation::Cookie => "cookie",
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
                    self.inline_struct(m, type_name, *multipart, parts)?
                        .trim_end()
                        .to_owned(),
                );
            }
        }
        if let Some(v) = &plan.stream {
            for (m, s) in plan.methods.iter().zip(&v.methods) {
                let code = self.method(plan, m, &s.name, &v.response, Some(&v.accept))?;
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

    fn method_names(plan: &OpPlan) -> String {
        let names: Vec<&str> = plan.methods.iter().map(|m| m.name.as_str()).collect();
        match names.as_slice() {
            [one] => format!("`{one}`"),
            [init @ .., last] => format!(
                "{} and `{last}`",
                init.iter()
                    .map(|n| format!("`{n}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            [] => String::new(),
        }
    }

    fn block(&self, doc: Vec<String>, header: String, body: Vec<String>) -> Result<String> {
        self.cx.render(
            "urlsession/block.swift.jinja",
            &BlockView { doc, header, body },
        )
    }

    fn response_types(&self, plan: &OpPlan, name: &str, body_name: &str) -> Result<String> {
        let vis = self.vis;
        let headers = self.name("HTTPHeaders");
        let mut members = Vec::new();
        for (field, ty, what) in [
            ("statusCode", "Int".to_owned(), "The HTTP status code."),
            ("headers", headers.clone(), "The response headers."),
            (
                "body",
                body_name.to_owned(),
                "The body of the response, by the status that came back.",
            ),
        ] {
            members.push(format!("    /// {what}"));
            members.push(format!("    {vis}let {field}: {ty}"));
        }
        members.push(String::new());
        members.push(format!(
            "    {vis}init(statusCode: Int, headers: {headers}, body: {body_name}) {{"
        ));
        for f in ["statusCode", "headers", "body"] {
            members.push(format!("        self.{f} = {f}"));
        }
        members.push("    }".to_owned());
        let mut out = self.block(
            docs::comment(
                "",
                &geirs_core::Doc::default(),
                &[format!(
                    "The successful response of {}: its status, its headers and its body.",
                    Self::method_names(plan)
                )],
            ),
            format!("{vis}struct {name}: Sendable {{"),
            members,
        )?;
        let mut cases = Vec::new();
        for item in &plan.response.success {
            let what = format!(
                "The body when the status is {}.{}",
                status_label(item.status, |c| format!("`{c}`")),
                if matches!(item.status, StatusCode::Range { .. }) {
                    " The exact status is in `statusCode`."
                } else {
                    ""
                }
            );
            cases.push(format!("    /// {what}"));
            cases.push(if item.value_ty.is_empty() {
                format!("    case {}", item.case)
            } else {
                format!("    case {}({})", item.case, item.value_ty)
            });
        }
        out.push('\n');
        out.push_str(&self.block(
            docs::comment(
                "",
                &geirs_core::Doc::default(),
                &[format!(
                    "The body of a `{name}`: one case per documented success status."
                )],
            ),
            format!("{vis}enum {body_name}: Sendable {{"),
            cases,
        )?);
        Ok(out)
    }

    fn inline_struct(
        &self,
        m: &MethodPlan,
        name: &str,
        multipart: bool,
        parts: &[PartPlan],
    ) -> Result<String> {
        let vis = self.vis;
        let mut body = Vec::new();
        let mut args = Vec::new();
        let mut assigns = Vec::new();
        for p in parts {
            let what = if multipart { "part" } else { "field" };
            let mut extra = vec![format!("Sent as the {what} `{}`.", p.part.wire_name)];
            if let Some(c) = docs::constraints_line(&p.part.constraints) {
                extra.push(c);
            }
            body.extend(docs::comment("    ", &p.part.doc, &extra));
            body.push(format!("    {vis}var {}: {}", p.field, p.decl_ty()));
            let default = match (p.holder, p.array, p.part.presence.is_required()) {
                (Holder::Optional | Holder::Nullable, _, _) => " = nil",
                (Holder::Value, true, false) => " = []",
                _ => "",
            };
            args.push(format!("{}: {}{default}", p.field, p.decl_ty()));
            assigns.push(format!("        self.{0} = {0}", p.field));
        }
        body.push(String::new());
        if args.is_empty() {
            body.push(format!("    {vis}init() {{}}"));
        } else {
            body.push(format!("    {vis}init("));
            for (i, a) in args.iter().enumerate() {
                let comma = if i + 1 < args.len() { "," } else { "" };
                body.push(format!("        {a}{comma}"));
            }
            body.push("    ) {".to_owned());
            body.extend(assigns);
            body.push("    }".to_owned());
        }
        let media = m.content.map_or("", |c| c.content_type.as_str());
        let mut doc = docs::comment(
            "",
            &geirs_core::Doc::default(),
            &[format!("The {media} body of `{}`.", m.name)],
        );
        if m.body.as_ref().is_some_and(|b| {
            geirs_plugin::client::body_uses_deprecated(self.ir, &b.kind, |p| p.part)
        }) {
            doc.push(
                "@available(*, deprecated, message: \"this uses a model that is deprecated in the API description\")"
                    .to_owned(),
            );
        }
        self.block(doc, format!("{vis}struct {name}: Sendable {{"), body)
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
            .and_then(|d| d.lines().next())
            .map(|l| format!("{} ", l.trim().trim_end_matches('.')) + "(")
            .unwrap_or_default();
        let sent = format!("sent as the {location} parameter `{}`", p.wire_name);
        let close = if own.is_empty() { "" } else { ")" };
        let mut text = format!("{own}{sent}{close}");
        if p.deprecated {
            text.push_str("; deprecated");
        }
        format!("///   - {}: {text}.", unescape_label(&pp.label))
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
        let wire = self.name("GeirsWire");
        let mut c = Code::new(2);
        c.line(format!(
            "var _rb = {wire}.Builder(method: {})",
            self.lit(op.method.as_http())
        ));
        self.auth(&mut c, plan);
        if let Some(accept) = stream_accept.or(plan.accept.as_deref()) {
            c.line(format!("_rb.headers.set(\"Accept\", {})", self.lit(accept)));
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
            let default = if b.optional { " = nil" } else { "" };
            args.push(format!("{}: {}{default}", b.arg, b.decl_ty));
        }
        args.push(format!(
            "options: {} = {}()",
            self.name("RequestOptions"),
            self.name("RequestOptions")
        ));
        let ret = match shape {
            Shape::Nothing => String::new(),
            Shape::Value(t) | Shape::Stream { value: t, .. } => format!(" -> {t}"),
            Shape::Struct { name, .. } => format!(" -> {name}"),
        };
        let mut signature = format!("    {}func {name}(\n", self.vis);
        for (i, a) in args.iter().enumerate() {
            let comma = if i + 1 < args.len() { "," } else { "" };
            signature.push_str(&format!("        {a}{comma}\n"));
        }
        signature.push_str(&format!("    ) async throws{ret} {{"));

        // Docs.
        let mut extra = Vec::new();
        if let Some(content) = m.content
            && plan.methods.len() > 1
        {
            extra.push(format!("Sends the body as {}.", content.content_type));
        }
        if m.body.is_some() && matches!(op.method.as_http(), "GET" | "HEAD") {
            // `URLSession` logs "GET method must not have a body" and fails
            // the task with `URLError.dataLengthExceedsMaximum`.
            self.cx.warn(
                codes::W_SPEC_IGNORED,
                Some(&op.source),
                format!(
                    "{} {} has a request body, which `URLSession` refuses to send: `{}` throws `URLError(.dataLengthExceedsMaximum)`",
                    op.method.as_http(),
                    op.path.template,
                    unescape_label(name)
                ),
            );
            extra.push(format!(
                "`URLSession` refuses a request body on {}: this call throws `URLError(.dataLengthExceedsMaximum)` when it has one.",
                op.method.as_http()
            ));
        }
        if let Some(s) = stream_of(resp) {
            extra.push(self.stream_doc(op, s, stream_accept.is_some()));
        }
        let mut doc = vec![format!(
            "    /// Sends {} {}.",
            op.method.as_http(),
            op.path.template
        )];
        let rest = docs::comment("    ", &op.doc, &extra);
        if !rest.is_empty() {
            doc.push("    ///".to_owned());
            doc.extend(rest);
        }
        let mut list: Vec<String> = plan.params.iter().map(|pp| self.param_doc(pp)).collect();
        if let Some(b) = &m.body {
            list.push(format!("///   - {}: the request body.", b.arg));
        }
        list.push("///   - options: settings of this call only.".to_owned());
        doc.push("    ///".to_owned());
        doc.push("    /// - Parameters:".to_owned());
        doc.extend(list.into_iter().map(|l| format!("    {l}")));
        doc.push(format!(
            "    /// - Throws: ``{}`` for a documented error status, ``{}`` for another status, ``{}`` for a success body that does not decode; `URLError` (and the error of a canceled `Task`) from `URLSession` as it is.",
            self.name("APIError"),
            self.name("UnexpectedStatusError"),
            self.name("DecodeError")
        ));

        let mut attrs = Vec::new();
        if op.deprecated {
            attrs.push(
                "    @available(*, deprecated, message: \"this operation is deprecated in the API description\")"
                    .to_owned(),
            );
        } else if m.uses_deprecated {
            attrs.push(
                "    @available(*, deprecated, message: \"this uses a model that is deprecated in the API description\")"
                    .to_owned(),
            );
        }
        self.cx.render(
            "urlsession/operation.swift.jinja",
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
                    "[{}]",
                    a.iter().map(|s| self.lit(s)).collect::<Vec<_>>().join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        c.line(format!(
            "try _authorize(&_rb, operation: {}, anonymous: {anonymous}, alternatives: [{list}])",
            self.lit(op.id.as_str())
        ));
    }

    // -- parameters ---------------------------------------------------------------

    /// Lines setting `var` to `expr` (of type `ty`) as text in `form`.
    fn text(&self, c: &mut Code, ty: &TypeRef, form: TextForm, expr: &str, var: &str) {
        let codec = self.cx.codec();
        match form {
            TextForm::Text => self.bind(c, var, &codec.encode_text(self.cx, ty, expr)),
            TextForm::Json => {
                self.bind(c, "_data", &codec.encode_json(self.cx, ty, expr));
                c.line(format!(
                    "let {var} = String(decoding: _data, as: UTF8.self)"
                ));
            }
        }
    }

    fn param(&self, c: &mut Code, pp: &ParamPlan) {
        let p = pp.param;
        let wire = self.lit(&p.wire_name);
        let w = self.name("GeirsWire");
        let name = &pp.name;
        match pp.holder {
            Holder::Optional => c.open(format!("if let {name} = {name} {{")),
            _ => c.open("do {"),
        }
        let enc = &pp.encoding;
        let style = enc.args.style.map_or("", style_const);
        let explode = enc.args.explode.unwrap_or_default();
        let reserved = enc.args.allow_reserved.unwrap_or_default();
        match enc.value {
            ValueEncoding::Text(form) => {
                self.text(c, &p.ty, form, name, "_t");
                c.line(match enc.location {
                    ParamLocation::Path => format!("_rb.pathScalar({style}, {wire}, _t)"),
                    ParamLocation::Query => {
                        format!("_rb.addQuery({wire}, _t, allowReserved: {reserved})")
                    }
                    ParamLocation::Header => format!("_rb.headers.set({wire}, _t)"),
                    ParamLocation::Cookie => format!("_rb.addCookie({wire}, _t)"),
                });
            }
            ValueEncoding::Items {
                item,
                skip_null,
                form,
                ..
            } => {
                c.line("var _items: [String] = []");
                if skip_null {
                    c.open(format!("for _it in {name} {{"));
                    c.line("guard let _item = _it else {");
                    c.line("    continue");
                    c.line("}");
                } else {
                    c.open(format!("for _item in {name} {{"));
                }
                self.text(c, item, form, "_item", "_t");
                c.line("_items.append(_t)");
                c.close();
                c.line(match enc.location {
                    ParamLocation::Path => {
                        format!("_rb.pathArray({style}, {wire}, _items, explode: {explode})")
                    }
                    ParamLocation::Query => format!(
                        "_rb.queryArray({wire}, _items, style: {style}, explode: {explode}, allowReserved: {reserved})"
                    ),
                    ParamLocation::Header => {
                        format!("_rb.headers.set({wire}, {w}.headerArray(_items))")
                    }
                    ParamLocation::Cookie => {
                        format!("_rb.cookieArray({wire}, _items, explode: {explode})")
                    }
                });
            }
            ValueEncoding::Pairs => {
                let codec = self.cx.codec();
                self.bind(c, "_data", &codec.encode_json(self.cx, &p.ty, name));
                c.line(format!("let _pairs = try {w}.objectPairs(_data)"));
                c.line(match enc.location {
                    ParamLocation::Path => {
                        format!("_rb.pathObject({style}, {wire}, _pairs, explode: {explode})")
                    }
                    ParamLocation::Query => format!(
                        "_rb.queryObject({wire}, _pairs, style: {style}, explode: {explode}, allowReserved: {reserved})"
                    ),
                    ParamLocation::Header => {
                        format!("_rb.headers.set({wire}, {w}.headerObject(_pairs, explode: {explode}))")
                    }
                    ParamLocation::Cookie => {
                        format!("_rb.cookieObject({wire}, _pairs, explode: {explode})")
                    }
                });
            }
        }
        c.close();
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
        let open = |c: &mut Code| {
            if b.optional {
                c.open(format!("if let {arg} = {arg} {{"));
            } else {
                c.open("do {");
            }
        };
        match &b.kind {
            BodyPlanKind::Json { ty, .. } => {
                open(c);
                if let Some(check) = codec.validate(self.cx, ty, arg) {
                    let code = self.snip(&check);
                    c.line(format!("_ = {code}"));
                }
                self.bind(c, "_data", &codec.encode_json(self.cx, ty, arg));
                c.line(format!(
                    "_rb.setBody(_data, contentType: {})",
                    self.lit(&media(codec.json_media_type()))
                ));
                c.close();
            }
            BodyPlanKind::Text => {
                open(c);
                c.line(format!(
                    "_rb.setBody(Data({arg}.utf8), contentType: {})",
                    self.lit(&media("text/plain"))
                ));
                c.close();
            }
            BodyPlanKind::Bytes => {
                open(c);
                c.line(format!(
                    "_rb.setBody({arg}, contentType: {})",
                    self.lit(&media("application/octet-stream"))
                ));
                c.close();
            }
            BodyPlanKind::Form {
                id,
                multipart,
                parts,
            } => {
                open(c);
                let field = |p: &PartPlan| self.snip(&codec.form_field(self.cx, id, p.part, arg));
                self.form(c, parts, *multipart, &field);
                c.close();
            }
            BodyPlanKind::Inline {
                multipart, parts, ..
            } => {
                open(c);
                let field = |p: &PartPlan| format!("{arg}.{}", p.field);
                self.form(c, parts, *multipart, &field);
                c.close();
            }
        }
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
        let w = self.name("GeirsWire");
        if multipart {
            c.line(format!("var _mp = {w}.Multipart()"));
        } else {
            c.line(format!("var _form: [{w}.Pair] = []"));
        }
        for p in parts {
            let wire = self.lit(&p.part.wire_name);
            let expr = field(p);
            // A scope per part keeps the locals apart.
            let value = match p.holder {
                Holder::Value => {
                    c.open("do {");
                    expr
                }
                Holder::Optional => {
                    c.open(format!("if let _v = {expr} {{"));
                    "_v".to_owned()
                }
                Holder::Nullable => {
                    c.open(format!("if case .value(let _v) = {expr} {{"));
                    "_v".to_owned()
                }
            };
            let value = if p.array {
                c.open(format!("for _item in {value} {{"));
                "_item".to_owned()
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
                            format!("{v}.fileName"),
                            format!("{v}.contentType ?? {}", self.lit(&default)),
                            format!("{v}.data"),
                        ),
                        PartValue::RawBytes | PartValue::Other => {
                            ("nil".to_owned(), self.lit(&default), v)
                        }
                    };
                    if multipart {
                        c.line(format!(
                            "_mp.part(name: {wire}, fileName: {name}, contentType: {ct}, {data})"
                        ));
                    } else {
                        c.line(format!(
                            "_form.append({w}.Pair(key: {wire}, value: String(decoding: {data}, as: UTF8.self)))"
                        ));
                    }
                }
                PartKind::Text => {
                    self.bind(c, "_t", &snippet.value);
                    if multipart {
                        let ct = snippet
                            .content_type
                            .as_deref()
                            .map_or_else(|| "nil".to_owned(), |ct| self.lit(ct));
                        c.line(format!(
                            "_mp.part(name: {wire}, contentType: {ct}, Data(_t.utf8))"
                        ));
                    } else {
                        c.line(format!("_form.append({w}.Pair(key: {wire}, value: _t))"));
                    }
                }
                PartKind::Json => {
                    self.bind(c, "_data", &snippet.value);
                    if multipart {
                        let ct = snippet
                            .content_type
                            .clone()
                            .unwrap_or_else(|| codec.json_media_type().to_owned());
                        c.line(format!(
                            "_mp.part(name: {wire}, contentType: {}, _data)",
                            self.lit(&ct)
                        ));
                    } else {
                        c.line(format!(
                            "_form.append({w}.Pair(key: {wire}, value: String(decoding: _data, as: UTF8.self)))"
                        ));
                    }
                }
            }
            if p.array {
                c.close();
            }
            c.close();
        }
        if multipart {
            c.line("let _finished = _mp.finish()");
            c.line("_rb.setBody(_finished.body, contentType: _finished.contentType)");
        } else {
            c.line(format!(
                "_rb.setBody({w}.formEncode(_form), contentType: \"application/x-www-form-urlencoded\")"
            ));
        }
    }

    // -- responses ----------------------------------------------------------------

    /// The doc paragraph of a streaming method: what it returns and which
    /// declared response headers can be read from the stream.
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
                    "``{}`` (an `AsyncSequence` of events that also has `statusCode`, `headers`, `lastEventID` and `retry`, the last event ID and reconnection time seen so far)",
                    self.name("EventStream")
                ),
            ),
            StreamKind::Lines => (
                "JSON lines",
                format!(
                    "``{}`` (an `AsyncSequence` of items that also has `statusCode` and `headers`)",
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
            "{lead}: returns a {handle} once the status is known (a status error is thrown before). Iterate it once: the response stays open until the iteration ends, and canceling the `Task` or dropping the stream cancels the request. An item that does not decode throws a ``{}``, a read failure the `URLError`.",
            self.name("DecodeError")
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

    /// The expression that turns the open body `_body` into the stream.
    fn stream_value(&self, s: &StreamPayload) -> String {
        let wire = self.name("GeirsWire");
        let decode = |item: &TypeRef, expr: &str| {
            let snip = self.cx.codec().decode_json(self.cx, item, expr);
            self.snip(&snip)
        };
        match s.kind {
            StreamKind::Lines => {
                let code = s
                    .item_type()
                    .map_or_else(|| "_d".to_owned(), |t| decode(&t, "_d"));
                format!("{wire}.lines(_body, _http) {{ _d in {code} }}")
            }
            StreamKind::Sse => match s.item_type() {
                None => format!("{wire}.events(_body, _http) {{ _, _d in _d }}"),
                Some(t) if s.by_event() => {
                    let rows: Vec<String> = event_decl_table(&s.events)
                        .into_iter()
                        .map(|(name, kind)| format!("{}: {}", self.lit(&name), self.lit(kind)))
                        .collect();
                    let json = format!("{wire}.eventObject(_n, _d, [{}])", rows.join(", "));
                    let code = decode(&t, &json);
                    format!("{wire}.events(_body, _http) {{ _n, _d in {code} }}")
                }
                Some(t) => {
                    let code = decode(&t, "Data(_d.utf8)");
                    format!("{wire}.events(_body, _http) {{ _, _d in {code} }}")
                }
            },
        }
    }

    fn headers_expr(&self) -> String {
        format!("{}.headers(_http)", self.name("GeirsWire"))
    }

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
            Shape::Struct { name, .. } => {
                let case = match value {
                    Some(v) => format!(".{}({v})", item.case),
                    None => format!(".{}", item.case),
                };
                c.line(format!(
                    "return {name}(statusCode: _http.statusCode, headers: {}, body: {case})",
                    self.headers_expr()
                ));
            }
        }
    }

    fn responses(&self, c: &mut Code, r: &ResponsePlan) {
        let codec = self.cx.codec();
        let shape = &r.shape;
        let headers = self.headers_expr();
        let streamed = stream_of(r).is_some();
        // A streaming method reads the body of any other status whole.
        let read = |c: &mut Code| {
            if streamed {
                c.line("let _bytes = try await _body.collect()");
            }
        };
        if streamed {
            c.line("let (_body, _http) = try await _open(_rb, options)");
        } else {
            c.line("let (_bytes, _http) = try await _send(_rb, options)");
        }
        c.open("switch _http.statusCode {");
        for (item, success) in r.ordered() {
            c.case(format!("case {}:", pattern(StatusTest::of(item.status))));
            if let Payload::Stream(s) = &item.payload
                && success
                && streamed
            {
                let value = self.stream_value(s);
                self.success_return(c, shape, item, Some(&value));
                continue;
            }
            read(c);
            if success {
                match &item.payload {
                    Payload::None => self.success_return(c, shape, item, None),
                    Payload::Bytes | Payload::Stream(_) => {
                        self.success_return(c, shape, item, Some("_bytes"))
                    }
                    Payload::Text => {
                        c.line("let _text = String(decoding: _bytes, as: UTF8.self)");
                        self.success_return(c, shape, item, Some("_text"));
                    }
                    Payload::Json { ty, nullable } => {
                        let ty = &value_type(ty, *nullable);
                        let s = codec.decode_json(self.cx, ty, "_bytes");
                        let code = self.snip(&s);
                        c.line(format!("let _value: {}", item.value_ty));
                        c.open("do {");
                        c.line(format!("_value = {code}"));
                        c.depth -= 1;
                        c.line("} catch {");
                        c.depth += 1;
                        c.line(format!(
                            "throw {}(statusCode: _http.statusCode, headers: {headers}, body: _bytes, underlying: error)",
                            self.name("DecodeError")
                        ));
                        c.close();
                        self.success_return(c, shape, item, Some("_value"));
                    }
                }
            } else {
                let parsed = match item.payload.error_value() {
                    ErrorValue::Absent => "nil".to_owned(),
                    ErrorValue::Text => "String(decoding: _bytes, as: UTF8.self)".to_owned(),
                    ErrorValue::Json(ty) => {
                        let s = codec.decode_json(self.cx, &ty, "_bytes");
                        let code = self.snip(&s);
                        if s.fallible {
                            let rest = code.strip_prefix("try ").unwrap_or(&code);
                            format!("try? {rest}")
                        } else {
                            code
                        }
                    }
                };
                c.line(format!("let _parsed: (any Sendable)? = {parsed}"));
                c.line(format!(
                    "throw {}(statusCode: _http.statusCode, headers: {headers}, body: _bytes, parsed: _parsed)",
                    self.name("APIError")
                ));
            }
        }
        if r.any_2xx_succeeds() {
            c.case("case 200...299:");
            c.line("return");
        }
        c.case("default:");
        read(c);
        c.line(format!(
            "throw {}(statusCode: _http.statusCode, headers: {headers}, body: _bytes)",
            self.name("UnexpectedStatusError")
        ));
        c.close();
    }
}

/// The streaming payload of the one success response of `resp`.
fn stream_of(resp: &ResponsePlan) -> Option<&StreamPayload> {
    if !matches!(resp.shape, Shape::Stream { .. }) {
        return None;
    }
    resp.success.iter().find_map(|i| match &i.payload {
        Payload::Stream(s) => Some(s),
        _ => None,
    })
}

/// A `case` pattern for a status test (`404`, `400...499`,
/// `..<200, 300...`).
fn pattern(test: StatusTest) -> String {
    match test {
        StatusTest::Exact(code) => code.to_string(),
        StatusTest::Range { lo, hi } => format!("{lo}...{hi}"),
        StatusTest::Outside2xx => "..<200, 300...".to_owned(),
    }
}

fn style_const(style: ParamStyle) -> &'static str {
    match style {
        ParamStyle::Simple => ".simple",
        ParamStyle::Label => ".label",
        ParamStyle::Matrix => ".matrix",
        ParamStyle::Form => ".form",
        ParamStyle::SpaceDelimited => ".spaceDelimited",
        ParamStyle::PipeDelimited => ".pipeDelimited",
        ParamStyle::DeepObject => ".deepObject",
    }
}

fn unescape_label(label: &str) -> &str {
    crate::naming::unescape(label)
}
