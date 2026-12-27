//! Renders the `nethttp` client: `client.go`.
//!
//! The plan (`plan.rs`) decides names, argument lists and response shapes;
//! this module writes the statements. Values reach the models only through
//! `cx.codec()` snippets (`encodeText(v)`, `encodeJSON(v)`,
//! `decodeJSON[T](data)`, `form.Field`); the file lives in the models'
//! package, so the snippets need no qualification.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use geirs_core::diag::codes;
use geirs_core::{
    ApiKeyLocation, Diagnostic, Ir, Operation, ParamLocation, ParamStyle, PathSegment, TypeRef,
};
use geirs_plugin::client::{
    ErrorValue, StatusTest, StreamKind, StreamPayload, accept_header, event_decl_table,
    status_label, uses_event_stream, uses_json_lines, value_type,
};
use geirs_plugin::client::{TextForm, ValueEncoding};
use geirs_plugin::{EmitCtx, Output, PartKind, Result, Snippet};
use serde::Serialize;

use super::plan::{
    BodyPlan, BodyPlanKind, GoHolder, Holder, MethodPlan, OpPlan, ParamPlan, PartPlan, PartValue,
    Payload, Plan, ResponseItem, ResponsePlan, SchemeKind, Shape, declare_file_upload, plan,
    struct_field_ty,
};
use crate::docs;
use crate::imports::import_specs;
use crate::naming::quote;
use crate::options::GoOptions;
use crate::types::GOOGLE_UUID;

/// Standard library packages the client may refer to: name -> path.
const STD: &[(&str, &str)] = &[
    ("base64", "encoding/base64"),
    ("bufio", "bufio"),
    ("bytes", "bytes"),
    ("context", "context"),
    ("errors", "errors"),
    ("fmt", "fmt"),
    ("http", "net/http"),
    ("io", "io"),
    ("json", "encoding/json/v2"),
    ("jsontext", "encoding/json/jsontext"),
    ("multipart", "mime/multipart"),
    ("strconv", "strconv"),
    ("strings", "strings"),
    ("textproto", "net/textproto"),
    ("time", "time"),
    ("url", "net/url"),
];

#[derive(Serialize)]
struct SchemeListView {
    ids: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct SchemeRowView {
    id: String,
    #[serde(rename = "in")]
    location: String,
    name: String,
}

#[derive(Serialize)]
struct ClientView {
    n: BTreeMap<&'static str, String>,
    package: String,
    imports: Vec<String>,
    client_doc: Vec<String>,
    file_upload: bool,
    bearer: Option<SchemeListView>,
    basic: Option<SchemeListView>,
    api_key: Option<SchemeListView>,
    operations: Vec<String>,
    types: Vec<String>,
}

/// The view of `transport_runtime.go`: what its helpers depend on, without the
/// rendered operations.
#[derive(Serialize)]
struct RuntimeView {
    n: BTreeMap<&'static str, String>,
    package: String,
    imports: Vec<String>,
    schemes: Vec<SchemeRowView>,
    multipart: bool,
    form: bool,
    sse: bool,
    lines: bool,
}

#[derive(Serialize)]
struct OperationView {
    doc: Vec<String>,
    client: String,
    name: String,
    args: String,
    ret: String,
    body: Vec<String>,
}

#[derive(Serialize)]
struct FieldView {
    decl: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct StructView {
    doc: Vec<String>,
    name: String,
    fields: Vec<FieldView>,
}

/// Statement lines with tab indentation.
#[derive(Default)]
struct Code {
    lines: Vec<String>,
    depth: usize,
}

impl Code {
    fn line(&mut self, s: impl AsRef<str>) {
        self.lines
            .push(format!("{}{}", "\t".repeat(self.depth), s.as_ref()));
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
    let plan = plan(cx, out);
    for (name, actual) in &plan.collisions {
        cx.emit(
            Diagnostic::new(
                codes::I_NAME_COLLISION,
                None,
                format!(
                    "a model is named `{name}`, like a declaration of the `nethttp` client; the client's is `{actual}`"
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
    };
    let mut operations = Vec::new();
    let mut types = Vec::new();
    for op in &plan.ops {
        g.op(op, &mut operations, &mut types)?;
    }
    let options: GoOptions = cx.options()?;
    let mut client = ClientView {
        n: plan.fixed.clone(),
        package: crate::project::package_name(cx, &options),
        imports: Vec::new(),
        client_doc: g.client_doc(),
        file_upload: declare_file_upload(&plan, out),
        bearer: g.scheme_list(|k| *k == SchemeKind::Bearer),
        basic: g.scheme_list(|k| *k == SchemeKind::Basic),
        api_key: g.scheme_list(|k| matches!(k, SchemeKind::ApiKey { .. })),
        operations,
        types,
    };
    let mut runtime = RuntimeView {
        n: plan.fixed.clone(),
        package: crate::project::package_name(cx, &options),
        imports: Vec::new(),
        schemes: g.scheme_rows(),
        multipart: g.uses_body(true),
        form: g.uses_body(false),
        sse: uses_event_stream(cx.ir),
        lines: uses_json_lines(cx.ir),
    };
    g.emit_file(out, "client.go", |imports| {
        client.imports = imports;
        cx.render("nethttp/client.go.jinja", &client)
    })?;
    g.emit_file(out, "transport_runtime.go", |imports| {
        runtime.imports = imports;
        cx.render("nethttp/transport_runtime.go.jinja", &runtime)
    })
}

/// `code` without comments, string and rune literals (so package names
/// are found only where they are used).
fn strip_literals(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => {
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '"' | '\'' => {
                out.push(' ');
                while let Some(n) = chars.next() {
                    if n == '\\' {
                        chars.next();
                    } else if n == c || n == '\n' {
                        break;
                    }
                }
            }
            '`' => {
                out.push(' ');
                for n in chars.by_ref() {
                    if n == '`' {
                        break;
                    }
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// The package names (`name.`) used in Go `code`.
fn used_packages(code: &str) -> BTreeSet<String> {
    let code = strip_literals(code);
    let bytes = code.as_bytes();
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let after_dot = start > 0 && bytes[start - 1] == b'.';
            if !after_dot && bytes.get(i) == Some(&b'.') {
                out.insert(code[start..i].to_owned());
            }
        } else {
            i += 1;
        }
    }
    out
}

/// The name a Go import path is used under (`github.com/google/uuid` ->
/// `uuid`; an `alias "path"` spec -> `alias`).
fn import_name(spec: &str) -> String {
    if let Some((alias, _)) = spec.split_once(' ') {
        return alias.to_owned();
    }
    let path = spec.trim_matches('"');
    let mut segments: Vec<&str> = path.split('/').collect();
    if segments.len() > 1
        && segments.last().is_some_and(|s| {
            s.len() > 1 && s.starts_with('v') && s[1..].chars().all(|c| c.is_ascii_digit())
        })
    {
        segments.pop();
    }
    let last = segments.last().copied().unwrap_or(path);
    last.split('.').next().unwrap_or(last).replace('-', "")
}

struct Gen<'c, 'a> {
    cx: &'c EmitCtx<'a>,
    ir: &'a Ir,
    plan: &'c Plan<'a>,
    /// Import paths of the type expressions and snippets used.
    imports: RefCell<BTreeSet<String>>,
}

impl Gen<'_, '_> {
    /// What the client's fixed name `name` is called in this package.
    fn name(&self, name: &str) -> String {
        self.plan
            .fixed
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_owned())
    }

    /// The imports `code` needs: standard packages by name, and the recorded
    /// paths of type expressions and snippets whose name it uses.
    /// Adds the file `path`, rendered by `render` from its import specs: once
    /// without imports to find the packages it uses, then with them.
    fn emit_file(
        &self,
        out: &mut Output,
        path: &str,
        mut render: impl FnMut(Vec<String>) -> Result<String>,
    ) -> Result<()> {
        let imports = self.imports_of(&render(Vec::new())?);
        if imports.contains(GOOGLE_UUID) {
            out.require_dependency(GOOGLE_UUID, "v1.6.0")?;
        }
        out.add(path, render(import_specs(&imports))?)
    }

    fn imports_of(&self, code: &str) -> BTreeSet<String> {
        let used = used_packages(code);
        let mut out = BTreeSet::new();
        for (name, path) in STD {
            if used.contains(*name) {
                out.insert((*path).to_owned());
            }
        }
        for spec in self.imports.borrow().iter() {
            if used.contains(&import_name(spec)) && !STD.iter().any(|(_, p)| p == spec) {
                out.insert(spec.clone());
            }
        }
        out
    }

    /// A snippet's code; records its imports.
    fn snip(&self, s: &Snippet) -> String {
        self.imports.borrow_mut().extend(s.imports.iter().cloned());
        s.code.to_string().clone()
    }

    /// `var := <snippet>`, returning `fail` when it fails.
    fn bind(&self, c: &mut Code, var: &str, s: &Snippet, fail: &str) {
        let code = self.snip(s);
        if s.fallible {
            c.line(format!("{var}, err := {code}"));
            c.open("if err != nil {");
            c.line(fail);
            c.close();
        } else {
            c.line(format!("{var} := {code}"));
        }
    }

    fn client_doc(&self) -> Vec<String> {
        let info = &self.ir.info;
        let client = self.name("Client");
        docs::lines_to_comment(&[
            format!(
                "{client} calls the operations of {} {}: one method per operation.",
                info.title.replace('\n', " "),
                info.version.replace('\n', " ")
            ),
            format!(
                "Create one with {}; a {client} is safe for concurrent use.",
                self.name("NewClient")
            ),
            String::new(),
            format!(
                "Every method ends with opts ...{}, settings of that call only:",
                self.name("RequestOption")
            ),
            format!(
                "{} and {} win over the client's headers and timeout.",
                self.name("WithHeader"),
                self.name("WithTimeout")
            ),
        ])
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
        let ids = schemes
            .iter()
            .map(|s| quote(&s.id))
            .collect::<Vec<_>>()
            .join(", ");
        let doc = schemes
            .iter()
            .map(|s| {
                let what = s.describe(quote);
                let summary = s
                    .doc
                    .summary
                    .as_deref()
                    .or(s.doc.description.as_deref())
                    .and_then(|d| d.lines().next())
                    .map(|l| format!(" ({})", l.trim()))
                    .unwrap_or_default();
                format!("//   - {}: {what}{summary}", quote(&s.id))
            })
            .collect();
        Some(SchemeListView { ids, doc })
    }

    fn scheme_rows(&self) -> Vec<SchemeRowView> {
        self.plan
            .schemes
            .iter()
            .filter_map(|s| {
                let (location, name) = match &s.kind {
                    SchemeKind::Bearer | SchemeKind::Basic => ("header", "Authorization"),
                    SchemeKind::ApiKey {
                        location,
                        wire_name,
                    } => (
                        match location {
                            ApiKeyLocation::Header => "header",
                            ApiKeyLocation::Query => "query",
                            ApiKeyLocation::Cookie => "cookie",
                        },
                        wire_name.as_str(),
                    ),
                    SchemeKind::MutualTls => return None,
                };
                Some(SchemeRowView {
                    id: quote(&s.id),
                    location: quote(location),
                    name: quote(name),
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
        let primary = accept_header(plan.op);
        for m in &plan.methods {
            let mut code = self.method(plan, m, &m.name, &plan.response, primary.clone(), false)?;
            code.push_str(&self.cx.after_operation(plan.op)?);
            operations.push(code);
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
                types.push(self.inline_struct(m, type_name, *multipart, parts)?);
            }
        }
        if let Some(v) = &plan.stream {
            for (m, name) in plan.methods.iter().zip(v.methods.iter().map(|s| &s.name)) {
                let mut code =
                    self.method(plan, m, name, &v.response, Some(v.accept.clone()), true)?;
                code.push_str(&self.cx.after_operation(plan.op)?);
                operations.push(code);
            }
        }
        if let Some(name) = &plan.params_type {
            types.push(self.params_struct(plan, name)?);
        }
        if let Shape::Struct { name, .. } = &plan.response.shape {
            types.push(self.response_struct(plan, name)?);
        }
        Ok(())
    }

    fn method_names(plan: &OpPlan) -> String {
        let names: Vec<&str> = plan.methods.iter().map(|m| m.name.as_str()).collect();
        match names.as_slice() {
            [one] => (*one).to_owned(),
            [init @ .., last] => format!("{} and {last}", init.join(", ")),
            [] => String::new(),
        }
    }

    fn params_struct(&self, plan: &OpPlan, name: &str) -> Result<String> {
        let fields = plan
            .params
            .iter()
            .filter(|pp| !pp.required)
            .map(|pp| FieldView {
                decl: format!("{} {}", pp.name, pp.decl_ty),
                doc: self.param_doc(pp),
            })
            .collect();
        self.cx.render(
            "nethttp/struct.go.jinja",
            &StructView {
                doc: docs::lines_to_comment(&[format!(
                    "{name} holds the optional parameters of {} (nil fields, or a nil *{name}, send none).",
                    Self::method_names(plan)
                )]),
                name: name.to_owned(),
                fields,
            },
        )
    }

    fn param_doc(&self, pp: &ParamPlan) -> Vec<String> {
        let p = pp.param;
        let location = match p.location {
            ParamLocation::Path => "path",
            ParamLocation::Query => "query",
            ParamLocation::Header => "header",
            ParamLocation::Cookie => "cookie",
        };
        let mut extra = vec![format!(
            "Sent as the {location} parameter {}.",
            quote(&p.wire_name)
        )];
        if let Some(c) = docs::constraints_line(&p.constraints) {
            extra.push(c);
        }
        if let Some(d) = &p.default {
            extra.push(format!("Default (applied by the server): {d}."));
        }
        if p.deprecated {
            extra.push(docs::deprecated_paragraph("parameter"));
        }
        docs::comment(&p.doc, &extra)
    }

    fn response_struct(&self, plan: &OpPlan, name: &str) -> Result<String> {
        let mut fields = vec![
            FieldView {
                decl: "StatusCode int".to_owned(),
                doc: vec!["// StatusCode is the HTTP status code of the response.".to_owned()],
            },
            FieldView {
                decl: "Header http.Header".to_owned(),
                doc: vec!["// Header holds the response headers.".to_owned()],
            },
        ];
        for item in &plan.response.success {
            let Some(ty) = struct_field_ty(item) else {
                continue;
            };
            let mut line = format!(
                "{} is the body when the status is {}.",
                item.case,
                status_label(item.status, str::to_owned)
            );
            if item.payload == Payload::Bytes {
                line.push_str(" The caller must close it.");
            }
            fields.push(FieldView {
                decl: format!("{} {ty}", item.case),
                doc: docs::lines_to_comment(&[line]),
            });
        }
        self.cx.render(
            "nethttp/struct.go.jinja",
            &StructView {
                doc: docs::lines_to_comment(&[format!(
                    "{name} is the successful response of {}: its status, its headers and the body of the status that came back (the other fields are nil).",
                    Self::method_names(plan)
                )]),
                name: name.to_owned(),
                fields,
            },
        )
    }

    fn inline_struct(
        &self,
        m: &MethodPlan,
        name: &str,
        multipart: bool,
        parts: &[PartPlan],
    ) -> Result<String> {
        let fields = parts
            .iter()
            .map(|p| {
                let what = if multipart { "part" } else { "field" };
                let mut extra = vec![format!("Sent as the {what} {}.", quote(&p.part.wire_name))];
                if let Some(c) = docs::constraints_line(&p.part.constraints) {
                    extra.push(c);
                }
                FieldView {
                    decl: format!("{} {}", p.field, p.decl_ty()),
                    doc: docs::comment(&p.part.doc, &extra),
                }
            })
            .collect();
        let media = m.content.map_or("", |c| c.content_type.as_str());
        self.cx.render(
            "nethttp/struct.go.jinja",
            &StructView {
                doc: docs::lines_to_comment(&[format!(
                    "{name} is the {media} body of {}.",
                    m.name
                )]),
                name: name.to_owned(),
                fields,
            },
        )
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
        let shape = &resp.shape;
        let ret = match shape {
            Shape::Nothing => "",
            _ => "out, ",
        };
        let mut c = Code::default();
        match shape {
            Shape::Nothing => {}
            Shape::Value(t) => c.line(format!("var out {t}")),
            Shape::Struct { name: n, .. } => c.line(format!("var out *{n}")),
            Shape::Stream { value, .. } => c.line(format!("var out {value}")),
        }
        c.line(format!("const op = {}", quote(op.id.as_str())));
        c.line(format!(
            "rb := newRequestBuilder({})",
            quote(op.method.as_http())
        ));
        self.auth(&mut c, plan, ret);
        for seg in &op.path.segments {
            match seg {
                PathSegment::Literal { value } => c.line(format!("rb.addPath({})", quote(value))),
                PathSegment::Param { wire_name } => {
                    if let Some(pp) = plan
                        .params
                        .iter()
                        .find(|p| geirs_plugin::client::is_path_param(p.param, wire_name))
                    {
                        self.param(&mut c, pp, ret);
                    }
                }
            }
        }
        for pp in &plan.params {
            if pp.param.location != ParamLocation::Path {
                self.param(&mut c, pp, ret);
            }
        }
        if let Some(b) = &m.body {
            self.body(&mut c, m, b, ret);
        }
        if let Some(accept) = accept {
            c.line(format!("rb.header.Set(\"Accept\", {})", quote(&accept)));
        }
        self.responses(&mut c, resp, ret);

        // Signature.
        let mut args = vec!["ctx context.Context".to_owned()];
        for pp in plan.params.iter().filter(|p| p.required) {
            args.push(format!("{} {}", pp.name, pp.decl_ty));
        }
        if let Some(t) = &plan.params_type {
            args.push(format!("params *{t}"));
        }
        if let Some(b) = &m.body {
            args.push(format!("{} {}", b.arg, b.decl_ty));
        }
        args.push(format!("opts ...{}", self.name("RequestOption")));
        let ret_ty = match shape {
            Shape::Nothing => "error".to_owned(),
            Shape::Value(t) => format!("({t}, error)"),
            Shape::Struct { name: n, .. } => format!("(*{n}, error)"),
            Shape::Stream { value, .. } => format!("({value}, error)"),
        };

        // Docs.
        let mut extra = Vec::new();
        if let Some(content) = m.content
            && plan.methods.len() > 1
        {
            extra.push(format!("Sends the body as {}.", content.content_type));
        }
        if matches!(shape, Shape::Value(t) if t == "io.ReadCloser") {
            extra.push("The caller must close the returned io.ReadCloser.".to_owned());
        }
        if let Shape::Stream { .. } = shape {
            extra.extend(self.stream_doc(op, resp, stream_variant));
        }
        if op.deprecated {
            extra.push(docs::deprecated_paragraph("operation"));
        }
        let mut doc = docs::lines_to_comment(&[format!(
            "{} sends {} {}.",
            name,
            op.method.as_http(),
            op.path.template
        )]);
        let rest = docs::comment(&op.doc, &extra);
        if !rest.is_empty() {
            doc.push("//".to_owned());
            doc.extend(rest);
        }
        self.cx.render(
            "nethttp/operation.go.jinja",
            &OperationView {
                doc,
                client: self.name("Client"),
                name: name.to_owned(),
                args: args.join(", "),
                ret: ret_ty,
                body: c.lines,
            },
        )
    }

    // -- authentication -----------------------------------------------------------

    fn auth(&self, c: &mut Code, plan: &OpPlan, ret: &str) {
        let Some(auth) = &plan.auth else {
            return;
        };
        let anonymous = auth.anonymous;
        let list = auth
            .sets
            .iter()
            .map(|a| {
                format!(
                    "{{{}}}",
                    a.iter().map(|s| quote(s)).collect::<Vec<_>>().join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        c.open(format!(
            "if err := c.authorize(rb, op, {anonymous}, [][]string{{{list}}}); err != nil {{"
        ));
        c.line(format!("return {ret}err"));
        c.close();
    }

    // -- parameters ---------------------------------------------------------------

    /// Lines setting `var` to `expr` (of type `ty`) as text in `form`.
    fn text(&self, c: &mut Code, ty: &TypeRef, form: TextForm, expr: &str, var: &str, fail: &str) {
        let codec = self.cx.codec();
        match form {
            TextForm::Text => self.bind(c, var, &codec.encode_text(self.cx, ty, expr), fail),
            TextForm::Json => {
                self.bind(c, "data", &codec.encode_json(self.cx, ty, expr), fail);
                c.line(format!("{var} := string(data)"));
            }
        }
    }

    fn param(&self, c: &mut Code, pp: &ParamPlan, ret: &str) {
        let p = pp.param;
        let wire = quote(&p.wire_name);
        let fail = format!("return {ret}paramError(op, {wire}, err)");
        let access = if pp.required {
            pp.name.clone()
        } else {
            format!("params.{}", pp.name)
        };
        let guard = if pp.required { "" } else { "params != nil && " };
        let value = match pp.go_holder() {
            Holder::Value => {
                c.open("{");
                access
            }
            Holder::Pointer => {
                c.open(format!("if {guard}{access} != nil {{"));
                format!("*{access}")
            }
            Holder::Nilable | Holder::Nullable => {
                c.open(format!("if {guard}{access} != nil {{"));
                access
            }
        };
        let enc = &pp.encoding;
        let style = enc.args.style.map_or("", style_const);
        let explode = enc.args.explode.unwrap_or_default();
        let reserved = enc.args.allow_reserved.unwrap_or_default();
        match enc.value {
            ValueEncoding::Text(form) => {
                self.text(c, &p.ty, form, &value, "t", &fail);
                c.line(match enc.location {
                    ParamLocation::Path => format!("rb.pathScalar({style}, {wire}, t)"),
                    ParamLocation::Query => format!("rb.addQuery({wire}, t, {reserved})"),
                    ParamLocation::Header => format!("rb.header.Add({wire}, t)"),
                    ParamLocation::Cookie => format!("rb.addCookie({wire}, t)"),
                });
            }
            ValueEncoding::Items {
                item,
                skip_null,
                form,
                ..
            } => {
                c.line(format!("items := make([]string, 0, len({value}))"));
                c.open(format!("for _, item := range {value} {{"));
                let item_expr = if skip_null {
                    c.open("if item == nil {");
                    c.line("continue");
                    c.close();
                    "*item"
                } else {
                    "item"
                };
                self.text(c, item, form, item_expr, "t", &fail);
                c.line("items = append(items, t)");
                c.close();
                c.line(match enc.location {
                    ParamLocation::Path => {
                        format!("rb.pathArray({style}, {wire}, items, {explode})")
                    }
                    ParamLocation::Query => {
                        format!("rb.queryArray({wire}, items, {style}, {explode}, {reserved})")
                    }
                    ParamLocation::Header => format!("rb.header.Add({wire}, headerArray(items))"),
                    ParamLocation::Cookie => format!("rb.cookieArray({wire}, items, {explode})"),
                });
            }
            ValueEncoding::Pairs => {
                let codec = self.cx.codec();
                self.bind(c, "data", &codec.encode_json(self.cx, &p.ty, &value), &fail);
                c.line("pairs, err := objectPairs(data)");
                c.open("if err != nil {");
                c.line(&fail);
                c.close();
                c.line(match enc.location {
                    ParamLocation::Path => {
                        format!("rb.pathObject({style}, {wire}, pairs, {explode})")
                    }
                    ParamLocation::Query => {
                        format!("rb.queryObject({wire}, pairs, {style}, {explode}, {reserved})")
                    }
                    ParamLocation::Header => {
                        format!("rb.header.Add({wire}, headerObject(pairs, {explode}))")
                    }
                    ParamLocation::Cookie => format!("rb.cookieObject({wire}, pairs, {explode})"),
                });
            }
        }
        c.close();
    }

    // -- request body -------------------------------------------------------------

    fn body(&self, c: &mut Code, m: &MethodPlan, b: &BodyPlan, ret: &str) {
        let codec = self.cx.codec();
        let fail = format!("return {ret}bodyError(op, err)");
        let declared = m.content.map_or("", |ct| ct.content_type.trim());
        let media = |fallback: &'static str| {
            if declared.is_empty() || declared.contains('*') {
                fallback.to_owned()
            } else {
                declared.to_owned()
            }
        };
        let arg = b.arg;
        let (guard, value) = if b.optional {
            (format!("if {arg} != nil {{"), format!("*{arg}"))
        } else {
            ("{".to_owned(), arg.to_owned())
        };
        match &b.kind {
            BodyPlanKind::Json { ty, .. } => {
                c.open(guard);
                if let Some(check) = codec.validate(self.cx, ty, &value) {
                    let code = self.snip(&check);
                    if check.fallible {
                        c.open(format!("if _, err := {code}; err != nil {{"));
                        c.line(&fail);
                        c.close();
                    } else {
                        c.line(format!("_ = {code}"));
                    }
                }
                self.bind(c, "data", &codec.encode_json(self.cx, ty, &value), &fail);
                c.line(format!(
                    "rb.setBody(data, {})",
                    quote(&media(codec.json_media_type()))
                ));
                c.close();
            }
            BodyPlanKind::Text => {
                if b.optional {
                    c.open(guard);
                }
                c.line(format!(
                    "rb.setBody([]byte({value}), {})",
                    quote(&media("text/plain"))
                ));
                if b.optional {
                    c.close();
                }
            }
            BodyPlanKind::Bytes => {
                c.line(format!(
                    "rb.setReader({arg}, {})",
                    quote(&media("application/octet-stream"))
                ));
            }
            BodyPlanKind::Form {
                id,
                multipart,
                parts,
            } => {
                c.open(guard);
                let field = |p: &PartPlan| self.snip(&codec.form_field(self.cx, id, p.part, arg));
                self.form(c, parts, *multipart, &field, &fail);
                c.close();
            }
            BodyPlanKind::Inline {
                multipart, parts, ..
            } => {
                c.open(guard);
                let field = |p: &PartPlan| format!("{arg}.{}", p.field);
                self.form(c, parts, *multipart, &field, &fail);
                c.close();
            }
        }
    }

    /// The statements writing every part of a form body into `mw`
    /// (multipart) or `pairs` (urlencoded), then setting the body.
    fn form(
        &self,
        c: &mut Code,
        parts: &[PartPlan],
        multipart: bool,
        field: &dyn Fn(&PartPlan) -> String,
        fail: &str,
    ) {
        let codec = self.cx.codec();
        if multipart {
            c.line("var buf bytes.Buffer");
            c.line("mw := multipart.NewWriter(&buf)");
        } else {
            c.line("var pairs []textPair");
        }
        for p in parts {
            let wire = quote(&p.part.wire_name);
            let expr = field(p);
            // A loop scopes its own locals; a single value needs a block.
            let bare_loop = p.array && matches!(p.go_holder(), Holder::Value | Holder::Nilable);
            let value = match p.go_holder() {
                Holder::Value | Holder::Nilable if bare_loop => expr,
                Holder::Value | Holder::Nilable => {
                    c.open("{");
                    expr
                }
                Holder::Pointer => {
                    c.open(format!("if {expr} != nil {{"));
                    c.line(format!("v := *{expr}"));
                    "v".to_owned()
                }
                Holder::Nullable => {
                    c.open(format!("if v, ok := {expr}.Get(); ok {{"));
                    "v".to_owned()
                }
            };
            let value = if p.array {
                c.open(format!("for _, item := range {value} {{"));
                "item".to_owned()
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
                            format!("{v}.FileName"),
                            format!("{v}.ContentType"),
                            format!("{v}.Data"),
                        ),
                        PartValue::RawBytes | PartValue::Other => {
                            ("\"\"".to_owned(), "\"\"".to_owned(), v)
                        }
                    };
                    if multipart {
                        c.open(format!(
                            "if err := writeFilePart(mw, {wire}, {name}, {ct}, {}, {data}); err != nil {{",
                            quote(&default)
                        ));
                        c.line(fail);
                        c.close();
                    } else {
                        c.line(format!(
                            "pairs = append(pairs, textPair{{key: {wire}, value: string({data})}})"
                        ));
                    }
                }
                PartKind::Text => {
                    self.bind(c, "t", &snippet.value, fail);
                    if multipart {
                        let ct = snippet.content_type.as_deref().unwrap_or("");
                        c.open(format!(
                            "if err := writePart(mw, {wire}, \"\", {}, []byte(t)); err != nil {{",
                            quote(ct)
                        ));
                        c.line(fail);
                        c.close();
                    } else {
                        c.line(format!(
                            "pairs = append(pairs, textPair{{key: {wire}, value: t}})"
                        ));
                    }
                }
                PartKind::Json => {
                    self.bind(c, "data", &snippet.value, fail);
                    if multipart {
                        let ct = snippet
                            .content_type
                            .clone()
                            .unwrap_or_else(|| codec.json_media_type().to_owned());
                        c.open(format!(
                            "if err := writePart(mw, {wire}, \"\", {}, data); err != nil {{",
                            quote(&ct)
                        ));
                        c.line(fail);
                        c.close();
                    } else {
                        c.line(format!(
                            "pairs = append(pairs, textPair{{key: {wire}, value: string(data)}})"
                        ));
                    }
                }
            }
            if p.array {
                c.close();
            }
            if !bare_loop {
                c.close();
            }
        }
        if multipart {
            c.open("if err := mw.Close(); err != nil {");
            c.line(fail);
            c.close();
            c.line("rb.setBody(buf.Bytes(), mw.FormDataContentType())");
        } else {
            c.line("rb.setBody(formEncode(pairs), \"application/x-www-form-urlencoded\")");
        }
    }

    // -- responses ----------------------------------------------------------------

    fn read(c: &mut Code, ret: &str) {
        c.line("data, err := readResponse(op, resp)");
        c.open("if err != nil {");
        c.line(format!("return {ret}err"));
        c.close();
    }

    fn success_return(c: &mut Code, shape: &Shape, field: Option<(&str, String)>) {
        match shape {
            Shape::Nothing => c.line("return nil"),
            Shape::Value(_) | Shape::Stream { .. } => {
                c.line(format!(
                    "return {}, nil",
                    field.map_or_else(|| "out".to_owned(), |(_, v)| v)
                ));
            }
            Shape::Struct { name, .. } => {
                let set = field.map_or_else(String::new, |(f, v)| format!(", {f}: {v}"));
                c.line(format!(
                    "return &{name}{{StatusCode: resp.StatusCode, Header: resp.Header{set}}}, nil"
                ));
            }
        }
    }

    fn responses(&self, c: &mut Code, r: &ResponsePlan, ret: &str) {
        let codec = self.cx.codec();
        let shape = &r.shape;
        let in_struct = matches!(shape, Shape::Struct { .. });
        c.line("resp, err := c.send(ctx, op, rb, opts)");
        c.open("if err != nil {");
        c.line(format!("return {ret}err"));
        c.close();
        c.open("switch {");
        for (item, success) in r.ordered() {
            c.case(format!("case {}:", condition(StatusTest::of(item.status))));
            if success {
                self.success_branch(c, item, shape, in_struct, ret);
            } else {
                Self::read(c, ret);
                match item.payload.error_value() {
                    ErrorValue::Absent => {
                        c.line(format!("return {ret}apiError(resp, data, nil)"));
                    }
                    ErrorValue::Text => {
                        c.line(format!("return {ret}apiError(resp, data, string(data))"));
                    }
                    ErrorValue::Json(ty) => {
                        let s = codec.decode_json(self.cx, &ty, "data");
                        let code = self.snip(&s);
                        c.line("var parsed any");
                        if s.fallible {
                            c.open(format!("if v, err := {code}; err == nil {{"));
                            c.line("parsed = v");
                            c.close();
                        } else {
                            c.line(format!("parsed = {code}"));
                        }
                        c.line(format!("return {ret}apiError(resp, data, parsed)"));
                    }
                }
            }
        }
        if r.any_2xx_succeeds() {
            c.case("case resp.StatusCode >= 200 && resp.StatusCode <= 299:");
            c.open("if _, err := readResponse(op, resp); err != nil {");
            c.line(format!("return {ret}err"));
            c.close();
            Self::success_return(c, shape, None);
        }
        c.case("default:");
        Self::read(c, ret);
        c.line(format!("return {ret}apiError(resp, data, nil)"));
        c.close();
    }

    /// Hands the body of a streaming response to a stream value.
    fn stream_return(&self, c: &mut Code, s: &StreamPayload) {
        let (new, kinds) = match s.kind {
            StreamKind::Sse => ("newEventStream", self.event_kinds(s)),
            StreamKind::Lines => ("newJsonLines", String::new()),
        };
        let (ty, body) = match s.item_type() {
            None => ("string".to_owned(), "return data, nil".to_owned()),
            Some(item) => {
                let ty = self.cx.type_expr(&item);
                self.imports.borrow_mut().extend(ty.imports);
                let snip = self.cx.codec().decode_json(self.cx, &item, "data");
                let code = self.snip(&snip);
                let body = if snip.fallible {
                    format!("return {code}")
                } else {
                    format!("return {code}, nil")
                };
                (ty.code.to_string(), body)
            }
        };
        let text = s.item_type().is_none();
        let decode = if text {
            "func(data []byte) (string, error) { return string(data), nil }".to_owned()
        } else {
            format!("func(data []byte) ({ty}, error) {{ {body} }}")
        };
        let extra = if s.kind == StreamKind::Sse {
            format!(", {kinds}")
        } else {
            String::new()
        };
        c.line(format!("return {new}(op, resp, {decode}{extra}), nil"));
    }

    /// `nil`, or the table of a by-event stream (`map[string]string{...}`).
    fn event_kinds(&self, s: &StreamPayload) -> String {
        if !s.by_event() {
            return "nil".to_owned();
        }
        let rows: Vec<String> = event_decl_table(&s.events)
            .into_iter()
            .map(|(name, kind)| format!("{}: {}", quote(&name), quote(kind)))
            .collect();
        format!("map[string]string{{{}}}", rows.join(", "))
    }

    /// The doc paragraphs of a streaming method.
    fn stream_doc(&self, op: &Operation, resp: &ResponsePlan, alternative: bool) -> Vec<String> {
        let Some(s) = resp.success.iter().find_map(|i| match &i.payload {
            Payload::Stream(s) => Some(s),
            _ => None,
        }) else {
            return Vec::new();
        };
        let what = match s.kind {
            StreamKind::Sse => "server-sent events (the Accept header is set)",
            StreamKind::Lines => "JSON lines (the Accept header is set)",
        };
        let mut doc = format!(
            "Streams {what}: a status error is returned before the stream; the items are read with Next, a failure to read or decode one ends the stream and is reported by Err. The caller must Close the stream (a stream that is read to its end is closed). The stream exposes the status (StatusCode) and the response headers (Header)."
        );
        if s.kind == StreamKind::Sse {
            doc.push_str(
                " LastEventID and Retry report the last event ID and the reconnection time the server sent; to resume, pass WithHeader(\"Last-Event-ID\", id) to a new call (the client does not reconnect).",
            );
        }
        let mut declared: Vec<String> = op
            .responses
            .iter()
            .filter(|r| r.status.is_success())
            .flat_map(|r| r.headers.iter().map(|h| h.wire_name.clone()))
            .collect();
        declared.dedup();
        if !declared.is_empty() {
            doc.push_str(&format!(" Declared headers: {}.", declared.join(", ")));
        }
        if alternative {
            doc.push_str(" This method streams the response instead of returning it as JSON.");
        }
        vec![doc]
    }

    fn success_branch(
        &self,
        c: &mut Code,
        item: &ResponseItem,
        shape: &Shape,
        in_struct: bool,
        ret: &str,
    ) {
        let field = item.case.as_str();
        match &item.payload {
            Payload::None => {
                c.open("if _, err := readResponse(op, resp); err != nil {");
                c.line(format!("return {ret}err"));
                c.close();
                Self::success_return(c, shape, None);
            }
            Payload::Bytes => {
                Self::success_return(c, shape, Some((field, "resp.Body".to_owned())));
            }
            Payload::Stream(s) => self.stream_return(c, s),
            Payload::Text => {
                Self::read(c, ret);
                c.line("s := string(data)");
                let v = if in_struct { "&s" } else { "s" };
                Self::success_return(c, shape, Some((field, v.to_owned())));
            }
            Payload::Json { ty, nullable } => {
                let ty = &value_type(ty, *nullable);
                Self::read(c, ret);
                let s = self.cx.codec().decode_json(self.cx, ty, "data");
                self.bind(
                    c,
                    "v",
                    &s,
                    &format!("return {ret}decodeError(resp, data, err)"),
                );
                let pointer = matches!(ty, TypeRef::Nullable { .. });
                let v = if in_struct && !pointer { "&v" } else { "v" };
                Self::success_return(c, shape, Some((field, v.to_owned())));
            }
        }
    }
}

fn condition(test: StatusTest) -> String {
    match test {
        StatusTest::Exact(code) => format!("resp.StatusCode == {code}"),
        StatusTest::Range { lo, hi } => {
            format!("resp.StatusCode >= {lo} && resp.StatusCode <= {hi}")
        }
        StatusTest::Outside2xx => "resp.StatusCode < 200 || resp.StatusCode > 299".to_owned(),
    }
}

fn style_const(style: ParamStyle) -> &'static str {
    match style {
        ParamStyle::Simple => "styleSimple",
        ParamStyle::Label => "styleLabel",
        ParamStyle::Matrix => "styleMatrix",
        ParamStyle::Form => "styleForm",
        ParamStyle::SpaceDelimited => "styleSpaceDelimited",
        ParamStyle::PipeDelimited => "stylePipeDelimited",
        ParamStyle::DeepObject => "styleDeepObject",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_outside_literals() {
        let code = "x := fmt.Sprintf(\"io.Reader %d\", 1) // json.Marshal\ny := `http.Get` + url.PathEscape(s) + v.time.X + '.'";
        let used = used_packages(code);
        // `v.` is a selector on a local: only known package names become imports.
        assert_eq!(used.into_iter().collect::<Vec<_>>(), ["fmt", "url", "v"]);
    }

    #[test]
    fn import_names() {
        assert_eq!(import_name("github.com/google/uuid"), "uuid");
        assert_eq!(import_name("example.com/x/foo/v2"), "foo");
        assert_eq!(import_name("gopkg.in/yaml.v3"), "yaml");
        assert_eq!(import_name("dec \"github.com/shopspring/decimal\""), "dec");
        assert_eq!(import_name("time"), "time");
    }
}
