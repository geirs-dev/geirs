//! Renders the `reqwest` client: `src/client.rs`.
//!
//! The plan (`plan.rs`) decides names and shapes; this module writes the
//! code. Values reach the models only through `cx.codec()` snippets, which
//! are qualified (`Foo` becomes `crate::models::Foo`) because `client.rs`
//! does not import the models.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use geirs_core::{
    ApiKeyLocation, BodyKind, FormPart, Ir, Operation, Param, ParamLocation, ParamStyle, Presence,
    Primitive, SecurityKind, TypeKind, TypeRef, walk_type_ref,
};
use geirs_plugin::client::{
    Alternative, StatusTest, StreamKind, StreamPayload, accept_header, accept_header_of,
    event_decl_table, is_path_param, status_rank, uses_event_stream, uses_json_lines,
};
use geirs_plugin::{Code, EmitCtx, Output, PartKind, Result, Snippet};
use serde::Serialize;

use super::ReqwestOptions;
use super::plan::{
    MethodPlan, OpPlan, ParamPlan, Payload, ResponseItem, ResponsePlan, SchemeName, TextForm,
    ValueEncoding, plan_all, scheme_names,
};
use crate::attrs;
use crate::deps;
use crate::docs;
use crate::size::{BOX_THRESHOLD, Sizes};

const MODELS: &str = "crate::models::";

/// The Rust file type for file parts (`model_runtime::FileUpload`, emitted by the
/// serde backend).
const FILE_UPLOAD: &str = "crate::model_runtime::FileUpload";

#[derive(Serialize)]
struct SchemeView {
    field: String,
    method: String,
    kind: &'static str,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct ClientView {
    doc: Vec<String>,
    uses: Vec<String>,
    schemes: Vec<SchemeView>,
    operations: Vec<String>,
    types: Vec<String>,
    /// Some operation streams server-sent events.
    sse: bool,
    /// Some operation streams JSON lines.
    lines: bool,
}

#[derive(Serialize)]
struct OperationView {
    doc: Vec<String>,
    attrs: Vec<String>,
    name: String,
    args: Vec<String>,
    ret: String,
    body: Vec<String>,
}

#[derive(Serialize)]
struct FieldView {
    name: String,
    ty: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct StructView {
    name: String,
    doc: Vec<String>,
    attrs: Vec<String>,
    default: bool,
    fields: Vec<FieldView>,
}

#[derive(Serialize)]
struct VariantView {
    name: String,
    ty: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct EnumView {
    name: String,
    doc: Vec<String>,
    attrs: Vec<String>,
    variants: Vec<VariantView>,
}

/// How a security scheme is applied.
#[derive(Debug, Clone)]
enum Apply {
    Header(String),
    Query(String),
    Cookie(String),
    Bearer,
    Basic,
    /// Configured on the HTTP client; nothing to send.
    Nothing,
}

#[derive(Debug, Clone)]
struct SchemeInfo {
    field: String,
    method: String,
    apply: Apply,
    doc: Vec<String>,
}

/// An input of a method, in signature order.
#[derive(Debug, Clone)]
struct Input {
    name: String,
    /// The type as an argument (borrowed forms for bodies).
    arg_ty: String,
    /// The type as a field of an `Args` struct (owned).
    field_ty: String,
    doc: Vec<String>,
    /// Optional parameters: a field of `Params`.
    in_params: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pres {
    Plain,
    Opt,
    OptOpt,
}

pub(super) fn emit(cx: &EmitCtx, options: &ReqwestOptions, out: &mut Output) -> Result<()> {
    let g = Gen {
        cx,
        ir: cx.ir,
        uses: RefCell::new(BTreeSet::new()),
        sizes: RefCell::new(Sizes::default()),
        schemes: BTreeMap::new(),
    };
    let plans = plan_all(cx.ir, cx.naming());
    let g = Gen {
        schemes: g.collect_schemes(&plans),
        ..g
    };

    let mut operations = Vec::new();
    let mut types = Vec::new();
    for plan in &plans {
        g.op(plan, &mut operations, &mut types)?;
    }

    for o in cx.target.types.values() {
        for i in o.import.to_vec() {
            if !i.starts_with(MODELS) {
                g.uses.borrow_mut().insert(i);
            }
        }
    }
    let info = &cx.ir.info;
    let mut doc = vec![format!("//! Client of {} {}.", info.title, info.version)];
    doc.push("//!".to_owned());
    doc.push(
        "//! Build a [`Client`] with [`Client::builder`], then call one method per operation."
            .to_owned(),
    );
    let schemes: Vec<SchemeView> = g
        .schemes
        .values()
        .map(|s| SchemeView {
            field: s.field.clone(),
            method: s.method.clone(),
            kind: if matches!(s.apply, Apply::Basic) {
                "basic"
            } else {
                "token"
            },
            doc: s.doc.clone(),
        })
        .collect();
    let view = ClientView {
        doc,
        uses: g.uses.borrow().iter().cloned().collect(),
        schemes,
        operations,
        types,
        sse: uses_event_stream(cx.ir),
        lines: uses_json_lines(cx.ir),
    };
    let streams = view.sse || view.lines;
    let client = cx.render("reqwest/client.rs.jinja", &view)?;
    // The signatures use the types of parameters and bodies: the crates the
    // models would have required for them.
    if uses_path(&client, "chrono") {
        out.require_dependency("chrono", deps::CHRONO)?;
    }
    if uses_path(&client, "uuid") {
        out.require_dependency("uuid", deps::UUID)?;
    }
    if uses_path(&client, "indexmap") {
        out.require_dependency("indexmap", deps::INDEXMAP)?;
    }
    if uses_path(&client, "time") {
        out.require_dependency("time", deps::TIME)?;
    }
    out.add("src/client.rs", client)?;
    out.add("src/client/rt.rs", cx.render("reqwest/rt.rs.jinja", &view)?)?;

    let mut features = vec!["http2".to_owned(), options.tls.feature().to_owned()];
    if cx
        .ir
        .features()
        .contains(geirs_core::Feature::MultipartRequestBody)
    {
        features.push("multipart".to_owned());
    }
    if streams {
        features.push("stream".to_owned());
    }
    features.sort();
    let feats = features
        .iter()
        .map(|f| format!("{f:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    out.require_dependency(
        "reqwest",
        format!("{{ version = \"0.12\", default-features = false, features = [{feats}] }}"),
    )?;
    out.require_dependency("bytes", r#""1""#)?;
    if streams {
        out.require_dependency("futures-core", r#""0.3""#)?;
    }
    out.require_dependency("thiserror", r#""2""#)?;
    out.require_dependency("serde_json", r#""1""#)?;
    Ok(())
}

struct Gen<'a> {
    cx: &'a EmitCtx<'a>,
    ir: &'a Ir,
    /// `use` paths of type overrides (not models).
    uses: RefCell<BTreeSet<String>>,
    sizes: RefCell<Sizes>,
    /// Security scheme id -> how it is configured and applied.
    schemes: BTreeMap<String, SchemeInfo>,
}

impl Gen<'_> {
    // -- schemes ----------------------------------------------------------------

    fn collect_schemes(&self, plans: &[OpPlan]) -> BTreeMap<String, SchemeInfo> {
        let names = scheme_names(self.ir, self.cx.naming(), plans);
        let mut out = BTreeMap::new();
        for s in &self.ir.security_schemes {
            let Some(SchemeName { field, method }) = names.get(s.id.as_str()).cloned() else {
                continue;
            };
            let (apply, how) = match &s.kind {
                SecurityKind::ApiKey { wire_name, location } => match location {
                    ApiKeyLocation::Header => (
                        Apply::Header(wire_name.clone()),
                        format!("API key, sent in the `{wire_name}` header."),
                    ),
                    ApiKeyLocation::Query => (
                        Apply::Query(wire_name.clone()),
                        format!("API key, sent in the `{wire_name}` query parameter."),
                    ),
                    ApiKeyLocation::Cookie => (
                        Apply::Cookie(wire_name.clone()),
                        format!("API key, sent in the `{wire_name}` cookie."),
                    ),
                },
                SecurityKind::HttpBearer { .. } => {
                    (Apply::Bearer, "Bearer token (`Authorization` header).".to_owned())
                }
                SecurityKind::HttpBasic => (
                    Apply::Basic,
                    "HTTP basic authentication (user and password).".to_owned(),
                ),
                SecurityKind::OAuth2 { .. } => (
                    Apply::Bearer,
                    "OAuth 2.0 access token, sent as a bearer token. Obtain it yourself.".to_owned(),
                ),
                SecurityKind::OpenIdConnect { .. } => (
                    Apply::Bearer,
                    "OpenID Connect access token, sent as a bearer token. Obtain it yourself."
                        .to_owned(),
                ),
                SecurityKind::MutualTls => (
                    Apply::Nothing,
                    "Mutual TLS: configure the client certificate on the injected `reqwest::Client`."
                        .to_owned(),
                ),
            };
            if matches!(apply, Apply::Nothing) {
                out.insert(
                    s.id.to_string(),
                    SchemeInfo {
                        field,
                        method,
                        apply,
                        doc: Vec::new(),
                    },
                );
                continue;
            }
            let doc = docs::comment("///", &s.doc, &[how]);
            out.insert(
                s.id.to_string(),
                SchemeInfo {
                    field,
                    method,
                    apply,
                    doc,
                },
            );
        }
        out
    }

    // -- types and snippets -----------------------------------------------------

    /// Writes `code` with models qualified (`Vec<Foo>` ->
    /// `Vec<crate::models::Foo>`) and records `imports` as `use` lines.
    fn qualify(&self, code: &Code, imports: &[String]) -> String {
        self.uses.borrow_mut().extend(imports.iter().cloned());
        code.render(&|_, name| format!("{MODELS}{name}"))
    }

    fn ty(&self, ty: &TypeRef) -> String {
        let e = self.cx.type_expr(ty);
        self.qualify(&e.code, &e.imports)
    }

    fn param_ty(&self, p: &Param) -> String {
        let e = self.cx.param_type_expr(p);
        self.qualify(&e.code, &e.imports)
    }

    /// A snippet's code; fallible ones get `.map_err(<mapper>)?`.
    fn snip(&self, s: &Snippet, mapper: &str) -> String {
        let code = self.qualify(&s.code, &s.imports);
        if s.fallible {
            format!("{code}.map_err({mapper})?")
        } else {
            code
        }
    }

    fn build(&self, s: &Snippet) -> String {
        self.snip(s, "rt::build_err")
    }

    /// `var` (of type `ty`) as text in `form`.
    fn text_of(&self, ty: &TypeRef, form: TextForm, var: &str) -> String {
        match form {
            TextForm::Text => self.build(&self.cx.codec().encode_text(self.cx, ty, var)),
            TextForm::Json => format!(
                "rt::json_string({})?",
                self.build(&self.cx.codec().encode_json(self.cx, ty, var))
            ),
        }
    }

    fn lit(&self, s: &str) -> String {
        self.cx.naming().string_literal(s)
    }

    fn refs_deprecated<'t>(&self, tys: impl IntoIterator<Item = &'t TypeRef>) -> bool {
        let mut found = false;
        for t in tys {
            walk_type_ref(t, &mut |r, _| {
                if let TypeRef::Named { id } = r
                    && self.ir.types.get(id).is_some_and(|d| d.deprecated)
                {
                    found = true;
                }
            });
        }
        found
    }

    fn boxed(&self, ty: &TypeRef, code: String) -> (String, bool) {
        let big = self.sizes.borrow_mut().of_ref(self.ir, ty) >= BOX_THRESHOLD;
        if big {
            (format!("Box<{code}>"), true)
        } else {
            (code, false)
        }
    }

    // -- one operation ------------------------------------------------------------

    fn op(
        &self,
        plan: &OpPlan,
        operations: &mut Vec<String>,
        types: &mut Vec<String>,
    ) -> Result<()> {
        for m in &plan.methods {
            let accept = accept_header(plan.op);
            operations.push(self.method(plan, m, &m.name, &plan.response, accept, false)?);
            if let Some(name) = &m.args_type {
                let fields = self
                    .inputs(plan, m)
                    .into_iter()
                    .map(|i| FieldView {
                        name: i.name,
                        ty: i.field_ty,
                        doc: i.doc,
                    })
                    .collect();
                types.push(self.render_struct(
                    name,
                    format!("Arguments of [`Client::{}`].", m.name),
                    fields,
                    false,
                    self.op_refs_deprecated(plan.op),
                )?);
            }
        }
        if let Some(variant) = &plan.stream {
            for (m, name) in plan.methods.iter().zip(&variant.names) {
                operations.push(self.method(
                    plan,
                    m,
                    name,
                    &variant.response,
                    Some(variant.accept.clone()),
                    true,
                )?);
            }
        }
        if let Some(name) = &plan.params_type {
            let fields = self
                .inputs(plan, &plan.methods[0])
                .into_iter()
                .filter(|i| i.in_params)
                .map(|i| FieldView {
                    name: i.name,
                    ty: i.field_ty,
                    doc: i.doc,
                })
                .collect();
            types.push(self.render_struct(
                name,
                format!("Optional parameters of `{}`.", plan.op.id),
                fields,
                true,
                self.op_refs_deprecated(plan.op),
            )?);
        }
        if let Some(name) = &plan.response.response_enum {
            types.push(self.render_enum(
                name,
                format!("The successful responses of `{}`.", plan.op.id),
                &plan.response.success,
            )?);
        }
        if let Some(name) = &plan.response.error_enum {
            types.push(self.render_enum(
                name,
                format!("The documented error responses of `{}`.", plan.op.id),
                &plan.response.errors,
            )?);
        }
        Ok(())
    }

    fn op_refs_deprecated(&self, op: &Operation) -> bool {
        attrs::operation_uses_deprecated(self.ir, op)
    }

    fn render_struct(
        &self,
        name: &str,
        summary: String,
        fields: Vec<FieldView>,
        default: bool,
        allow_deprecated: bool,
    ) -> Result<String> {
        let view = StructView {
            name: name.to_owned(),
            doc: vec![format!("/// {summary}")],
            attrs: allow_deprecated
                .then(|| attrs::ALLOW_DEPRECATED.to_owned())
                .into_iter()
                .collect(),
            default,
            fields,
        };
        self.cx.render("reqwest/params.rs.jinja", &view)
    }

    fn payload_ty(&self, p: &Payload) -> String {
        match p {
            Payload::None => "()".to_owned(),
            Payload::Json { ty, nullable } => {
                if *nullable {
                    self.ty(&TypeRef::nullable((*ty).clone()))
                } else {
                    self.ty(ty)
                }
            }
            Payload::Text => "String".to_owned(),
            Payload::Bytes => "bytes::Bytes".to_owned(),
            Payload::Stream(s) => self.stream_ty(s),
        }
    }

    /// `EventStream<T>` / `JsonLines<T>`.
    fn stream_ty(&self, s: &StreamPayload) -> String {
        let item = s
            .item_type()
            .map_or_else(|| "String".to_owned(), |t| self.ty(&t));
        match s.kind {
            StreamKind::Sse => format!("EventStream<{item}>"),
            StreamKind::Lines => format!("JsonLines<{item}>"),
        }
    }

    /// The expression that turns the open response `__resp` into the stream.
    fn stream_expr(&self, s: &StreamPayload) -> String {
        let decode = match s.item_type() {
            None => "rt::utf8".to_owned(),
            Some(t) => {
                let snippet = self.cx.codec().decode_json(self.cx, &t, "__data");
                let code = self.qualify(&snippet.code, &snippet.imports);
                let result = if snippet.fallible {
                    format!("{code}.map_err(rt::decode_err)")
                } else {
                    format!("Ok({code})")
                };
                format!("|__data| {result}")
            }
        };
        match s.kind {
            StreamKind::Sse => {
                let events = if s.by_event() {
                    let rows: Vec<String> = event_decl_table(&s.events)
                        .iter()
                        .map(|(wire, word)| {
                            let kind = match *word {
                                "json" => "Json",
                                "text" => "Text",
                                _ => "Empty",
                            };
                            format!("({}, rt::EventData::{kind})", self.lit(wire))
                        })
                        .collect();
                    format!("Some(&[{}])", rows.join(", "))
                } else {
                    "None".to_owned()
                };
                format!("EventStream::new(__resp, {decode}, {events})")
            }
            StreamKind::Lines => format!("JsonLines::new(__resp, {decode})"),
        }
    }

    /// The payload type inside an enum variant (boxed when large) and
    /// whether it is boxed.
    fn variant_payload(&self, p: &Payload) -> Option<(String, bool)> {
        match p {
            Payload::None => None,
            Payload::Json { ty, nullable } => {
                let full = if *nullable {
                    TypeRef::nullable((*ty).clone())
                } else {
                    (*ty).clone()
                };
                let code = self.ty(&full);
                Some(self.boxed(&full, code))
            }
            other => Some((self.payload_ty(other), false)),
        }
    }

    fn render_enum(&self, name: &str, summary: String, items: &[ResponseItem]) -> Result<String> {
        let mut allow = false;
        let variants = items
            .iter()
            .map(|r| {
                if let Payload::Json { ty, .. } = &r.payload {
                    allow |= self.refs_deprecated([ty]);
                }
                VariantView {
                    name: r.variant.clone(),
                    ty: self
                        .variant_payload(&r.payload)
                        .map_or_else(String::new, |(t, _)| t),
                    doc: vec![format!("/// {}", status_text(r.status))],
                }
            })
            .collect();
        let view = EnumView {
            name: name.to_owned(),
            doc: vec![format!("/// {summary}")],
            attrs: allow
                .then(|| attrs::ALLOW_DEPRECATED.to_owned())
                .into_iter()
                .collect(),
            variants,
        };
        self.cx.render("reqwest/enum.rs.jinja", &view)
    }

    // -- inputs -------------------------------------------------------------------

    fn presence_of(required: bool, nullable: bool) -> Pres {
        match (required, nullable) {
            (true, false) => Pres::Plain,
            (true, true) | (false, false) => Pres::Opt,
            (false, true) => Pres::OptOpt,
        }
    }

    /// The type of one multipart/form part as an argument or field.
    fn part_ty(&self, part: &FormPart) -> String {
        let item = geirs_plugin::client::part_item(part);
        let item = if matches!(item, TypeRef::Primitive(Primitive::Binary)) {
            FILE_UPLOAD.to_owned()
        } else {
            self.ty(item)
        };
        let base = if matches!(part.ty, TypeRef::Array { .. }) {
            format!("Vec<{item}>")
        } else {
            item
        };
        if part.presence.is_required() && !part.nullable {
            base
        } else {
            format!("Option<{base}>")
        }
    }

    fn parts_of<'m>(m: &'m MethodPlan<'m>) -> Option<&'m [FormPart]> {
        match m.content.map(|c| &c.kind) {
            Some(BodyKind::Multipart { id: None, parts }) => Some(parts),
            Some(BodyKind::FormUrlEncoded {
                id: None,
                parts: fields,
            }) => Some(fields),
            _ => None,
        }
    }

    /// Every input of a method, in signature order.
    fn inputs(&self, plan: &OpPlan, m: &MethodPlan) -> Vec<Input> {
        let mut out = Vec::new();
        for pp in &plan.params {
            let p = pp.param;
            let base = self.param_ty(p);
            let optional_value = !p.presence.is_required() || p.nullable;
            let ty = if optional_value {
                format!("Option<{base}>")
            } else {
                base
            };
            let mut extra = Vec::new();
            if let Some(c) = docs::constraints_line(&p.constraints) {
                extra.push(c);
            }
            if let Some(d) = &p.default {
                extra.push(format!(
                    "Default (applied by the server): {}.",
                    docs::code(&d.to_string())
                ));
            }
            if p.deprecated {
                extra.push("Deprecated in the API description.".to_owned());
            }
            out.push(Input {
                name: pp.name.clone(),
                arg_ty: ty.clone(),
                field_ty: ty,
                doc: docs::comment("    ///", &p.doc, &extra)
                    .into_iter()
                    .map(|l| l.trim_start().to_owned())
                    .collect(),
                in_params: !pp.required,
            });
        }
        // Required parameters first (signature order), optional ones last.
        out.sort_by_key(|i| i.in_params);
        if let Some(c) = m.content {
            match &c.kind {
                BodyKind::Json { ty, nullable } => {
                    let full = if *nullable {
                        TypeRef::nullable(ty.clone())
                    } else {
                        ty.clone()
                    };
                    let t = self.ty(&full);
                    out.push(self.body_input("body", &t, &format!("&{t}"), plan));
                }
                BodyKind::Text => {
                    out.push(self.body_input("body", "String", "&str", plan));
                }
                BodyKind::Binary => {
                    out.push(self.body_input("body", "bytes::Bytes", "bytes::Bytes", plan));
                }
                BodyKind::Multipart { id: Some(id), .. }
                | BodyKind::FormUrlEncoded { id: Some(id), .. } => {
                    let t = self.ty(&TypeRef::Named { id: id.clone() });
                    out.push(self.body_input("form", &t, &format!("&{t}"), plan));
                }
                BodyKind::Multipart { id: None, .. }
                | BodyKind::FormUrlEncoded { id: None, .. } => {
                    if let Some(parts) = Self::parts_of(m) {
                        for (part, arg) in parts.iter().zip(&m.part_args) {
                            let t = self.part_ty(part);
                            out.push(Input {
                                name: arg.name.clone(),
                                arg_ty: t.clone(),
                                field_ty: t,
                                doc: docs::comment("///", &part.doc, &[]).into_iter().collect(),
                                in_params: false,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    fn body_input(&self, name: &str, owned: &str, borrowed: &str, plan: &OpPlan) -> Input {
        let required = plan
            .op
            .body
            .as_ref()
            .is_some_and(|b| b.presence.is_required());
        let (arg_ty, field_ty) = if required {
            (borrowed.to_owned(), owned.to_owned())
        } else {
            (format!("Option<{borrowed}>"), format!("Option<{owned}>"))
        };
        Input {
            name: name.to_owned(),
            arg_ty,
            field_ty,
            doc: vec!["/// The request body.".to_owned()],
            in_params: false,
        }
    }

    // -- one method ---------------------------------------------------------------

    fn method(
        &self,
        plan: &OpPlan,
        m: &MethodPlan,
        name: &str,
        resp: &ResponsePlan,
        accept: Option<String>,
        stream_variant: bool,
    ) -> Result<String> {
        let op = plan.op;
        let inputs = self.inputs(plan, m);
        let struct_mode = m.args_type.is_some();
        let mut args = Vec::new();
        let mut lines: Vec<String> = Vec::new();

        // Signature and destructuring.
        if let Some(name) = &m.args_type {
            args.push(format!("args: {name}"));
            let names: Vec<&str> = inputs.iter().map(|i| i.name.as_str()).collect();
            lines.push(format!("let {name} {{ {} }} = args;", names.join(", ")));
        } else {
            let mut opt_names = Vec::new();
            for i in &inputs {
                if i.in_params {
                    opt_names.push(i.name.clone());
                } else {
                    args.push(format!("{}: {}", i.name, i.arg_ty));
                }
            }
            if let Some(p) = &plan.params_type
                && !opt_names.is_empty()
            {
                args.push(format!("params: {p}"));
                lines.push(format!("let {p} {{ {} }} = params;", opt_names.join(", ")));
            }
        }

        // Request pieces.
        let mut mid: Vec<String> = Vec::new();
        if let Some(accept) = accept {
            mid.push(format!("__hdrs.add(\"Accept\", {})?;", self.lit(&accept)));
        }
        mid.extend(self.auth_lines(op)?);
        mid.extend(self.path_lines(plan)?);
        for pp in &plan.params {
            if pp.param.location != ParamLocation::Path {
                mid.extend(self.param_lines(pp));
            }
        }
        let text = mid.join("\n");
        if text.contains("__cookies") {
            mid.push("if !__cookies.is_empty() {".to_owned());
            mid.push("__hdrs.add(\"Cookie\", &__cookies.join(\"; \"))?;".to_owned());
            mid.push("}".to_owned());
        }
        let text = mid.join("\n");
        let query_used = text.contains("__query");
        let cookies_used = text.contains("__cookies");
        let hdrs_used = text.contains("__hdrs");

        lines.push("let mut __path = String::new();".to_owned());
        if query_used {
            lines.push("let mut __query = rt::Query::default();".to_owned());
        }
        if cookies_used {
            lines.push("let mut __cookies: Vec<String> = Vec::new();".to_owned());
        }
        if hdrs_used {
            lines.push("let mut __hdrs = rt::Headers::default();".to_owned());
        }
        lines.extend(mid);

        let body_lines = self.body_lines(m, plan, struct_mode)?;
        let req_mut = hdrs_used || !body_lines.is_empty();
        let query_arg = if query_used {
            "&__query"
        } else {
            "&rt::Query::default()"
        };
        lines.push(format!(
            "let {}__req = self.request(reqwest::Method::{}, &__path, {query_arg});",
            if req_mut { "mut " } else { "" },
            op.method.as_http()
        ));
        if hdrs_used {
            lines.push("__req = __req.headers(__hdrs.into_map());".to_owned());
        }
        lines.extend(body_lines);
        lines.extend(self.response_lines(resp));

        // Return type.
        let r = resp;
        let inner = match r.success.len() {
            0 => "()".to_owned(),
            1 => self.payload_ty(&r.success[0].payload),
            _ => r.response_enum.clone().unwrap_or_default(),
        };
        let ok = if r.headers {
            format!("Response<{inner}>")
        } else {
            inner
        };
        let ret = match &r.error_enum {
            Some(e) => format!("ApiResult<{ok}, {e}>"),
            None => format!("ApiResult<{ok}>"),
        };

        // Docs and attributes.
        let mut extra = vec![format!("`{} {}`", op.method.as_http(), op.path.template)];
        if let Some(c) = m.content
            && plan.methods.len() > 1
        {
            extra.push(format!("Sends the body as `{}`.", c.content_type));
        }
        if stream_variant {
            extra.push(self.stream_doc(op, resp));
        }
        let mut attrs_v = Vec::new();
        attrs_v.extend(attrs::operation_deprecated(op));
        if attrs::operation_uses_deprecated(self.ir, op) {
            attrs_v.push(attrs::ALLOW_DEPRECATED.to_owned());
        }
        let view = OperationView {
            doc: docs::comment("///", &op.doc, &extra),
            attrs: attrs_v,
            name: name.to_owned(),
            args,
            ret,
            body: lines,
        };
        self.cx.render("reqwest/operation.rs.jinja", &view)
    }

    // -- authentication -----------------------------------------------------------

    /// The doc paragraph of a `<op> stream` method: what it returns and
    /// which declared response headers can be read from the handle.
    fn stream_doc(&self, op: &Operation, resp: &ResponsePlan) -> String {
        let what = match resp.success.first().map(|i| &i.payload) {
            Some(Payload::Stream(s)) => match s.kind {
                StreamKind::Sse => "Server-Sent Events",
                StreamKind::Lines => "JSON lines",
            },
            _ => "a stream",
        };
        let mut text = format!(
            "Streams the response as {what} (`{}`) instead of returning it as JSON; the stream exposes the status and the response headers.",
            accept_header_of(op, Alternative::Stream).unwrap_or_default()
        );
        let mut declared: Vec<String> = op
            .responses
            .iter()
            .filter(|r| r.status.is_success())
            .flat_map(|r| r.headers.iter().map(|h| format!("`{}`", h.wire_name)))
            .collect();
        declared.dedup();
        if !declared.is_empty() {
            text.push_str(&format!(" Declared headers: {}.", declared.join(", ")));
        }
        text
    }

    fn auth_lines(&self, op: &Operation) -> Result<Vec<String>> {
        if op.security.is_empty() {
            return Ok(Vec::new());
        }
        let mut anonymous = false;
        let mut chain: Vec<(Vec<String>, Vec<String>)> = Vec::new(); // (conditions, apply lines)
        let mut alternatives = Vec::new();
        let mut unconditional: Option<Vec<String>> = None;
        for req in &op.security {
            if req.schemes.is_empty() {
                anonymous = true;
                continue;
            }
            let mut conds = Vec::new();
            let mut pats = Vec::new();
            let mut apply = Vec::new();
            let mut names = Vec::new();
            for (i, su) in req.schemes.iter().enumerate() {
                let Some(info) = self.schemes.get(su.scheme.as_str()) else {
                    continue;
                };
                names.push(format!("`{}`", su.scheme));
                let var = format!("__c{i}");
                if matches!(info.apply, Apply::Nothing) {
                    continue;
                }
                conds.push(format!("&__creds.{}", info.field));
                pats.push(format!("Some({var})"));
                apply.extend(self.apply_scheme(&info.apply, &var));
            }
            alternatives.push(names.join(" and "));
            if conds.is_empty() {
                // Only schemes configured elsewhere: always satisfiable.
                if unconditional.is_none() {
                    unconditional = Some(apply);
                }
                continue;
            }
            let pattern = if pats.len() == 1 {
                pats.remove(0)
            } else {
                format!("({})", pats.join(", "))
            };
            let scrutinee = if conds.len() == 1 {
                conds.remove(0)
            } else {
                format!("({})", conds.join(", "))
            };
            chain.push((vec![pattern, scrutinee], apply));
        }
        let mut lines = vec!["let __creds = &self.credentials;".to_owned()];
        let mut first = true;
        for (cond, apply) in &chain {
            lines.push(format!(
                "{}if let {} = {} {{",
                if first { "" } else { "} else " },
                cond[0],
                cond[1]
            ));
            lines.extend(apply.iter().cloned());
            first = false;
        }
        if let Some(apply) = unconditional {
            if first {
                // No conditions at all: `__creds` is unused.
                lines.clear();
                lines.extend(apply);
                return Ok(lines);
            }
            lines.push("} else {".to_owned());
            lines.extend(apply);
            lines.push("}".to_owned());
        } else if anonymous {
            if first {
                return Ok(Vec::new());
            }
            lines.push("}".to_owned());
        } else {
            if first {
                return Ok(Vec::new());
            }
            lines.push("} else {".to_owned());
            lines.push("return Err(Error::MissingCredentials {".to_owned());
            lines.push(format!("operation: {},", self.lit(op.id.as_str())));
            lines.push(format!(
                "alternatives: {},",
                self.lit(&alternatives.join(" or "))
            ));
            lines.push("});".to_owned());
            lines.push("}".to_owned());
        }
        Ok(lines)
    }

    fn apply_scheme(&self, apply: &Apply, var: &str) -> Vec<String> {
        match apply {
            Apply::Header(name) => vec![format!("__hdrs.add({}, {var})?;", self.lit(name))],
            Apply::Query(name) => vec![format!("__query.pair({}, {var}, false);", self.lit(name))],
            Apply::Cookie(name) => vec![format!(
                "__cookies.push(rt::cookie({}, {var}));",
                self.lit(name)
            )],
            Apply::Bearer => vec![format!(
                "__hdrs.add(\"Authorization\", &format!(\"Bearer {{{var}}}\"))?;"
            )],
            Apply::Basic => vec![format!(
                "__hdrs.add(\"Authorization\", &rt::basic(&{var}.0, &{var}.1))?;"
            )],
            Apply::Nothing => Vec::new(),
        }
    }

    // -- parameters ---------------------------------------------------------------

    fn path_lines(&self, plan: &OpPlan) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        for seg in &plan.op.path.segments {
            match seg {
                geirs_core::PathSegment::Literal { value } => {
                    let mut chars = value.chars();
                    lines.push(match (chars.next(), chars.next()) {
                        (Some(c), None) => format!("__path.push({c:?});"),
                        _ => format!("__path.push_str({});", self.lit(value)),
                    });
                }
                geirs_core::PathSegment::Param { wire_name } => {
                    if let Some(pp) = plan
                        .params
                        .iter()
                        .find(|p| is_path_param(p.param, wire_name))
                    {
                        lines.extend(self.param_lines(pp));
                    }
                }
            }
        }
        Ok(lines)
    }

    fn style(style: ParamStyle) -> &'static str {
        match style {
            ParamStyle::Simple => "rt::Style::Simple",
            ParamStyle::Label => "rt::Style::Label",
            ParamStyle::Matrix => "rt::Style::Matrix",
            ParamStyle::Form => "rt::Style::Form",
            ParamStyle::SpaceDelimited => "rt::Style::SpaceDelimited",
            ParamStyle::PipeDelimited => "rt::Style::PipeDelimited",
            ParamStyle::DeepObject => "rt::Style::DeepObject",
        }
    }

    fn param_lines(&self, pp: &ParamPlan) -> Vec<String> {
        let p = pp.param;
        let name = self.lit(&p.wire_name);
        let enc = &pp.encoding;
        let style = enc.args.style.map_or("", Self::style);
        let explode = enc.args.explode.unwrap_or_default();
        let reserved = enc.args.allow_reserved.unwrap_or_default();
        let optional = !p.presence.is_required() || p.nullable;
        let mut lines = Vec::new();
        // Values are consumed: codec snippets take an expression of the type
        // itself, not a reference.
        if optional {
            lines.push(format!("if let Some(__v) = {} {{", pp.name));
        } else {
            lines.push(format!("let __v = {};", pp.name));
        }
        match enc.value {
            ValueEncoding::Text(form) => {
                lines.push(format!("let __t = {};", self.text_of(&p.ty, form, "__v")));
                lines.push(match enc.location {
                    ParamLocation::Path => {
                        format!("rt::path_scalar(&mut __path, {style}, {name}, &__t);")
                    }
                    ParamLocation::Query => format!("__query.pair({name}, &__t, {reserved});"),
                    ParamLocation::Header => format!("__hdrs.add({name}, &__t)?;"),
                    ParamLocation::Cookie => {
                        format!("__cookies.push(rt::cookie({name}, &__t));")
                    }
                });
            }
            ValueEncoding::Items {
                item,
                skip_null,
                form,
                ..
            } => {
                lines.push("let mut __items: Vec<String> = Vec::new();".to_owned());
                lines.push("for __i in __v {".to_owned());
                if skip_null {
                    lines.push("let Some(__i) = __i else { continue };".to_owned());
                }
                lines.push(format!(
                    "__items.push({});",
                    self.text_of(item, form, "__i")
                ));
                lines.push("}".to_owned());
                lines.push(match enc.location {
                    ParamLocation::Path => format!(
                        "rt::path_array(&mut __path, {style}, {name}, &__items, {explode});"
                    ),
                    ParamLocation::Query => format!(
                        "rt::query_array(&mut __query, {name}, &__items, {style}, {explode}, {reserved});"
                    ),
                    ParamLocation::Header => {
                        format!("__hdrs.add({name}, &rt::simple_array(&__items))?;")
                    }
                    ParamLocation::Cookie => {
                        format!("rt::cookie_array(&mut __cookies, {name}, &__items, {explode});")
                    }
                });
            }
            ValueEncoding::Pairs => {
                let json = self.build(&self.cx.codec().encode_json(self.cx, &p.ty, "__v"));
                lines.push(format!("let __pairs = rt::object_pairs(&{json})?;"));
                lines.push(match enc.location {
                    ParamLocation::Path => format!(
                        "rt::path_object(&mut __path, {style}, {name}, &__pairs, {explode});"
                    ),
                    ParamLocation::Query => format!(
                        "rt::query_object(&mut __query, {name}, &__pairs, {style}, {explode}, {reserved});"
                    ),
                    ParamLocation::Header => {
                        format!("__hdrs.add({name}, &rt::simple_object(&__pairs, {explode}))?;")
                    }
                    ParamLocation::Cookie => {
                        format!("rt::cookie_object(&mut __cookies, {name}, &__pairs, {explode});")
                    }
                });
            }
        }
        if optional {
            lines.push("}".to_owned());
        }
        lines
    }

    // -- request body -------------------------------------------------------------

    fn body_lines(&self, m: &MethodPlan, plan: &OpPlan, owned: bool) -> Result<Vec<String>> {
        let Some(content) = m.content else {
            return Ok(Vec::new());
        };
        let required = plan
            .op
            .body
            .as_ref()
            .is_some_and(|b| b.presence.is_required());
        let ct = &content.content_type;
        let ct = ct.trim();
        let mut inner: Vec<String> = Vec::new();
        let var = if matches!(
            content.kind,
            BodyKind::Multipart { id: Some(_), .. } | BodyKind::FormUrlEncoded { id: Some(_), .. }
        ) {
            "form"
        } else {
            "body"
        };
        match &content.kind {
            BodyKind::Json { ty, nullable } => {
                let full = if *nullable {
                    TypeRef::nullable(ty.clone())
                } else {
                    ty.clone()
                };
                if let Some(v) = self.cx.codec().validate(self.cx, &full, "body") {
                    inner.push(format!("{};", self.build(&v)));
                }
                let mut enc = self.build(&self.cx.codec().encode_json(self.cx, &full, "body"));
                if !owned && enc.contains("timefmt::Ser(") {
                    // The `time` codec needs the value itself, not a reference.
                    enc = self.build(&self.cx.codec().encode_json(self.cx, &full, "*body"));
                }
                let media = if ct.contains('*') {
                    self.cx.codec().json_media_type()
                } else {
                    ct
                };
                inner.push(format!("let __body = {enc};"));
                inner.push(format!(
                    "__req = __req.header(reqwest::header::CONTENT_TYPE, {}).body(__body);",
                    self.lit(media)
                ));
            }
            BodyKind::Text => {
                let media = if ct.contains('*') { "text/plain" } else { ct };
                let value = if owned { "body" } else { "body.to_owned()" };
                inner.push(format!(
                    "__req = __req.header(reqwest::header::CONTENT_TYPE, {}).body({value});",
                    self.lit(media)
                ));
            }
            BodyKind::Binary => {
                let media = if ct.contains('*') {
                    "application/octet-stream"
                } else {
                    ct
                };
                inner.push(format!(
                    "__req = __req.header(reqwest::header::CONTENT_TYPE, {}).body(body);",
                    self.lit(media)
                ));
            }
            BodyKind::Multipart { id, parts } => {
                inner.push("let mut __form = reqwest::multipart::Form::new();".to_owned());
                inner.extend(self.form_parts(m, parts, id.as_ref(), true));
                inner.push("__req = __req.multipart(__form);".to_owned());
            }
            BodyKind::FormUrlEncoded { id, parts: fields } => {
                inner.push("let mut __pairs: Vec<(String, String)> = Vec::new();".to_owned());
                inner.extend(self.form_parts(m, fields, id.as_ref(), false));
                inner.push("__req = __req.form(&__pairs);".to_owned());
            }
        }
        let inline_form = matches!(
            content.kind,
            BodyKind::Multipart { id: None, .. } | BodyKind::FormUrlEncoded { id: None, .. }
        );
        if required || inline_form {
            return Ok(inner);
        }
        let mut lines = vec![format!("if let Some({var}) = {var} {{")];
        lines.extend(inner);
        lines.push("}".to_owned());
        Ok(lines)
    }

    /// The statements adding every part to `__form` (multipart) or `__pairs`
    /// (urlencoded).
    fn form_parts(
        &self,
        m: &MethodPlan,
        parts: &[FormPart],
        schema: Option<&geirs_core::TypeId>,
        multipart: bool,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let (expr, presence) = match schema {
                Some(id) => (
                    self.build(&self.cx.codec().form_field(self.cx, id, part, "form")),
                    // The model's own field decides how the value is wrapped.
                    match self.ir.types.get(id).map(|d| &d.kind) {
                        Some(TypeKind::Struct(s)) => s
                            .fields
                            .iter()
                            .find(|f| f.wire_name == part.wire_name)
                            .map(|f| {
                                Self::presence_of(f.presence == Presence::Required, f.nullable)
                            }),
                        _ => None,
                    }
                    .unwrap_or_else(|| {
                        Self::presence_of(part.presence.is_required(), part.nullable)
                    }),
                ),
                None => {
                    let name = m.part_args.get(i).map_or("", |a| a.name.as_str());
                    (
                        format!("&{name}"),
                        if part.presence.is_required() && !part.nullable {
                            Pres::Plain
                        } else {
                            Pres::Opt
                        },
                    )
                }
            };
            let wire = self.lit(&part.wire_name);
            let mut body = Vec::new();
            let is_array = matches!(part.ty, TypeRef::Array { .. });
            let item_var = if is_array {
                body.push("for __item in __v.iter() {".to_owned());
                "__item"
            } else {
                body.push("let __item = __v;".to_owned());
                "__item"
            };
            let snippet = self.cx.codec().form_part(self.cx, part, item_var);
            let value = self.build(&snippet.value);
            if multipart {
                match snippet.kind {
                    PartKind::File => {
                        body.push(format!(
                            "let mut __part = reqwest::multipart::Part::bytes({value}.data.clone());"
                        ));
                        body.push(format!(
                            "if let Some(__name) = &{value}.file_name {{ __part = __part.file_name(__name.clone()); }}"
                        ));
                        let default = snippet
                            .content_type
                            .as_deref()
                            .unwrap_or("application/octet-stream");
                        body.push(format!(
                            "let __ct = {value}.content_type.as_deref().unwrap_or({});",
                            self.lit(default)
                        ));
                        body.push(
                            "__part = __part.mime_str(__ct).map_err(rt::build_err)?;".to_owned(),
                        );
                    }
                    PartKind::Text => {
                        body.push(format!("let __text = {value};"));
                        body.push(
                            "let mut __part = reqwest::multipart::Part::text(__text);".to_owned(),
                        );
                        if let Some(ct) = &snippet.content_type {
                            body.push(format!(
                                "__part = __part.mime_str({}).map_err(rt::build_err)?;",
                                self.lit(ct)
                            ));
                        }
                    }
                    PartKind::Json => {
                        let ct = snippet
                            .content_type
                            .as_deref()
                            .unwrap_or_else(|| self.cx.codec().json_media_type());
                        body.push(format!("let __bytes = {value};"));
                        body.push(format!(
                            "let __part = reqwest::multipart::Part::bytes(__bytes).mime_str({}).map_err(rt::build_err)?;",
                            self.lit(ct)
                        ));
                    }
                }
                body.push(format!("__form = __form.part({wire}, __part);"));
            } else {
                let text = match snippet.kind {
                    PartKind::File => {
                        format!("String::from_utf8_lossy(&{value}.data).into_owned()")
                    }
                    PartKind::Text => value,
                    PartKind::Json => format!("rt::json_string({value})?"),
                };
                body.push(format!("__pairs.push(({wire}.to_owned(), {text}));"));
            }
            if is_array {
                body.push("}".to_owned());
            }
            match presence {
                Pres::Plain => {
                    lines.push("{".to_owned());
                    lines.push(format!("let __v = {expr};"));
                }
                Pres::Opt => lines.push(format!("if let Some(__v) = {expr} {{")),
                Pres::OptOpt => lines.push(format!("if let Some(Some(__v)) = {expr} {{")),
            }
            lines.extend(body);
            lines.push("}".to_owned());
        }
        lines
    }

    // -- responses ----------------------------------------------------------------

    fn payload_expr(&self, p: &Payload) -> Option<String> {
        match p {
            Payload::None => None,
            Payload::Json { ty, nullable } => {
                let full = if *nullable {
                    TypeRef::nullable((*ty).clone())
                } else {
                    (*ty).clone()
                };
                let s = self.cx.codec().decode_json(self.cx, &full, "__bytes");
                Some(self.snip(&s, "rt::decode_err"))
            }
            Payload::Text => {
                Some("String::from_utf8(__bytes.to_vec()).map_err(rt::decode_err)?".to_owned())
            }
            Payload::Bytes | Payload::Stream(_) => Some("__bytes".to_owned()),
        }
    }

    fn condition(status: geirs_core::StatusCode) -> String {
        match StatusTest::of(status) {
            StatusTest::Exact(code) => format!("__code == {code}"),
            StatusTest::Range { lo, hi } => format!("({lo}..={hi}).contains(&__code)"),
            StatusTest::Outside2xx => "!(200..=299).contains(&__code)".to_owned(),
        }
    }

    fn response_lines(&self, r: &ResponsePlan) -> Vec<String> {
        let stream = r.success.iter().find_map(|i| match &i.payload {
            Payload::Stream(s) => Some((i.status, s)),
            _ => None,
        });
        let mut lines = Vec::new();
        if let Some((status, s)) = &stream {
            // The status is checked before the body: errors are read in
            // full, a success is handed back as the open stream.
            lines.push("let __resp = rt::open(__req, &self.options).await?;".to_owned());
            lines.push("let __status = __resp.status();".to_owned());
            lines.push("let __code = __status.as_u16();".to_owned());
            lines.push(format!("if {} {{", Self::condition(*status)));
            lines.push(format!("return Ok({});", self.stream_expr(s)));
            lines.push("}".to_owned());
            lines.push("let __rheaders = __resp.headers().clone();".to_owned());
            lines.push("let __bytes = __resp.bytes().await?;".to_owned());
        } else {
            lines.push(
                "let (__status, __rheaders, __bytes) = rt::send(__req, &self.options).await?;"
                    .to_owned(),
            );
            lines.push("let __code = __status.as_u16();".to_owned());
        }
        let mut ordered: Vec<(&ResponseItem, bool)> = r
            .success
            .iter()
            .filter(|_| stream.is_none())
            .map(|i| (i, true))
            .chain(r.errors.iter().map(|i| (i, false)))
            .collect();
        ordered.sort_by_key(|(i, _)| status_rank(i.status));

        let mut first = true;
        let mut open = |lines: &mut Vec<String>, cond: &str| {
            lines.push(format!(
                "{}if {cond} {{",
                if first { "" } else { "} else " }
            ));
            first = false;
        };
        let many = r.success.len() > 1;
        for (item, success) in ordered {
            open(&mut lines, &Self::condition(item.status));
            let value = self.payload_expr(&item.payload);
            if let Some(v) = &value {
                lines.push(format!("let __value = {v};"));
            }
            if success {
                let inner = if many {
                    let name = r.response_enum.as_deref().unwrap_or_default();
                    self.variant_ctor(name, item, value.is_some())
                } else if value.is_some() {
                    "__value".to_owned()
                } else {
                    "()".to_owned()
                };
                if r.headers {
                    lines.push(format!(
                        "Ok(Response {{ status: __status, headers: __rheaders, body: {inner} }})"
                    ));
                } else {
                    lines.push(format!("Ok({inner})"));
                }
            } else {
                let name = r.error_enum.as_deref().unwrap_or_default();
                let body = self.variant_ctor(name, item, value.is_some());
                lines.push(format!(
                    "Err(Error::Api(Box::new(ApiError {{ status: __status, headers: __rheaders, body: {body} }})))"
                ));
            }
        }
        if r.success.is_empty() && stream.is_none() {
            open(&mut lines, "(200..=299).contains(&__code)");
            if r.headers {
                lines.push(
                    "Ok(Response { status: __status, headers: __rheaders, body: () })".to_owned(),
                );
            } else {
                lines.push("Ok(())".to_owned());
            }
        }
        let unexpected = "Err(Error::UnexpectedStatus(Box::new(UnexpectedStatus { status: __status, headers: __rheaders, body: __bytes })))";
        if first {
            lines.push(unexpected.to_owned());
        } else {
            lines.push("} else {".to_owned());
            lines.push(unexpected.to_owned());
            lines.push("}".to_owned());
        }
        lines
    }

    fn variant_ctor(&self, enum_name: &str, item: &ResponseItem, has_value: bool) -> String {
        if !has_value {
            return format!("{enum_name}::{}", item.variant);
        }
        let boxed = self
            .variant_payload(&item.payload)
            .is_some_and(|(_, boxed)| boxed);
        if boxed {
            format!("{enum_name}::{}(Box::new(__value))", item.variant)
        } else {
            format!("{enum_name}::{}(__value)", item.variant)
        }
    }
}

fn status_text(status: geirs_core::StatusCode) -> String {
    match status {
        geirs_core::StatusCode::Code { code } => format!("Status `{code}`."),
        geirs_core::StatusCode::Range { first_digit: class } => format!("Any `{class}XX` status."),
        geirs_core::StatusCode::Default => "Any other status.".to_owned(),
    }
}

/// `true` when `text` has a path starting with crate `name` (`uuid::Uuid`),
/// not just a longer identifier ending in it (`model_runtime::`).
fn uses_path(text: &str, name: &str) -> bool {
    let pat = format!("{name}::");
    text.match_indices(&pat).any(|(i, _)| {
        text[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    })
}
