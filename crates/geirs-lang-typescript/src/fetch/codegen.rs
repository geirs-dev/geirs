//! Renders the plan: `src/operations/<op>.ts`, `src/operations/index.ts`,
//! `src/security.ts`, `src/client.ts` and the runtime files.

use std::collections::BTreeMap;

use geirs_core::{
    BodyContent, BodyKind, FormPart, Ir, ParamLocation, ParamStyle, PathSegment, SecurityKind,
    StatusCode, TypeRef,
};
use geirs_plugin::client::{self, StatusTest, StreamKind, StreamPayload};
use geirs_plugin::{Code, EmitCtx, Output, PartKind, Result, Snippet};
use serde::Serialize;

use super::plan::{self, FnPlan, OpPlan, ParamPlan, Payload, ResponsePlan, Shape, Taken};
use crate::docs;
use crate::fmt::{self, Expr, parse_expr};
use crate::fmt::{inline_object, member_texts};
use crate::imports::Imports;
use crate::imports::prelude;
use crate::naming::{camel, quote};

const HTTP: &str = "runtime/http";
const STREAM: &str = "runtime/stream";
const ERRORS: &str = "runtime/errors";
const PARAMS: &str = "runtime/params";
const FORM: &str = "runtime/form";
const AUTH: &str = "runtime/auth";
const SECURITY: &str = "security";

#[derive(Serialize)]
struct FileView {
    prelude: String,
    body: String,
}

#[derive(Serialize)]
struct HttpView {
    stream: bool,
}

#[derive(Serialize)]
struct StreamView {
    sse: bool,
    lines: bool,
    union: bool,
}

#[derive(Serialize)]
struct IndexView {
    modules: Vec<String>,
}

/// The constant naming a security scheme in `security.ts`, and its key in
/// `Credentials`.
#[derive(Debug, Clone)]
pub struct SchemeNames {
    pub constant: String,
    pub key: String,
}

/// Names of every security scheme, by id.
pub fn scheme_names(ir: &Ir) -> BTreeMap<String, SchemeNames> {
    let mut used_keys = std::collections::BTreeSet::new();
    let mut out = BTreeMap::new();
    for s in &ir.security_schemes {
        let mut key = camel(&s.name);
        let base = key.clone();
        let mut n = 2;
        while !used_keys.insert(key.clone()) {
            key = format!("{base}{n}");
            n += 1;
        }
        out.insert(
            s.id.to_string(),
            SchemeNames {
                constant: format!("{key}Scheme"),
                key,
            },
        );
    }
    out
}

/// The plans of every operation, with the names the codegen uses.
pub fn plans<'a>(cx: &EmitCtx<'a>) -> Vec<OpPlan<'a>> {
    let schemes: Vec<String> = scheme_names(cx.ir)
        .into_values()
        .map(|s| s.constant)
        .collect();
    let mut taken = Taken::new(cx.ir, cx.naming(), &schemes);
    plan::plan_all(cx.ir, cx.naming(), &mut taken)
}

pub fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let plans = plans(cx);
    let schemes = scheme_names(cx.ir);
    let layout = crate::layout::layout(cx);
    let module_of = |id: &geirs_core::TypeId| layout.module_of(id);
    let mut modules = Vec::new();
    for p in &plans {
        let path = format!("src/operations/{}.ts", p.module);
        let mut imp = Imports::new();
        let mut body = String::new();
        let mut deprecated = false;
        let text = Op {
            cx,
            plan: p,
            schemes: &schemes,
        }
        .render(&mut imp, &mut deprecated)?;
        body.push_str(&text);
        let rendered = imp.render(&path, &module_of);
        let view = FileView {
            prelude: prelude(deprecated, &rendered),
            body: body.trim_end_matches('\n').to_owned(),
        };
        out.add(path, cx.render("fetch/operation.ts.jinja", &view)?)?;
        modules.push(format!("./{}.js", p.module));
    }
    out.add(
        "src/operations/index.ts",
        cx.render("fetch/index.ts.jinja", &IndexView { modules })?,
    )?;
    out.add("src/security.ts", security(cx, &schemes)?)?;
    out.add("src/client.ts", aggregate(cx, &plans)?)?;
    for (path, template) in [
        ("src/runtime/errors.ts", "fetch/runtime/errors.ts.jinja"),
        ("src/runtime/auth.ts", "fetch/runtime/auth.ts.jinja"),
        ("src/runtime/params.ts", "fetch/runtime/params.ts.jinja"),
    ] {
        out.add(path, cx.render(template, &())?)?;
    }
    let sse = client::uses_event_stream(cx.ir);
    let lines = client::uses_json_lines(cx.ir);
    out.add(
        "src/runtime/http.ts",
        cx.render(
            "fetch/runtime/http.ts.jinja",
            &HttpView {
                stream: sse || lines,
            },
        )?,
    )?;
    if sse || lines {
        out.add(
            "src/runtime/stream.ts",
            cx.render(
                "fetch/runtime/stream.ts.jinja",
                &StreamView {
                    sse,
                    lines,
                    union: client::uses_event_union(cx.ir),
                },
            )?,
        )?;
    }
    let forms = cx.ir.operations.iter().any(|op| {
        op.body.as_ref().is_some_and(|b| {
            b.contents.iter().any(|c| {
                matches!(
                    c.kind,
                    BodyKind::Multipart { .. } | BodyKind::FormUrlEncoded { .. }
                )
            })
        })
    });
    if forms {
        out.add(
            "src/runtime/form.ts",
            cx.render("fetch/runtime/form.ts.jinja", &())?,
        )?;
    }
    Ok(())
}

/// One generated function of a [`FnPlan`]: the primary one, or its stream
/// alternative.
struct Variant<'p> {
    name: &'p str,
    response: &'p ResponsePlan,
    /// An `Accept` header to send besides the one a primary stream sends.
    accept: Option<&'p str>,
    /// The `<op>Stream` function of a JSON operation.
    alternative: bool,
}

struct Op<'a, 'c> {
    cx: &'a EmitCtx<'c>,
    plan: &'a OpPlan<'a>,
    schemes: &'a BTreeMap<String, SchemeNames>,
}

/// Adds a snippet's imports and returns its code.
fn take(imp: &mut Imports, s: Snippet) -> String {
    imp.extend(&s.imports);
    s.code.to_string()
}

impl Op<'_, '_> {
    fn render(&self, imp: &mut Imports, deprecated: &mut bool) -> Result<String> {
        let cx = self.cx;
        let op = self.plan.op;
        let mut out = String::new();
        *deprecated |= op.params.iter().any(|p| p.deprecated);
        // Local functions decoding documented error bodies.
        for e in &self.plan.response.errors {
            if let Payload::Json { ty, nullable } = &e.payload {
                let ty = if *nullable {
                    TypeRef::nullable((*ty).clone())
                } else {
                    (*ty).clone()
                };
                *deprecated |= type_is_deprecated(cx, &ty);
                let t = cx.type_expr(&ty);
                imp.extend(&t.imports);
                imp.ty("RawResponse", &format!("@src:{HTTP}"));
                imp.value("responseText", &format!("@src:{HTTP}"));
                let decode = take(
                    imp,
                    cx.codec().decode_json(cx, &ty, "responseText(response)"),
                );
                out.push_str(&fmt::signature(
                    0,
                    &format!("function bodyOf{}", e.label),
                    &["response: RawResponse".to_owned()],
                    &format!(": {} {{", t.code),
                ));
                out.push_str(&fmt::statement(1, "return ", &parse_expr(&decode), ";"));
                out.push_str("}\n\n");
            }
        }
        if let (Some(stream), Some(name)) =
            (&self.plan.response.stream, &self.plan.response.stream_fn)
        {
            out.push_str(&self.stream_decoder(stream, name, imp, deprecated));
        }
        if let Some(v) = &self.plan.stream
            && let (Some(stream), Some(name)) = (&v.response.stream, &v.response.stream_fn)
        {
            out.push_str(&self.stream_decoder(stream, name, imp, deprecated));
        }
        if let Some(r) = &self.plan.response.result_type {
            out.push_str(&self.result_type(r, imp, deprecated));
            out.push('\n');
        }
        if let Some(e) = &self.plan.response.error_type {
            out.push_str(&self.error_type(e, imp, deprecated));
            out.push('\n');
        }
        for (i, f) in self.plan.functions.iter().enumerate() {
            let primary = Variant {
                name: &f.name,
                response: &self.plan.response,
                accept: None,
                alternative: false,
            };
            out.push_str(&self.function(f, &primary, imp, deprecated)?);
            out.push('\n');
            if let Some(v) = &self.plan.stream {
                let stream = Variant {
                    name: &v.names[i],
                    response: &v.response,
                    accept: Some(&v.accept),
                    alternative: true,
                };
                out.push_str(&self.function(f, &stream, imp, deprecated)?);
                out.push('\n');
            }
        }
        Ok(out)
    }

    /// The type of one item of `stream` (`string` for text data).
    fn stream_item_type(
        &self,
        stream: &StreamPayload,
        imp: &mut Imports,
        deprecated: &mut bool,
    ) -> String {
        match stream.item_type() {
            None => "string".to_owned(),
            Some(ty) => {
                *deprecated |= type_is_deprecated(self.cx, &ty);
                let t = self.cx.type_expr(&ty);
                imp.extend(&t.imports);
                t.code.to_string()
            }
        }
    }

    /// The local function turning the text of one event or line into an
    /// item, and for named events the table of their data kinds.
    fn stream_decoder(
        &self,
        stream: &StreamPayload,
        name: &str,
        imp: &mut Imports,
        deprecated: &mut bool,
    ) -> String {
        let cx = self.cx;
        let item = self.stream_item_type(stream, imp, deprecated);
        let mut out = String::new();
        let (params, expr): (Vec<String>, Expr) = match (stream.kind, stream.item_type()) {
            (_, None) => (vec!["data: string".to_owned()], Expr::atom("data")),
            (StreamKind::Lines, Some(ty)) => (
                vec!["text: string".to_owned()],
                parse_expr(&take(imp, cx.codec().decode_json(cx, &ty, "text"))),
            ),
            (StreamKind::Sse, Some(ty)) if stream.by_event() => {
                imp.ty("EventKind", &format!("@src:{STREAM}"));
                imp.value("eventValue", &format!("@src:{STREAM}"));
                let rows: Vec<String> = client::event_decl_table(&stream.events)
                    .iter()
                    .map(|(wire, kind)| format!("[{}, {}]", quote(wire), quote(kind)))
                    .collect();
                let flat = format!(
                    "const EVENT_KINDS = new Map<string, EventKind>([{}]);",
                    rows.join(", ")
                );
                if rows.len() < 2 && fmt::width(&flat) <= fmt::WIDTH {
                    out.push_str(&flat);
                    out.push('\n');
                } else {
                    out.push_str("const EVENT_KINDS = new Map<string, EventKind>([\n");
                    for r in &rows {
                        out.push_str(&format!("  {r},\n"));
                    }
                    out.push_str("]);\n");
                }
                out.push('\n');
                (
                    vec!["data: string".to_owned(), "event: string".to_owned()],
                    parse_expr(&take(
                        imp,
                        cx.codec()
                            .decode_json(cx, &ty, "eventValue(EVENT_KINDS, event, data)"),
                    )),
                )
            }
            (StreamKind::Sse, Some(ty)) => (
                vec!["data: string".to_owned()],
                parse_expr(&take(imp, cx.codec().decode_json(cx, &ty, "data"))),
            ),
        };
        out.push_str(&fmt::signature(
            0,
            &format!("function {name}"),
            &params,
            &format!(": {item} {{"),
        ));
        out.push_str(&fmt::statement(1, "return ", &expr, ";"));
        out.push_str("}\n\n");
        out
    }

    fn payload_type(&self, p: &Payload, imp: &mut Imports, deprecated: &mut bool) -> Code {
        match p {
            Payload::None => Code::new("undefined"),
            Payload::Text => Code::new("string"),
            Payload::Bytes | Payload::Stream(_) => Code::new("Uint8Array"),
            Payload::Json { ty, nullable } => {
                *deprecated |= type_is_deprecated(self.cx, ty);
                let t = self.cx.type_expr(ty);
                imp.extend(&t.imports);
                if *nullable {
                    crate::types::or_null(&t.code)
                } else {
                    t.code
                }
            }
        }
    }

    fn result_type(&self, name: &str, imp: &mut Imports, deprecated: &mut bool) -> String {
        let mut members = Vec::new();
        let mut parts = Vec::new();
        for s in &self.plan.response.success {
            let status = match s.status {
                StatusCode::Code { code } => code.to_string(),
                _ => "number".to_owned(),
            };
            let body = self.payload_type(&s.payload, imp, deprecated);
            members.push(format!(
                "{{ status: {status}; headers: Headers; body: {body} }}"
            ));
            parts.push((status, body));
        }
        let mut out = fmt::doc_block(
            0,
            &[format!(
                "The result of `{}`: the status, the response headers and the decoded body.",
                self.plan.functions.first().map_or("", |f| f.name.as_str())
            )],
        );
        if let [(status, body)] = parts.as_slice() {
            out.push_str(&format!("export interface {name} {{\n"));
            out.push_str(&format!("  status: {status};\n  headers: Headers;\n"));
            out.push_str(&property(1, "body", false, body));
            out.push_str("}\n");
            return out;
        }
        out.push_str(&fmt::union_type(
            0,
            &format!("export type {name} ="),
            &members,
            ";",
        ));
        out
    }

    fn error_type(&self, name: &str, imp: &mut Imports, deprecated: &mut bool) -> String {
        let mut members: Vec<String> = Vec::new();
        for e in &self.plan.response.errors {
            let t = match &e.payload {
                Payload::None | Payload::Bytes | Payload::Stream(_) => continue,
                p => self.payload_type(p, imp, deprecated),
            };
            for m in member_texts(&t) {
                if !members.contains(&m) {
                    members.push(m);
                }
            }
        }
        members.push("undefined".to_owned());
        let mut out = fmt::doc_block(
            0,
            &["`ApiError.body` of this operation: the decoded body of a documented error status (`undefined` for an undocumented status or a body that does not decode).".to_owned()],
        );
        out.push_str(&fmt::union_type(
            0,
            &format!("export type {name} ="),
            &members,
            ";",
        ));
        out
    }

    fn function(
        &self,
        f: &FnPlan,
        v: &Variant,
        imp: &mut Imports,
        deprecated: &mut bool,
    ) -> Result<String> {
        let op = self.plan.op;
        let r = v.response;
        let mut out = String::new();
        imp.ty("Client", &format!("@src:{HTTP}"));
        imp.ty("RequestOptions", &format!("@src:{HTTP}"));
        imp.value("sendRequest", &format!("@src:{HTTP}"));

        // The args interface (the stream function takes the primary one's).
        if let Some(args) = &f.args_type
            && !v.alternative
        {
            if let Some((name, parts)) = &f.inline_body {
                out.push_str(&self.inline_body_type(name, f, parts, imp, deprecated));
                out.push('\n');
            }
            out.push_str(&self.args_interface(args, f, imp, deprecated));
            out.push('\n');
        }

        // The doc comment.
        let mut doc = docs::lines(&op.doc, None, None, false);
        if !doc.is_empty() {
            doc.push(String::new());
        }
        doc.push(format!(
            "`{} {}`",
            op.method.as_http(),
            op.path.template.replace('`', "'")
        ));
        if f.content.is_some()
            && matches!(
                op.method,
                geirs_core::HttpMethod::Get | geirs_core::HttpMethod::Head
            )
        {
            doc.push(String::new());
            doc.push(format!(
                "The API description gives this {} operation a body, which the Fetch standard forbids: the global `fetch` rejects the call, so pass a `fetch` that sends it (`ClientConfig.fetch`, e.g. one built on `node:http`).",
                op.method.as_http()
            ));
        }
        if self.plan.functions.len() > 1
            && let Some(c) = f.content
        {
            doc.push(String::new());
            doc.push(format!(
                "Sends the body as `{}`.",
                c.content_type.replace('`', "'")
            ));
        }
        if let Some(stream) = &r.stream {
            doc.push(String::new());
            let what = match stream.kind {
                StreamKind::Sse => "Server-Sent Events",
                StreamKind::Lines => "JSON lines",
            };
            let mut text = if v.alternative {
                format!(
                    "Streams the response as {what} (`{}`) instead of returning it as JSON (`{}` does that); set a `stream: true` field of the body yourself when the API needs one. ",
                    stream.content_type.replace('`', "'"),
                    f.name
                )
            } else {
                format!(
                    "Streams the response as {what} (`{}`). ",
                    stream.content_type.replace('`', "'")
                )
            };
            text.push_str("The stream exposes `status` and `headers`");
            if stream.kind == StreamKind::Sse {
                text.push_str(", `lastEventId` and `retry` (reconnecting is up to the caller: pass `Last-Event-ID` in `options.headers`)");
            }
            text.push('.');
            let declared: Vec<String> = op
                .responses
                .iter()
                .filter(|x| x.status.is_success())
                .flat_map(|x| x.headers.iter().map(|h| format!("`{}`", h.wire_name)))
                .collect();
            if !declared.is_empty() {
                text.push_str(&format!(
                    " The API declares the response headers {}.",
                    declared.join(", ")
                ));
            }
            doc.push(text);
        }
        doc.push(String::new());
        doc.push(
            "@throws {ApiError} for a status the API description does not list as a success (`ApiError.body` holds the documented error body)."
                .to_owned(),
        );
        if r.stream.is_some() {
            doc.push(
                "@throws {StreamDecodeError} from the iteration, for an item that does not decode."
                    .to_owned(),
            );
        } else {
            doc.push("@throws {DecodeError} when a success body does not decode.".to_owned());
        }
        if f.content.is_some_and(|c| self.validates(c)) {
            doc.push(
                "@throws {ValidationError} when the body does not satisfy its schema (nothing is sent)."
                    .to_owned(),
            );
        }
        if !op.security.is_empty() {
            doc.push(
                "@throws {RequestError} when no credentials match a security requirement."
                    .to_owned(),
            );
        }
        if op.deprecated {
            doc.push(
                "@deprecated The API description marks this operation as deprecated.".to_owned(),
            );
        }
        out.push_str(&fmt::doc_block(0, &doc));

        // The signature.
        let ret = self.return_type(r, imp, deprecated);
        let mut params = vec!["client: Client".to_owned()];
        if let Some(args) = &f.args_type {
            params.push(if f.args_optional {
                format!("args: {args} = {{}}")
            } else {
                format!("args: {args}")
            });
        }
        params.push("options?: RequestOptions".to_owned());
        out.push_str(&fmt::signature(
            0,
            &format!("export async function {}", v.name),
            &params,
            &format!(": Promise<{ret}> {{"),
        ));

        // The request.
        let mut entries: Vec<(Option<String>, Expr)> = vec![
            (
                Some("operationId".into()),
                Expr::atom(quote(op.id.as_str())),
            ),
            (
                Some("method".into()),
                Expr::atom(quote(op.method.as_http())),
            ),
            (Some("path".into()), Expr::atom(self.path(imp))),
        ];
        let mut prep = String::new();
        let (query, headers, cookies) = self.params(&mut prep, imp);
        if query {
            entries.push((Some("query".into()), Expr::atom("query")));
        }
        if headers {
            entries.push((Some("headers".into()), Expr::atom("headers")));
        }
        if cookies {
            entries.push((Some("cookies".into()), Expr::atom("cookies")));
        }
        if !op.security.is_empty() {
            entries.push((Some("security".into()), Expr::atom(self.security(imp))));
        }
        if let Some(stream) = &r.stream {
            entries.push((
                Some("accept".into()),
                Expr::atom(quote(v.accept.unwrap_or(&stream.content_type))),
            ));
            if let Some(s) = r.success.first() {
                entries.push((
                    Some("streaming".into()),
                    Expr::atom(format!(
                        "(status) => {}",
                        condition(s.status).replace("response.status", "status")
                    )),
                ));
            }
        }
        if let Some(c) = f.content {
            let (content_type, body) = self.body(f, c, &mut prep, imp, deprecated)?;
            if let Some(ct) = content_type {
                entries.push((Some("contentType".into()), Expr::atom(quote(&ct))));
            }
            entries.push((Some("body".into()), body));
        }
        out.push_str(&prep);
        out.push_str(&fmt::object(
            1,
            "const response = await sendRequest(client, options, ",
            &entries,
            ");",
        ));
        out.push_str(&self.dispatch(r, imp));
        out.push_str("}\n");
        Ok(out)
    }

    fn return_type(&self, r: &ResponsePlan, imp: &mut Imports, deprecated: &mut bool) -> String {
        if let Some(t) = &r.result_type {
            return t.clone();
        }
        if let Some(stream) = &r.stream {
            let item = self.stream_item_type(stream, imp, deprecated);
            return match stream.kind {
                StreamKind::Sse => {
                    imp.ty("EventStream", &format!("@src:{STREAM}"));
                    format!("EventStream<{item}>")
                }
                StreamKind::Lines => {
                    imp.ty("JsonLines", &format!("@src:{STREAM}"));
                    format!("JsonLines<{item}>")
                }
            };
        }
        match r.success.first() {
            None => "void".to_owned(),
            Some(s) => match &s.payload {
                Payload::None => "void".to_owned(),
                p => self.payload_type(p, imp, deprecated).to_string(),
            },
        }
    }

    fn args_interface(
        &self,
        name: &str,
        f: &FnPlan,
        imp: &mut Imports,
        deprecated: &mut bool,
    ) -> String {
        let cx = self.cx;
        let mut out = fmt::doc_block(0, &[format!("The inputs of `{}`.", f.name)]);
        out.push_str(&format!("export interface {name} {{\n"));
        for p in &self.plan.params {
            let param = p.param;
            let mut lines = docs::lines(
                &param.doc,
                (!param.constraints.is_empty()).then_some(&param.constraints),
                param.default.as_ref(),
                param.deprecated,
            );
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push(format!(
                "The {} parameter `{}`.",
                location(param.location),
                param.wire_name.replace('`', "'")
            ));
            let lines: Vec<String> = lines;
            out.push_str(&fmt::doc_block(1, &lines));
            *deprecated |= type_is_deprecated(cx, &param.ty);
            let t = cx.param_type_expr(param);
            imp.extend(&t.imports);
            let mut ty = t.code;
            if param.nullable {
                ty = crate::types::or_null(&ty);
            }
            if !param.presence.is_required() {
                ty = crate::types::or_undefined(&ty);
            }
            out.push_str(&property(1, &p.key, !param.presence.is_required(), &ty));
        }
        if let Some(c) = f.content {
            let required = self.plan.body_required();
            let ty = match &c.kind {
                BodyKind::Json { ty, nullable } => {
                    *deprecated |= type_is_deprecated(cx, ty);
                    let t = cx.type_expr(ty);
                    imp.extend(&t.imports);
                    if *nullable {
                        crate::types::or_null(&t.code)
                    } else {
                        t.code
                    }
                }
                BodyKind::Text => Code::new("string"),
                BodyKind::Binary => Code::union([Code::new("Uint8Array"), Code::new("Blob")]),
                BodyKind::Multipart { id: Some(id), .. }
                | BodyKind::FormUrlEncoded { id: Some(id), .. } => {
                    *deprecated |= type_is_deprecated(cx, &TypeRef::Named { id: id.clone() });
                    let t = cx.type_expr(&TypeRef::Named { id: id.clone() });
                    imp.extend(&t.imports);
                    t.code
                }
                BodyKind::Multipart { id: None, .. }
                | BodyKind::FormUrlEncoded { id: None, .. } => f
                    .inline_body
                    .as_ref()
                    .map_or_else(|| Code::new("never"), |(n, _)| Code::new(n.as_str())),
            };
            let mut lines = docs::lines(
                &self
                    .plan
                    .op
                    .body
                    .as_ref()
                    .map(|b| b.doc.clone())
                    .unwrap_or_default(),
                None,
                None,
                false,
            );
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push(format!(
                "The request body (`{}`).",
                c.content_type.replace('`', "'")
            ));
            out.push_str(&fmt::doc_block(1, &lines));
            let ty = if required {
                ty
            } else {
                crate::types::or_undefined(&ty)
            };
            out.push_str(&property(1, "body", !required, &ty));
        }
        out.push_str("}\n");
        out
    }

    fn inline_body_type(
        &self,
        name: &str,
        f: &FnPlan,
        keys: &[plan::InlinePart],
        imp: &mut Imports,
        deprecated: &mut bool,
    ) -> String {
        let cx = self.cx;
        let parts = form_parts(f.content);
        let mut out = fmt::doc_block(0, &[format!("The fields of the body of `{}`.", f.name)]);
        out.push_str(&format!("export interface {name} {{\n"));
        for (p, k) in parts.iter().zip(keys) {
            out.push_str(&fmt::doc_block(1, &docs::lines(&p.doc, None, None, false)));
            *deprecated |= type_is_deprecated(cx, &p.ty);
            let mut ty = self.form_value_type(&p.ty, imp);
            if p.nullable {
                ty = crate::types::or_null(&ty);
            }
            if !p.presence.is_required() {
                ty = crate::types::or_undefined(&ty);
            }
            out.push_str(&property(1, &k.key, !p.presence.is_required(), &ty));
        }
        out.push_str("}\n");
        out
    }

    /// The type of an inline form field: bytes are files.
    fn form_value_type(&self, ty: &TypeRef, imp: &mut Imports) -> Code {
        match ty {
            TypeRef::Primitive(geirs_core::Primitive::Binary) => {
                imp.ty("FileUpload", "@src:runtime/files");
                Code::new("FileUpload")
            }
            TypeRef::Array { items } => {
                // A null item cannot be sent as a part.
                let items = match items.as_ref() {
                    TypeRef::Nullable { inner } => inner,
                    other => other,
                };
                let inner = self.form_value_type(items, imp);
                if crate::types::needs_parens(&inner) {
                    Code::wrap("(", &inner, ")[]")
                } else {
                    Code::wrap("", &inner, "[]")
                }
            }
            other => {
                let t = self.cx.type_expr(other);
                imp.extend(&t.imports);
                t.code
            }
        }
    }

    /// The path as a template literal (a string literal without
    /// parameters).
    fn path(&self, imp: &mut Imports) -> String {
        let cx = self.cx;
        let segments = &self.plan.op.path.segments;
        if !segments
            .iter()
            .any(|s| matches!(s, PathSegment::Param { .. }))
        {
            let literal: String = segments
                .iter()
                .map(|s| match s {
                    PathSegment::Literal { value } => value.as_str(),
                    PathSegment::Param { .. } => "",
                })
                .collect();
            return quote(&literal);
        }
        let mut out = String::from("`");
        for seg in &self.plan.op.path.segments {
            match seg {
                PathSegment::Literal { value } => out.push_str(&template_escape(value)),
                PathSegment::Param { wire_name } => {
                    let Some(p) = self
                        .plan
                        .params
                        .iter()
                        .find(|p| client::is_path_param(p.param, wire_name))
                    else {
                        continue;
                    };
                    let value = format!("args.{}", p.key);
                    let style = style_name(p.param.style);
                    let e = match plan::shape(cx.ir, &p.param.ty) {
                        Shape::Scalar | Shape::Json => {
                            let text = self.text(p, &value, imp);
                            imp.value("pathScalar", &format!("@src:{PARAMS}"));
                            format!("pathScalar({}, {}, {text})", quote(style), quote(wire_name))
                        }
                        Shape::Array(items) => {
                            let list = self.items_text(&p.param.ty, items, &value, imp);
                            imp.value("pathArray", &format!("@src:{PARAMS}"));
                            format!(
                                "pathArray({}, {}, {list}, {})",
                                quote(style),
                                quote(wire_name),
                                p.param.explode
                            )
                        }
                        Shape::Object => {
                            let pairs = self.pairs(p, &value, imp);
                            imp.value("pathObject", &format!("@src:{PARAMS}"));
                            format!(
                                "pathObject({}, {}, {pairs}, {})",
                                quote(style),
                                quote(wire_name),
                                p.param.explode
                            )
                        }
                    };
                    out.push_str("${");
                    out.push_str(&e);
                    out.push('}');
                }
            }
        }
        out.push('`');
        out
    }

    /// The text form of a scalar (or JSON-shaped) parameter value.
    fn text(&self, p: &ParamPlan, value: &str, imp: &mut Imports) -> String {
        let cx = self.cx;
        match plan::shape(cx.ir, &p.param.ty) {
            Shape::Json => take(imp, cx.codec().encode_json(cx, &p.param.ty, value)),
            _ => take(imp, cx.codec().encode_text(cx, &p.param.ty, value)),
        }
    }

    /// The text of every item of an array value.
    fn items_text(&self, ty: &TypeRef, items: &TypeRef, value: &str, imp: &mut Imports) -> String {
        let cx = self.cx;
        let one = take(imp, cx.codec().encode_text(cx, items, "x"));
        if one == "x" && plan::shape(cx.ir, items) == Shape::Scalar {
            return value.to_owned();
        }
        let json = take(imp, cx.codec().encode_json(cx, ty, value));
        imp.value("jsonItems", &format!("@src:{PARAMS}"));
        format!("jsonItems({json})")
    }

    /// The text pairs of an object value.
    fn pairs(&self, p: &ParamPlan, value: &str, imp: &mut Imports) -> String {
        let cx = self.cx;
        let json = take(imp, cx.codec().encode_json(cx, &p.param.ty, value));
        imp.value("jsonPairs", &format!("@src:{PARAMS}"));
        format!("jsonPairs({json})")
    }

    /// Statements adding query, header and cookie parameters; which lists
    /// exist.
    fn params(&self, prep: &mut String, imp: &mut Imports) -> (bool, bool, bool) {
        let cx = self.cx;
        let of = |loc| {
            self.plan
                .params
                .iter()
                .filter(move |p| p.param.location == loc)
        };
        let mut flags = (false, false, false);
        for (loc, list, decl) in [
            (ParamLocation::Query, "query", "const query: string[] = [];"),
            (
                ParamLocation::Header,
                "headers",
                "const headers: [string, string][] = [];",
            ),
            (
                ParamLocation::Cookie,
                "cookies",
                "const cookies: [string, string][] = [];",
            ),
        ] {
            let params: Vec<&ParamPlan> = of(loc).collect();
            if params.is_empty() {
                continue;
            }
            match loc {
                ParamLocation::Query => flags.0 = true,
                ParamLocation::Header => flags.1 = true,
                _ => flags.2 = true,
            }
            prep.push_str(&format!("  {decl}\n"));
            for p in params {
                let value = format!("args.{}", p.key);
                let param = p.param;
                let cond = match (param.presence.is_required(), param.nullable) {
                    (true, false) => None,
                    (true, true) => Some(format!("{value} !== null")),
                    (false, false) => Some(format!("{value} !== undefined")),
                    (false, true) => Some(format!("{value} !== undefined && {value} !== null")),
                };
                let name = quote(&param.wire_name);
                let style = quote(style_name(param.style));
                let call = match (loc, plan::shape(cx.ir, &param.ty)) {
                    (ParamLocation::Query, Shape::Scalar | Shape::Json) => {
                        imp.value("queryScalar", &format!("@src:{PARAMS}"));
                        Expr::call(
                            "queryScalar",
                            vec![
                                Expr::atom(list),
                                Expr::atom(name),
                                parse_expr(&self.text(p, &value, imp)),
                                Expr::atom(param.allow_reserved.to_string()),
                            ],
                        )
                    }
                    (ParamLocation::Query, Shape::Array(items)) => {
                        imp.value("queryArray", &format!("@src:{PARAMS}"));
                        Expr::call(
                            "queryArray",
                            vec![
                                Expr::atom(list),
                                Expr::atom(name),
                                parse_expr(&self.items_text(&param.ty, items, &value, imp)),
                                Expr::atom(style),
                                Expr::atom(param.explode.to_string()),
                                Expr::atom(param.allow_reserved.to_string()),
                            ],
                        )
                    }
                    (ParamLocation::Query, Shape::Object) => {
                        imp.value("queryObject", &format!("@src:{PARAMS}"));
                        Expr::call(
                            "queryObject",
                            vec![
                                Expr::atom(list),
                                Expr::atom(name),
                                parse_expr(&self.pairs(p, &value, imp)),
                                Expr::atom(style),
                                Expr::atom(param.explode.to_string()),
                                Expr::atom(param.allow_reserved.to_string()),
                            ],
                        )
                    }
                    (ParamLocation::Header, shape) => {
                        let text = match shape {
                            Shape::Array(items) => {
                                imp.value("headerArray", &format!("@src:{PARAMS}"));
                                Expr::call(
                                    "headerArray",
                                    vec![parse_expr(
                                        &self.items_text(&param.ty, items, &value, imp),
                                    )],
                                )
                            }
                            Shape::Object => {
                                imp.value("headerObject", &format!("@src:{PARAMS}"));
                                Expr::call(
                                    "headerObject",
                                    vec![
                                        parse_expr(&self.pairs(p, &value, imp)),
                                        Expr::atom(param.explode.to_string()),
                                    ],
                                )
                            }
                            _ => parse_expr(&self.text(p, &value, imp)),
                        };
                        Expr::call(
                            format!("{list}.push"),
                            vec![Expr::Array(vec![Expr::atom(name), text])],
                        )
                    }
                    (_, Shape::Array(items)) => {
                        imp.value("cookieArray", &format!("@src:{PARAMS}"));
                        Expr::call(
                            "cookieArray",
                            vec![
                                Expr::atom(list),
                                Expr::atom(name),
                                parse_expr(&self.items_text(&param.ty, items, &value, imp)),
                                Expr::atom(param.explode.to_string()),
                            ],
                        )
                    }
                    (_, Shape::Object) => {
                        imp.value("cookieObject", &format!("@src:{PARAMS}"));
                        Expr::call(
                            "cookieObject",
                            vec![
                                Expr::atom(list),
                                Expr::atom(name),
                                parse_expr(&self.pairs(p, &value, imp)),
                                Expr::atom(param.explode.to_string()),
                            ],
                        )
                    }
                    (_, _) => Expr::call(
                        format!("{list}.push"),
                        vec![Expr::Array(vec![
                            Expr::atom(name),
                            parse_expr(&self.text(p, &value, imp)),
                        ])],
                    ),
                };
                match cond {
                    None => prep.push_str(&fmt::statement(1, "", &call, ";")),
                    Some(c) => {
                        prep.push_str(&format!("  if ({c}) {{\n"));
                        prep.push_str(&fmt::statement(2, "", &call, ";"));
                        prep.push_str("  }\n");
                    }
                }
            }
        }
        flags
    }

    /// `[[schemeA], [schemeB, schemeC], []]`.
    fn security(&self, imp: &mut Imports) -> String {
        let alts: Vec<String> = self
            .plan
            .op
            .security
            .iter()
            .map(|r| {
                let names: Vec<String> = r
                    .schemes
                    .iter()
                    .filter_map(|s| self.schemes.get(s.scheme.as_str()))
                    .map(|n| {
                        imp.value(&n.constant, &format!("@src:{SECURITY}"));
                        n.constant.clone()
                    })
                    .collect();
                format!("[{}]", names.join(", "))
            })
            .collect();
        format!("[{}]", alts.join(", "))
    }

    /// The body expression (and its content type); statements building it
    /// go to `prep`.
    fn body(
        &self,
        f: &FnPlan,
        c: &BodyContent,
        prep: &mut String,
        imp: &mut Imports,
        deprecated: &mut bool,
    ) -> Result<(Option<String>, Expr)> {
        let cx = self.cx;
        let required = self.plan.body_required();
        let ct = Some(c.content_type.clone());
        Ok(match &c.kind {
            BodyKind::Json { ty, nullable } => {
                *deprecated |= type_is_deprecated(cx, ty);
                let ty = if *nullable {
                    TypeRef::nullable(ty.clone())
                } else {
                    ty.clone()
                };
                let json = take(imp, cx.codec().encode_json(cx, &ty, "args.body"));
                let check = self.validation(&ty, imp);
                if required {
                    if let Some(v) = &check {
                        prep.push_str(&fmt::statement(1, "", v, ";"));
                    }
                    (ct, parse_expr(&json))
                } else {
                    prep.push_str("  let body: string | undefined;\n");
                    prep.push_str("  if (args.body !== undefined) {\n");
                    if let Some(v) = &check {
                        prep.push_str(&fmt::statement(2, "", v, ";"));
                    }
                    prep.push_str(&fmt::statement(2, "body = ", &parse_expr(&json), ";"));
                    prep.push_str("  }\n");
                    (ct, Expr::atom("body"))
                }
            }
            BodyKind::Text => (ct, Expr::atom("args.body")),
            BodyKind::Binary => {
                imp.value("bytesBody", &format!("@src:{HTTP}"));
                if required {
                    (ct, Expr::call("bytesBody", vec![Expr::atom("args.body")]))
                } else {
                    prep.push_str("  let body: BodyInit | undefined;\n");
                    prep.push_str("  if (args.body !== undefined) {\n");
                    prep.push_str("    body = bytesBody(args.body);\n");
                    prep.push_str("  }\n");
                    (ct, Expr::atom("body"))
                }
            }
            BodyKind::Multipart { id, parts } => {
                let inner = if required { 1 } else { 2 };
                let mut s = String::new();
                self.validate_form(&mut s, inner, id.as_ref(), imp);
                s.push_str(&format!(
                    "{}const form = new FormData();\n",
                    fmt::pad(inner)
                ));
                for (i, part) in parts.iter().enumerate() {
                    let field = self.form_field(f, id.as_ref(), part, i);
                    self.form_statement(&mut s, inner, part, &field, true, imp);
                }
                if required {
                    prep.push_str(&s);
                    (None, Expr::atom("form"))
                } else {
                    prep.push_str("  let body: FormData | undefined;\n");
                    prep.push_str("  if (args.body !== undefined) {\n");
                    prep.push_str(&s);
                    prep.push_str("    body = form;\n");
                    prep.push_str("  }\n");
                    (None, Expr::atom("body"))
                }
            }
            BodyKind::FormUrlEncoded { id, parts: fields } => {
                let inner = if required { 1 } else { 2 };
                let mut s = String::new();
                self.validate_form(&mut s, inner, id.as_ref(), imp);
                s.push_str(&format!(
                    "{}const fields: [string, string][] = [];\n",
                    fmt::pad(inner)
                ));
                for (i, part) in fields.iter().enumerate() {
                    let field = self.form_field(f, id.as_ref(), part, i);
                    self.form_statement(&mut s, inner, part, &field, false, imp);
                }
                imp.value("formBody", &format!("@src:{FORM}"));
                if required {
                    prep.push_str(&s);
                    (ct, Expr::call("formBody", vec![Expr::atom("fields")]))
                } else {
                    prep.push_str("  let body: string | undefined;\n");
                    prep.push_str("  if (args.body !== undefined) {\n");
                    prep.push_str(&s);
                    prep.push_str("    body = formBody(fields);\n");
                    prep.push_str("  }\n");
                    (ct, Expr::atom("body"))
                }
            }
        })
    }

    /// The model backend's check of a body of type `ty` before it is sent
    /// (`validation = "on"`), as an expression statement.
    fn validation(&self, ty: &TypeRef, imp: &mut Imports) -> Option<Expr> {
        let v = self.cx.codec().validate(self.cx, ty, "args.body")?;
        Some(parse_expr(&take(imp, v)))
    }

    /// `true` when the model backend checks a body of content `c` before
    /// it is sent.
    fn validates(&self, c: &BodyContent) -> bool {
        let ty = match &c.kind {
            BodyKind::Json { ty, .. } => ty.clone(),
            BodyKind::Multipart { id: Some(id), .. }
            | BodyKind::FormUrlEncoded { id: Some(id), .. } => TypeRef::Named { id: id.clone() },
            _ => return false,
        };
        self.cx
            .codec()
            .validate(self.cx, &ty, "args.body")
            .is_some()
    }

    /// The check of a form body with a model (`validation = "on"`).
    fn validate_form(
        &self,
        s: &mut String,
        indent: usize,
        schema: Option<&geirs_core::TypeId>,
        imp: &mut Imports,
    ) {
        if let Some(id) = schema
            && let Some(v) = self.validation(&TypeRef::Named { id: id.clone() }, imp)
        {
            s.push_str(&fmt::statement(indent, "", &v, ";"));
        }
    }

    /// The expression of one form field of `args.body`.
    fn form_field(
        &self,
        f: &FnPlan,
        schema: Option<&geirs_core::TypeId>,
        part: &FormPart,
        index: usize,
    ) -> String {
        match schema {
            Some(id) => self
                .cx
                .codec()
                .form_field(self.cx, id, part, "args.body")
                .code
                .to_string(),
            None => {
                let key = f
                    .inline_body
                    .as_ref()
                    .and_then(|(_, keys)| keys.get(index))
                    .map_or_else(|| camel(&part.name), |k| k.key.clone());
                format!("args.body.{key}")
            }
        }
    }

    /// Statements appending one part (`multipart`) or field (urlencoded).
    fn form_statement(
        &self,
        s: &mut String,
        indent: usize,
        part: &FormPart,
        field: &str,
        multipart: bool,
        imp: &mut Imports,
    ) {
        let cx = self.cx;
        let array = matches!(part.ty, TypeRef::Array { .. });
        let value = if array { "item" } else { field };
        let ps = cx.codec().form_part(cx, part, value);
        let code = take(imp, ps.value);
        let name = quote(&part.wire_name);
        let call = if multipart {
            match ps.kind {
                PartKind::File => {
                    imp.value("formFile", &format!("@src:{FORM}"));
                    let mut args = vec![Expr::atom("form"), Expr::atom(name), parse_expr(&code)];
                    if let Some(ct) = &ps.content_type {
                        args.push(Expr::atom(quote(ct)));
                    }
                    Expr::call("formFile", args)
                }
                PartKind::Text => {
                    imp.value("formText", &format!("@src:{FORM}"));
                    Expr::call(
                        "formText",
                        vec![Expr::atom("form"), Expr::atom(name), parse_expr(&code)],
                    )
                }
                PartKind::Json => {
                    imp.value("formJson", &format!("@src:{FORM}"));
                    let mut args = vec![Expr::atom("form"), Expr::atom(name), parse_expr(&code)];
                    if let Some(ct) = &ps.content_type {
                        args.push(Expr::atom(quote(ct)));
                    }
                    Expr::call("formJson", args)
                }
            }
        } else {
            let text = match ps.kind {
                PartKind::File => {
                    imp.value("fileText", &format!("@src:{FORM}"));
                    Expr::atom(format!("await fileText({code})"))
                }
                _ => parse_expr(&code),
            };
            Expr::call(
                "fields.push",
                vec![Expr::Array(vec![Expr::atom(name), text])],
            )
        };
        let cond = match (part.presence.is_required(), part.nullable) {
            (true, false) => None,
            (true, true) => Some(format!("{field} !== null")),
            (false, false) => Some(format!("{field} !== undefined")),
            (false, true) => Some(format!("{field} !== undefined && {field} !== null")),
        };
        let mut depth = indent;
        if let Some(c) = &cond {
            s.push_str(&format!("{}if ({c}) {{\n", fmt::pad(depth)));
            depth += 1;
        }
        if array {
            s.push_str(&format!(
                "{}for (const item of {field}) {{\n",
                fmt::pad(depth)
            ));
            s.push_str(&fmt::statement(depth + 1, "", &call, ";"));
            s.push_str(&format!("{}}}\n", fmt::pad(depth)));
        } else {
            s.push_str(&fmt::statement(depth, "", &call, ";"));
        }
        if cond.is_some() {
            s.push_str(&format!("{}}}\n", fmt::pad(indent)));
        }
    }

    /// The response handling after `sendRequest`.
    fn dispatch(&self, r: &ResponsePlan, imp: &mut Imports) -> String {
        let cx = self.cx;
        let op_id = quote(self.plan.op.id.as_str());
        let mut out = String::new();
        let union = r.result_type.is_some();
        let value_of = |p: &Payload, imp: &mut Imports| -> Expr {
            match p {
                Payload::None => Expr::atom("undefined"),
                Payload::Text => {
                    imp.value("responseText", &format!("@src:{HTTP}"));
                    Expr::call("responseText", vec![Expr::atom("response")])
                }
                Payload::Stream(s) => {
                    let (helper, callee) = match s.kind {
                        StreamKind::Sse => ("eventStream", "eventStream"),
                        StreamKind::Lines => ("jsonLines", "jsonLines"),
                    };
                    imp.value(helper, &format!("@src:{STREAM}"));
                    Expr::call(
                        callee,
                        vec![
                            Expr::atom("response"),
                            Expr::atom(r.stream_fn.clone().unwrap_or_default()),
                        ],
                    )
                }
                Payload::Bytes => Expr::atom("response.body"),
                Payload::Json { ty, nullable } => {
                    imp.value("responseText", &format!("@src:{HTTP}"));
                    let ty = if *nullable {
                        TypeRef::nullable((*ty).clone())
                    } else {
                        (*ty).clone()
                    };
                    parse_expr(&take(
                        imp,
                        cx.codec().decode_json(cx, &ty, "responseText(response)"),
                    ))
                }
            }
        };
        if r.success.is_empty() {
            out.push_str(
                "  if (response.status >= 200 && response.status < 300) {\n    return;\n  }\n",
            );
        }
        for s in &r.success {
            out.push_str(&format!("  if ({}) {{\n", condition(s.status)));
            if union {
                let status = match s.status {
                    StatusCode::Code { code } => code.to_string(),
                    _ => "response.status".to_owned(),
                };
                let entries = vec![
                    (Some("status".to_owned()), Expr::atom(status)),
                    (Some("headers".to_owned()), Expr::atom("response.headers")),
                    (Some("body".to_owned()), value_of(&s.payload, imp)),
                ];
                out.push_str(&inline_object(2, "return ", &entries, ";"));
            } else if s.payload == Payload::None {
                out.push_str("    return;\n");
            } else {
                out.push_str(&fmt::statement(
                    2,
                    "return ",
                    &value_of(&s.payload, imp),
                    ";",
                ));
            }
            out.push_str("  }\n");
        }
        imp.value("ApiError", &format!("@src:{ERRORS}"));
        for e in &r.errors {
            let body = match &e.payload {
                Payload::Json { .. } => {
                    imp.value("errorBody", &format!("@src:{HTTP}"));
                    Expr::call(
                        "errorBody",
                        vec![
                            Expr::atom("response"),
                            Expr::atom(format!("bodyOf{}", e.label)),
                        ],
                    )
                }
                Payload::Text => {
                    imp.value("responseText", &format!("@src:{HTTP}"));
                    imp.value("errorBody", &format!("@src:{HTTP}"));
                    Expr::call(
                        "errorBody",
                        vec![Expr::atom("response"), Expr::atom("responseText")],
                    )
                }
                _ => continue,
            };
            out.push_str(&format!("  if ({}) {{\n", condition(e.status)));
            out.push_str(&fmt::statement(
                2,
                "throw ",
                &Expr::call(
                    "new ApiError",
                    vec![Expr::atom(op_id.clone()), Expr::atom("response"), body],
                ),
                ";",
            ));
            out.push_str("  }\n");
        }
        out.push_str(&format!(
            "  throw new ApiError({op_id}, response, undefined);\n"
        ));
        out
    }
}

/// The condition matching a documented status.
fn condition(s: StatusCode) -> String {
    match StatusTest::of(s) {
        StatusTest::Exact(code) => format!("response.status === {code}"),
        StatusTest::Range { lo, hi } => {
            format!("response.status >= {lo} && response.status < {}", hi + 1)
        }
        StatusTest::Outside2xx => "response.status < 200 || response.status >= 300".to_owned(),
    }
}

fn form_parts(content: Option<&BodyContent>) -> &[FormPart] {
    match content.map(|c| &c.kind) {
        Some(BodyKind::Multipart { parts, .. }) => parts,
        Some(BodyKind::FormUrlEncoded { parts: fields, .. }) => fields,
        _ => &[],
    }
}

fn location(l: ParamLocation) -> &'static str {
    match l {
        ParamLocation::Path => "path",
        ParamLocation::Query => "query",
        ParamLocation::Header => "header",
        ParamLocation::Cookie => "cookie",
    }
}

fn style_name(s: ParamStyle) -> &'static str {
    match s {
        ParamStyle::Simple => "simple",
        ParamStyle::Label => "label",
        ParamStyle::Matrix => "matrix",
        ParamStyle::Form => "form",
        ParamStyle::SpaceDelimited => "spaceDelimited",
        ParamStyle::PipeDelimited => "pipeDelimited",
        ParamStyle::DeepObject => "deepObject",
    }
}

fn template_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${")
}

/// `  name[?]: T;` (unions wrapped).
fn property(indent: usize, name: &str, optional: bool, ty: &Code) -> String {
    let head = format!("{name}{}:", if optional { "?" } else { "" });
    fmt::union_type(indent, &head, &member_texts(ty), ";")
}

/// `true` when `ty` names a deprecated type (directly or nested).
pub fn type_is_deprecated(cx: &EmitCtx, ty: &TypeRef) -> bool {
    let mut found = false;
    geirs_core::walk_type_ref(ty, &mut |r, _| {
        if let TypeRef::Named { id } = r
            && cx.ir.types.get(id).is_some_and(|d| d.deprecated)
        {
            found = true;
        }
    });
    found
}

/// `src/security.ts`.
fn security(cx: &EmitCtx, schemes: &BTreeMap<String, SchemeNames>) -> Result<String> {
    let mut imp = Imports::new();
    let mut body = String::new();
    let mut members = String::new();
    let mut consts = String::new();
    for s in &cx.ir.security_schemes {
        let Some(n) = schemes.get(s.id.as_str()) else {
            continue;
        };
        let (kind, location, name, credential, what) = match &s.kind {
            SecurityKind::ApiKey {
                wire_name,
                location,
            } => {
                let loc = match location {
                    geirs_core::ApiKeyLocation::Header => "header",
                    geirs_core::ApiKeyLocation::Query => "query",
                    geirs_core::ApiKeyLocation::Cookie => "cookie",
                };
                (
                    "apiKey",
                    Some(loc),
                    Some(wire_name.clone()),
                    Some("Credential"),
                    format!("an API key in the {loc} `{wire_name}`"),
                )
            }
            SecurityKind::HttpBearer { .. } => (
                "bearer",
                None,
                None,
                Some("Credential"),
                "a bearer token (`Authorization: Bearer <token>`)".to_owned(),
            ),
            SecurityKind::HttpBasic => (
                "basic",
                None,
                None,
                Some("BasicCredential"),
                "HTTP basic credentials".to_owned(),
            ),
            SecurityKind::OAuth2 { .. } => (
                "bearer",
                None,
                None,
                Some("Credential"),
                "an OAuth 2 access token, sent as a bearer token".to_owned(),
            ),
            SecurityKind::OpenIdConnect { .. } => (
                "bearer",
                None,
                None,
                Some("Credential"),
                "an OpenID Connect token, sent as a bearer token".to_owned(),
            ),
            SecurityKind::MutualTls => (
                "external",
                None,
                None,
                None,
                "mutual TLS, configured outside the client".to_owned(),
            ),
        };
        let mut doc = docs::lines(&s.doc, None, None, false);
        if !doc.is_empty() {
            doc.push(String::new());
        }
        doc.push(format!("`{}`: {what}.", s.id.as_str().replace('`', "'")));
        if let Some(c) = credential {
            imp.ty(c, &format!("@src:{AUTH}"));
            members.push_str(&fmt::doc_block(1, &doc));
            members.push_str(&format!("  {}?: {c} | undefined;\n", n.key));
        }
        imp.ty("Scheme", &format!("@src:{AUTH}"));
        consts.push_str(&fmt::doc_block(0, &doc));
        let mut entries = vec![
            (Some("id".to_owned()), Expr::atom(quote(s.id.as_str()))),
            (Some("key".to_owned()), Expr::atom(quote(&n.key))),
            (Some("kind".to_owned()), Expr::atom(quote(kind))),
        ];
        if let Some(l) = location {
            entries.push((Some("in".to_owned()), Expr::atom(quote(l))));
        }
        if let Some(name) = name {
            entries.push((Some("name".to_owned()), Expr::atom(quote(&name))));
        }
        consts.push_str(&fmt::object(
            0,
            &format!("export const {}: Scheme = ", n.constant),
            &entries,
            ";",
        ));
        consts.push('\n');
    }
    body.push_str(&fmt::doc_block(
        0,
        &["Credentials, one per security scheme (a value, or a function returning one per request). Operations use the first security requirement whose schemes all have one.".to_owned()],
    ));
    if members.is_empty() {
        body.push_str("export type Credentials = Record<string, never>;\n");
    } else {
        body.push_str("export interface Credentials {\n");
        body.push_str(&members);
        body.push_str("}\n");
    }
    if !consts.is_empty() {
        body.push('\n');
        body.push_str(consts.trim_end_matches('\n'));
        body.push('\n');
    }
    let rendered = imp.render("src/security.ts", &|_| None);
    cx.render(
        "fetch/security.ts.jinja",
        &FileView {
            prelude: prelude(false, &rendered),
            body: body.trim_end_matches('\n').to_owned(),
        },
    )
}

/// `src/client.ts`: every operation bound to one client.
fn aggregate(cx: &EmitCtx, plans: &[OpPlan]) -> Result<String> {
    let mut imp = Imports::new();
    if plans.iter().any(|p| !p.functions.is_empty()) {
        imp.ty("Client", &format!("@src:{HTTP}"));
    }
    imp.ty("ClientConfig", &format!("@src:{HTTP}"));
    imp.value("createClient", &format!("@src:{HTTP}"));
    let mut entries = String::new();
    let mut deprecated = false;
    for p in plans {
        let streams = p.stream.iter().flat_map(|v| v.names.iter());
        for name in p.functions.iter().map(|f| &f.name).chain(streams) {
            imp.value(name, &format!("@src:operations/{}", p.module));
            if p.op.deprecated {
                deprecated = true;
                entries.push_str(&fmt::doc_block(
                    2,
                    &[
                        "@deprecated The API description marks this operation as deprecated."
                            .to_owned(),
                    ],
                ));
            }
            let head = format!("{name}: (...rest: Rest<typeof {name}>) =>");
            let call = format!("{name}(client, ...rest),");
            let flat = format!("    {head} {call}");
            if fmt::width(&flat) <= fmt::WIDTH {
                entries.push_str(&flat);
                entries.push('\n');
            } else {
                entries.push_str(&format!("    {head}\n      {call}\n"));
            }
        }
    }
    let mut body = String::new();
    if !entries.is_empty() {
        body.push_str(
            "type Rest<F> = F extends (client: Client, ...rest: infer R) => unknown ? R : never;\n\n",
        );
    }
    body.push_str(&fmt::doc_block(
        0,
        &[
            "Every operation bound to one client: `api.createPage(args)`.".to_owned(),
            String::new(),
            "This entry imports **every** operation, so a bundle that uses it holds the whole client. That suits scripts, servers and tests; front-end code should import single operations from `<package>/operations/<name>` instead, so its bundle only holds the operations it calls.".to_owned(),
        ],
    ));
    body.push_str("export function createApiClient(config: ClientConfig) {\n");
    if entries.is_empty() {
        body.push_str("  return { client: createClient(config) };\n}\n");
    } else {
        body.push_str("  const client = createClient(config);\n");
        body.push_str("  return {\n");
        body.push_str(&entries);
        body.push_str("  };\n}\n");
    }
    body.push_str("\n/** The object `createApiClient` returns. */\n");
    body.push_str("export type ApiClient = ReturnType<typeof createApiClient>;\n");
    let rendered = imp.render("src/client.ts", &|_| None);
    cx.render(
        "fetch/client.ts.jinja",
        &FileView {
            prelude: prelude(deprecated, &rendered),
            body: body.trim_end_matches('\n').to_owned(),
        },
    )
}
