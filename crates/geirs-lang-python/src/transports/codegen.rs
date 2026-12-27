//! Renders the client of a Python transport (`httpx2`, `aiohttp`):
//! `src/<package>/client.py`. The two transports share everything here and
//! differ only in their [`Flavor`] (template directory, imports, client
//! classes, dependencies) and their templates.
//!
//! The plan (`plan.rs`) decides names and shapes; this module writes the
//! code. Values reach the models only through `cx.codec()` snippets. The
//! client imports the models module (`from . import models`) and qualifies
//! model names in snippets and type expressions (`Pet` becomes
//! `models.Pet`), so a model may be called `Client` or `ApiError`.
//!
//! Method bodies are straight-line code: every parameter, part and the body
//! is one call on a `_Request` builder, with conditional expressions for
//! optional values, and the status dispatch is a table handed to `_result`.
//! That keeps every method within ruff's complexity limits (`C901`,
//! `PLR0912`) whatever the operation looks like.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use geirs_core::{
    ApiKeyLocation, BodyKind, FormPart, Ir, Operation, Param, ParamLocation, ParamStyle,
    PathSegment, Presence, SecurityKind, StatusCode, TypeKind, TypeRef,
};
use geirs_plugin::{Code, EmitCtx, Output, PartKind, Result, Snippet};
use serde::Serialize;

use super::plan::{
    InputPlan, MethodPlan, Mode, OpPlan, Payload, ResponsePlan, Source, StreamKind, StreamPayload,
    TextForm, ValueEncoding, is_bytes, param_encoding, part_item, plan_all, scheme_names,
};
use crate::docs;
use crate::imports::{TYPING_EXTENSIONS_REQUIREMENT, group_imports};
use crate::options::{PythonOptions, PythonVersion};
use geirs_plugin::client::event_decl_table;

const DEPRECATED_OPERATION: &str = "this operation is deprecated in the API description";

const CLIENT_IMPORTS: &[&str] = &[
    "import typing",
    "from collections.abc import Mapping",
    "from types import TracebackType",
];

const RUNTIME_IMPORTS: &[&str] = &[
    "import base64",
    "import dataclasses",
    "import json",
    "import re",
    "import typing",
    "import urllib.parse",
    "from collections.abc import Callable, Mapping, Sequence",
    "from types import TracebackType",
];

/// What one Python transport changes in the shared client.
pub(super) struct Flavor {
    /// The template directory (`httpx2/client.py.jinja`, ...).
    pub templates: &'static str,
    /// The HTTP library used in the client and runtime.
    pub client_import: &'static str,
    /// Extra imports used only in the runtime.
    pub runtime_imports: &'static [&'static str],
    /// The client classes to write, in order.
    pub classes: Vec<ClassFlavor>,
    /// The end of the module docstring's first sentence (`with httpx2.`).
    pub module_with: &'static str,
    /// What transport failures raise (the module docstring's last line).
    pub failures: &'static str,
    /// `(name, requirement)` of the transport's dependencies.
    pub dependencies: &'static [(&'static str, &'static str)],
    /// How a streaming method reads the body and closes the response, in
    /// the blocking and the async client.
    pub stream_io: StreamIo,
}

/// The transport's words for streaming (`response` is the opened response).
pub(super) struct StreamIo {
    /// The iterator of the body's chunks (`response.iter_bytes()`).
    pub chunks: &'static str,
    /// The close callback of the blocking client (`response.close`).
    pub close: &'static str,
    /// The async iterator of the chunks (`response.aiter_bytes()`).
    pub achunks: &'static str,
    /// The async close callback (`response.aclose`).
    pub aclose: &'static str,
    /// The checking function of the async client (`_acheck`).
    pub acheck: &'static str,
    /// The response's status attribute (`status_code`, `status`).
    pub status: &'static str,
}

/// One client class.
pub(super) struct ClassFlavor {
    pub is_async: bool,
    pub name: &'static str,
    /// How it sends, in the docstring's first line: `Client of T V (<how>).`
    pub how: &'static str,
    /// The docstring's paragraph after that line (its lines, as written).
    pub usage: [&'static str; 2],
}

#[derive(Serialize)]
struct SchemeView {
    id: String,
    kind: String,
    name: String,
}

#[derive(Serialize)]
struct DecoderView {
    name: String,
    ty: String,
    expr: String,
}

#[derive(Serialize)]
struct ClientView {
    pragmas: Vec<String>,
    doc: Vec<String>,
    imports: Vec<String>,
    runtime_imports: Vec<String>,
    pep695: bool,
    schemes: Vec<SchemeView>,
    decoders: Vec<DecoderView>,
    uses_none: bool,
    uses_text: bool,
    uses_bytes: bool,
    uses_result: bool,
    uses_headers: bool,
    uses_read: bool,
    typed_dicts: Vec<String>,
    item_decoders: Vec<DecoderView>,
    stream_sync: bool,
    stream_async: bool,
    sse: bool,
    lines: bool,
    text_event: bool,
    json_event: bool,
    union_event: bool,
    streams: String,
    classes: Vec<String>,
}

#[derive(Serialize)]
struct StreamView {
    pep695: bool,
    sse: bool,
    lines: bool,
    sync: bool,
    asynchronous: bool,
    text_event: bool,
    json_event: bool,
    union_event: bool,
    short_generators: bool,
}

#[derive(Serialize)]
struct CredentialView {
    id: String,
    key: String,
}

#[derive(Serialize)]
struct ClassView {
    is_async: bool,
    name: &'static str,
    doc: Vec<String>,
    credentials: bool,
    schemes: Vec<CredentialView>,
    streaming: bool,
    operations: Vec<String>,
}

#[derive(Serialize)]
struct OperationView {
    is_async: bool,
    decorators: Vec<String>,
    name: String,
    args: Vec<String>,
    ret: String,
    doc: Vec<String>,
    body: Vec<String>,
    handler: &'static str,
    ok: String,
    errors: String,
    stream: Vec<String>,
}

#[derive(Serialize)]
struct FieldView {
    name: String,
    ty: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct TypedDictView {
    name: String,
    total: bool,
    doc: Vec<String>,
    fields: Vec<FieldView>,
}

/// How a security scheme's credential is sent.
#[derive(Debug, Clone)]
struct SchemeInfo {
    /// The keyword argument (`Credentials` key).
    key: String,
    /// `bearer`, `basic`, `header`, `query`, `cookie`, `mtls`.
    kind: &'static str,
    /// Header, query parameter or cookie name of an API key.
    name: String,
    doc: Vec<String>,
}

/// How an input's value is read in a method body.
#[derive(Debug, Clone)]
struct Access {
    /// The expression tested against `None` (binds `value` when it reads a
    /// `TypedDict` key: `(x := params.get("x"))`).
    test: String,
    /// The value once tested.
    value: String,
    /// The value itself, possibly `None`, without binding anything.
    raw: String,
    /// The value may be `None`.
    optional: bool,
}

impl Access {
    fn plain(expr: &str, optional: bool) -> Self {
        Self {
            test: expr.to_owned(),
            value: expr.to_owned(),
            raw: expr.to_owned(),
            optional,
        }
    }

    /// `expr(value)`, or `None` when the value is `None`.
    fn wrap(&self, expr: impl FnOnce(&str) -> String) -> String {
        if self.optional {
            format!("None if {} is None else {}", self.test, expr(&self.value))
        } else {
            expr(&self.value)
        }
    }
}

#[derive(Default)]
struct Flags {
    none: bool,
    text: bool,
    bytes: bool,
    headers: bool,
    deprecated_ops: bool,
    /// Some method does not stream (`_result`).
    result: bool,
    /// A blocking / async streaming method exists.
    stream_sync: bool,
    stream_async: bool,
    /// Some operation streams SSE / JSON lines.
    sse: bool,
    lines: bool,
    /// Which SSE converters are used: text, JSON, named events.
    text_event: bool,
    json_event: bool,
    union_event: bool,
    /// Some form field reads an upload (`_read`).
    read: bool,
}

pub(super) fn emit(cx: &EmitCtx, flavor: &Flavor, out: &mut Output) -> Result<()> {
    let py = PythonOptions::resolve(cx)?;
    let package = crate::project::package_name(cx, &py);
    let plans = plan_all(cx.ir, cx.naming());
    let mut g = Gen {
        cx,
        ir: cx.ir,
        imports: RefCell::new(
            CLIENT_IMPORTS
                .iter()
                .copied()
                .chain([flavor.client_import])
                .map(str::to_owned)
                .collect(),
        ),
        templates: flavor.templates,
        models: Cell::new(false),
        decoders: RefCell::new(Vec::new()),
        item_decoders: RefCell::new(Vec::new()),
        stream_io: &flavor.stream_io,
        flags: RefCell::new(Flags::default()),
        schemes: BTreeMap::new(),
    };
    g.schemes = g.collect_schemes(&plans);

    let mut typed_dicts = Vec::new();
    if let Some(c) = g.credentials_dict()? {
        typed_dicts.push(c);
    }
    let modes: Vec<bool> = flavor.classes.iter().map(|c| c.is_async).collect();
    let mut operations: BTreeMap<bool, Vec<String>> = BTreeMap::new();
    for plan in &plans {
        for m in &plan.methods {
            if let Some(td) = g.typed_dict(plan, m)? {
                typed_dicts.push(td);
            }
            for &is_async in &modes {
                let mut text = g.method(plan, m, &plan.response, None, is_async)?;
                text.push_str(&cx.after_operation(plan.op)?);
                operations.entry(is_async).or_default().push(text);
            }
            if let Some(alt) = &plan.stream
                && let Some(i) = plan.methods.iter().position(|x| std::ptr::eq(x, m))
            {
                for &is_async in &modes {
                    let mut text =
                        g.method(plan, m, &alt.response, Some(&alt.names[i]), is_async)?;
                    text.push_str(&cx.after_operation(plan.op)?);
                    operations.entry(is_async).or_default().push(text);
                }
            }
        }
    }

    let creds: Vec<CredentialView> = g
        .schemes
        .iter()
        .filter(|(_, s)| s.kind != "mtls")
        .map(|(id, s)| CredentialView {
            id: g.lit(id),
            key: g.lit(&s.key),
        })
        .collect();
    let info = &cx.ir.info;
    let mut classes = Vec::new();
    for class in &flavor.classes {
        let [line1, line2] = class.usage;
        let how = class.how;
        let doc = docs::docstring(&[
            format!("Client of {} {} ({how}).", info.title, info.version),
            String::new(),
            line1.to_owned(),
            line2.to_owned(),
        ]);
        classes.push(
            cx.render(
                &format!("{}/class.py.jinja", flavor.templates),
                &ClassView {
                    is_async: class.is_async,
                    name: class.name,
                    doc,
                    credentials: !creds.is_empty(),
                    schemes: creds
                        .iter()
                        .map(|c| CredentialView {
                            id: c.id.clone(),
                            key: c.key.clone(),
                        })
                        .collect(),
                    streaming: if class.is_async {
                        g.flags.borrow().stream_async
                    } else {
                        g.flags.borrow().stream_sync
                    },
                    operations: operations.remove(&class.is_async).unwrap_or_default(),
                },
            )?,
        );
    }

    let flags = g.flags.borrow();
    let mut runtime_imports: BTreeSet<String> = RUNTIME_IMPORTS
        .iter()
        .chain(flavor.runtime_imports)
        .copied()
        .chain([flavor.client_import])
        .map(str::to_owned)
        .collect();
    let mut streams = String::new();
    if flags.sse || flags.lines {
        runtime_imports.insert("import abc".to_owned());
        runtime_imports.insert("import codecs".to_owned());
        let mut names = Vec::new();
        if flags.stream_sync {
            names.extend(["Generator", "Iterator"]);
        }
        if flags.stream_async {
            names.extend(["AsyncGenerator", "AsyncIterator", "Awaitable"]);
        }
        names.sort_unstable();
        runtime_imports.insert(format!("from collections.abc import {}", names.join(", ")));
        streams = cx.render(
            "python/stream.py.jinja",
            &StreamView {
                pep695: py.python >= PythonVersion::V312,
                sse: flags.sse,
                lines: flags.lines,
                sync: flags.stream_sync,
                asynchronous: flags.stream_async,
                text_event: flags.text_event,
                json_event: flags.json_event,
                union_event: flags.union_event,
                short_generators: py.python >= PythonVersion::V313,
            },
        )?;
    }
    if flags.deprecated_ops {
        g.imports
            .borrow_mut()
            .insert("import typing_extensions".to_owned());
        out.require_dependency("typing-extensions", TYPING_EXTENSIONS_REQUIREMENT)?;
    }
    if g.models.get() {
        g.imports
            .borrow_mut()
            .insert("from . import models".to_owned());
    }
    for o in cx.target.types.values() {
        g.imports.borrow_mut().extend(o.import.to_vec());
    }
    let pragmas = if cx.ir.types.values().any(|d| d.deprecated) {
        vec![
            "# Deprecated schemas are marked with `typing_extensions.deprecated`; the client refers"
                .to_owned(),
            "# to them, which is not a reason to warn.".to_owned(),
            "# pyright: reportDeprecated=false".to_owned(),
        ]
    } else {
        Vec::new()
    };
    let names: Vec<String> = flavor
        .classes
        .iter()
        .map(|c| {
            let how = if c.is_async { "async" } else { "blocking" };
            format!("`{}` ({how})", c.name)
        })
        .collect();
    let classes_line = match names.as_slice() {
        [one] => format!("{one} calls the operations of the API"),
        _ => format!("{} call the operations of the API", names.join(" and ")),
    };
    let doc = docs::docstring(&[
        format!("Client of {} {}.", info.title, info.version),
        String::new(),
        format!("{classes_line} {}", flavor.module_with),
        "Values are encoded and decoded by the models' codec; errors are `ClientError`s, and"
            .to_owned(),
        flavor.failures.to_owned(),
    ]);
    let uses_result = flags.result || plans.is_empty();
    let view = ClientView {
        pragmas,
        doc,
        imports: group_imports(&g.imports.borrow()),
        runtime_imports: group_imports(&runtime_imports),
        pep695: py.python >= PythonVersion::V312,
        schemes: g
            .schemes
            .iter()
            .map(|(id, s)| SchemeView {
                id: g.lit(id),
                kind: g.lit(s.kind),
                name: g.lit(&s.name),
            })
            .collect(),
        decoders: std::mem::take(&mut *g.decoders.borrow_mut()),
        uses_none: flags.none,
        uses_text: flags.text,
        uses_bytes: flags.bytes,
        uses_result,
        uses_headers: flags.headers,
        uses_read: flags.read,
        typed_dicts,
        item_decoders: std::mem::take(&mut *g.item_decoders.borrow_mut()),
        stream_sync: flags.stream_sync,
        stream_async: flags.stream_async,
        sse: flags.sse,
        lines: flags.lines,
        text_event: flags.text_event,
        json_event: flags.json_event,
        union_event: flags.union_event,
        streams,
        classes,
    };
    let client = cx.render(&format!("{}/client.py.jinja", flavor.templates), &view)?;
    out.add(format!("src/{package}/client.py"), client)?;
    out.add(
        format!("src/{package}/_transport_runtime.py"),
        cx.render(
            &format!("{}/_transport_runtime.py.jinja", flavor.templates),
            &view,
        )?,
    )?;
    for &(name, requirement) in flavor.dependencies {
        out.require_dependency(name, requirement)?;
    }
    Ok(())
}

struct Gen<'a> {
    cx: &'a EmitCtx<'a>,
    /// [`Flavor::templates`].
    templates: &'static str,
    ir: &'a Ir,
    /// Import lines (not of models).
    imports: RefCell<BTreeSet<String>>,
    /// Some code refers to `models.`.
    models: Cell<bool>,
    decoders: RefCell<Vec<DecoderView>>,
    /// The decoders of stream items (`def _item_0(data: bytes) -> ...`).
    item_decoders: RefCell<Vec<DecoderView>>,
    stream_io: &'a StreamIo,
    flags: RefCell<Flags>,
    /// Security scheme id -> how it is passed and sent.
    schemes: BTreeMap<String, SchemeInfo>,
}

impl Gen<'_> {
    fn lit(&self, s: &str) -> String {
        self.cx.naming().string_literal(s)
    }

    // -- schemes ----------------------------------------------------------------

    fn collect_schemes(&self, plans: &[OpPlan]) -> BTreeMap<String, SchemeInfo> {
        let names = scheme_names(self.ir, self.cx.naming(), plans);
        let mut out = BTreeMap::new();
        for s in &self.ir.security_schemes {
            let Some(key) = names.get(s.id.as_str()).cloned() else {
                continue;
            };
            let (kind, name, how) = match &s.kind {
                SecurityKind::ApiKey {
                    wire_name,
                    location,
                } => match location {
                    ApiKeyLocation::Header => (
                        "header",
                        wire_name.clone(),
                        format!("API key, sent in the `{wire_name}` header."),
                    ),
                    ApiKeyLocation::Query => (
                        "query",
                        wire_name.clone(),
                        format!("API key, sent in the `{wire_name}` query parameter."),
                    ),
                    ApiKeyLocation::Cookie => (
                        "cookie",
                        wire_name.clone(),
                        format!("API key, sent in the `{wire_name}` cookie."),
                    ),
                },
                SecurityKind::HttpBearer { .. } => (
                    "bearer",
                    String::new(),
                    "Bearer token (`Authorization` header).".to_owned(),
                ),
                SecurityKind::HttpBasic => (
                    "basic",
                    String::new(),
                    "HTTP basic authentication: `(user, password)`.".to_owned(),
                ),
                SecurityKind::OAuth2 { .. } => (
                    "bearer",
                    String::new(),
                    "OAuth 2.0 access token, sent as a bearer token. Obtain it yourself."
                        .to_owned(),
                ),
                SecurityKind::OpenIdConnect { .. } => (
                    "bearer",
                    String::new(),
                    "OpenID Connect access token, sent as a bearer token. Obtain it yourself."
                        .to_owned(),
                ),
                SecurityKind::MutualTls => (
                    "mtls",
                    String::new(),
                    "Mutual TLS: configure the client certificate on the injected HTTP client."
                        .to_owned(),
                ),
            };
            let doc = docs::paragraphs(&s.doc, &[how]);
            out.insert(
                s.id.to_string(),
                SchemeInfo {
                    key,
                    kind,
                    name,
                    doc,
                },
            );
        }
        out
    }

    /// The `Credentials` `TypedDict`, when some scheme takes a credential.
    fn credentials_dict(&self) -> Result<Option<String>> {
        let fields: Vec<FieldView> = self
            .schemes
            .values()
            .filter(|s| s.kind != "mtls")
            .map(|s| FieldView {
                name: s.key.clone(),
                ty: if s.kind == "basic" {
                    "tuple[str, str]".to_owned()
                } else {
                    "str".to_owned()
                },
                doc: docs::docstring(&s.doc),
            })
            .collect();
        if fields.is_empty() {
            return Ok(None);
        }
        let view = TypedDictView {
            name: "Credentials".to_owned(),
            total: false,
            doc: docs::docstring(&[
                "Credentials of the security schemes, as keyword arguments of the clients."
                    .to_owned(),
                String::new(),
                "Each operation uses the first of its security requirements whose schemes all have"
                    .to_owned(),
                "a credential here.".to_owned(),
            ]),
            fields,
        };
        Ok(Some(self.cx.render(
            &format!("{}/typed_dict.py.jinja", self.templates),
            &view,
        )?))
    }

    // -- types and snippets -----------------------------------------------------

    /// Writes `code` with models qualified (`list[Pet]` -> `list[models.Pet]`)
    /// and records `imports`.
    fn qualify(&self, code: &Code, imports: &[String]) -> String {
        self.imports.borrow_mut().extend(imports.iter().cloned());
        if !code.models().is_empty() {
            self.models.set(true);
        }
        code.render(&|_, name| format!("models.{name}"))
    }

    fn ty(&self, ty: &TypeRef) -> String {
        let e = self.cx.type_expr(ty);
        self.qualify(&e.code, &e.imports)
    }

    fn param_ty(&self, p: &Param) -> String {
        let e = self.cx.param_type_expr(p);
        self.qualify(&e.code, &e.imports)
    }

    fn snip(&self, s: &Snippet) -> String {
        self.qualify(&s.code, &s.imports)
    }

    /// `var` (of type `ty`) as text in `form`.
    fn text_of(&self, ty: &TypeRef, form: TextForm, var: &str) -> String {
        let codec = self.cx.codec();
        match form {
            TextForm::Text => self.snip(&codec.encode_text(self.cx, ty, var)),
            TextForm::Json => format!(
                "{}.decode()",
                self.snip(&codec.encode_json(self.cx, ty, var))
            ),
        }
    }

    fn json_of(&self, ty: &TypeRef, var: &str) -> String {
        self.snip(&self.cx.codec().encode_json(self.cx, ty, var))
    }

    // -- inputs -------------------------------------------------------------------

    /// The type of a body input (without the `None` of an optional body).
    fn body_ty(&self, m: &MethodPlan) -> String {
        match m.content.map(|c| &c.kind) {
            Some(BodyKind::Json { ty, nullable }) => {
                if *nullable {
                    self.ty(&TypeRef::nullable(ty.clone()))
                } else {
                    self.ty(ty)
                }
            }
            Some(BodyKind::Text) => "str".to_owned(),
            Some(BodyKind::Binary) | None => "bytes".to_owned(),
            Some(BodyKind::Multipart { id, .. } | BodyKind::FormUrlEncoded { id, .. }) => {
                id.as_ref().map_or_else(
                    || "None".to_owned(),
                    |id| self.ty(&TypeRef::Named { id: id.clone() }),
                )
            }
        }
    }

    /// `true` when the body is a JSON value that may be `null` (`None` is
    /// sent as `null` when the body is required).
    fn body_nullable(m: &MethodPlan) -> bool {
        matches!(
            m.content.map(|c| &c.kind),
            Some(BodyKind::Json { nullable: true, .. })
        )
    }

    /// The value may be `None` for this input.
    fn optional(m: &MethodPlan, input: &InputPlan) -> bool {
        match input.source {
            Source::Param(p) => !p.presence.is_required() || p.nullable,
            Source::Part(p) => !p.presence.is_required() || p.nullable,
            Source::Body => !input.required || Self::body_nullable(m),
        }
    }

    /// The annotation of an input (`None` included when it may be absent).
    fn input_ty(&self, m: &MethodPlan, input: &InputPlan) -> String {
        let (base, optional) = match input.source {
            Source::Param(p) => (self.param_ty(p), Self::optional(m, input)),
            Source::Part(p) => {
                let (item, array) = part_item(p);
                let item = if is_bytes(item) {
                    "FilePart".to_owned()
                } else {
                    self.ty(item)
                };
                let base = if array { format!("list[{item}]") } else { item };
                (base, Self::optional(m, input))
            }
            // A nullable JSON body's type already has `None`.
            Source::Body => (self.body_ty(m), !input.required && !Self::body_nullable(m)),
        };
        if optional {
            format!("{base} | None")
        } else {
            base
        }
    }

    fn input_doc(&self, op: &Operation, m: &MethodPlan, input: &InputPlan) -> Vec<String> {
        match input.source {
            Source::Param(p) => {
                let mut notes = vec![if p.wire_name == input.name {
                    format!("{} parameter", location(p))
                } else {
                    format!("{} parameter {}", location(p), docs::code(&p.wire_name))
                }];
                notes.extend(docs::constraint_notes(&input.name, &p.constraints));
                if let Some(d) = &p.default {
                    notes.push(docs::server_default(d));
                }
                if p.deprecated {
                    notes.push("deprecated in the API description".to_owned());
                }
                docs::compact(&p.doc, &notes)
            }
            Source::Part(p) => {
                docs::compact(&p.doc, &[format!("body part {}", docs::code(&p.wire_name))])
            }
            Source::Body => {
                let mut lines = vec![match m.content {
                    Some(c) => format!("The request body (`{}`).", c.content_type),
                    None => "The request body.".to_owned(),
                }];
                if let Some(b) = &op.body {
                    lines.extend(docs::paragraphs(&b.doc, &[]));
                }
                lines
            }
        }
    }

    /// How an input is read in the method body.
    fn access(m: &MethodPlan, input: &InputPlan, lit: &str) -> Access {
        let optional = Self::optional(m, input);
        let dict = match &m.mode {
            Mode::Params(_) => "params",
            Mode::Args(_) => "args",
            Mode::Explicit => "",
        };
        if !m.in_dict(input) {
            return Access::plain(&input.name, optional);
        }
        let getter = if input.required {
            format!("{dict}[{lit}]")
        } else {
            format!("{dict}.get({lit})")
        };
        if optional {
            Access {
                test: format!("({} := {getter})", input.name),
                value: input.name.clone(),
                raw: getter,
                optional,
            }
        } else {
            Access::plain(&getter, false)
        }
    }

    /// The `TypedDict` of a method that takes `**params` / `**args`.
    fn typed_dict(&self, plan: &OpPlan, m: &MethodPlan) -> Result<Option<String>> {
        let (name, what) = match &m.mode {
            Mode::Explicit => return Ok(None),
            Mode::Params(n) => (n, "Optional arguments"),
            Mode::Args(n) => (n, "Arguments"),
        };
        let fields = m
            .inputs
            .iter()
            .filter(|i| m.in_dict(i))
            .map(|i| {
                let ty = self.input_ty(m, i);
                FieldView {
                    name: i.name.clone(),
                    ty: if i.required {
                        ty
                    } else {
                        format!("typing.NotRequired[{ty}]")
                    },
                    doc: docs::docstring(&self.input_doc(plan.op, m, i)),
                }
            })
            .collect();
        let method = if plan.op.id == m.name {
            format!("`{}`", m.name)
        } else {
            format!("`{}` (operation `{}`)", m.name, plan.op.id)
        };
        let view = TypedDictView {
            name: name.clone(),
            total: true,
            doc: docs::docstring(&[format!("{what} of {method}, as keyword arguments.")]),
            fields,
        };
        Ok(Some(self.cx.render(
            &format!("{}/typed_dict.py.jinja", self.templates),
            &view,
        )?))
    }

    // -- one method ---------------------------------------------------------------

    fn signature(&self, m: &MethodPlan) -> Vec<String> {
        let mut positional = Vec::new();
        let mut keyword = Vec::new();
        for i in &m.inputs {
            if m.in_dict(i) {
                continue;
            }
            let ty = self.input_ty(m, i);
            if !i.required {
                keyword.push(format!("{}: {ty} = None", i.name));
            } else if ty.split(" | ").any(|t| t == "bool") {
                // ruff FBT001: no boolean positional arguments.
                keyword.push(format!("{}: {ty}", i.name));
            } else {
                positional.push(format!("{}: {ty}", i.name));
            }
        }
        // Every method takes the per-call settings last among the keywords.
        keyword.push("request_options: RequestOptions | None = None".to_owned());
        let mut args = positional;
        args.push("*".to_owned());
        args.extend(keyword);
        match &m.mode {
            Mode::Explicit => {}
            Mode::Params(n) => args.push(format!("**params: typing.Unpack[{n}]")),
            Mode::Args(n) => args.push(format!("**args: typing.Unpack[{n}]")),
        }
        args
    }

    /// One method: `r` is its responses, `stream_of` the name of the stream
    /// alternative when this is one (it then has that name).
    fn method(
        &self,
        plan: &OpPlan,
        m: &MethodPlan,
        r: &ResponsePlan,
        stream_of: Option<&str>,
        is_async: bool,
    ) -> Result<String> {
        let op = plan.op;
        let mut body = vec![format!(
            "request = _Request({}, {})",
            self.lit(op.method.as_http()),
            self.lit(op.id.as_str())
        )];
        body.extend(self.path_lines(op, m));
        for i in &m.inputs {
            if let Source::Param(p) = i.source
                && p.location != ParamLocation::Path
            {
                body.push(self.param_line(m, i, p));
            }
        }
        body.extend(self.auth_line(op));
        body.extend(self.body_lines(m));

        // Responses.
        let mut stream = Vec::new();
        let (ok, errors, ret, handler) = if let Some(sp) = &r.stream {
            if let Some(accept) = &r.accept {
                body.insert(
                    1,
                    format!("request.header(\"Accept\", {})", self.lit(accept)),
                );
            }
            let errors = table(
                r.errors
                    .iter()
                    .map(|i| (status_key(i.status), self.decoder(&i.payload))),
            );
            let (ret, lines) = self.stream_tail(sp, &errors, is_async);
            stream = lines;
            (String::new(), errors, ret, "_result")
        } else {
            self.flags.borrow_mut().result = true;
            let ok = if r.success.is_empty() {
                self.flags.borrow_mut().none = true;
                "{\"2XX\": _none}".to_owned()
            } else {
                table(
                    r.success
                        .iter()
                        .map(|i| (status_key(i.status), self.decoder(&i.payload))),
                )
            };
            let errors = table(
                r.errors
                    .iter()
                    .map(|i| (status_key(i.status), self.decoder(&i.payload))),
            );
            let inner = self.result_ty(r);
            let (ret, handler) = if r.headers {
                self.flags.borrow_mut().headers = true;
                (format!("ApiResponse[{inner}]"), "_response")
            } else {
                (inner, "_result")
            };
            (ok, errors, ret, handler)
        };

        // Docs and decorators.
        // The method and path, unless the summary is just that.
        let route = format!("{} {}", op.method.as_http(), op.path.template);
        let mut extra = Vec::new();
        if op.doc.summary.as_deref() != Some(route.as_str()) {
            extra.push(format!("`{route}`"));
        }
        if let Some(sp) = &r.stream {
            extra.push(self.stream_doc(op, sp, stream_of.is_some(), &m.name));
        }
        if let Some(c) = m.content
            && plan.methods.len() > 1
        {
            extra.push(format!("Sends the body as `{}`.", c.content_type));
        }
        // Google-style `Args:` for the arguments of the signature; the keys
        // of a `TypedDict` are documented on it.
        let mut args_doc = Vec::new();
        for i in m.inputs.iter().filter(|i| !m.in_dict(i)) {
            let lines: Vec<String> = self
                .input_doc(op, m, i)
                .into_iter()
                .filter(|l| !l.is_empty())
                .collect();
            for (n, line) in lines.iter().enumerate() {
                args_doc.push(if n == 0 {
                    format!("    {}: {line}", i.name)
                } else {
                    format!("        {line}")
                });
            }
        }
        args_doc.push(
            "    request_options: Headers and timeout of this call; see `RequestOptions`."
                .to_owned(),
        );
        args_doc.insert(0, "Args:".to_owned());
        extra.push(args_doc.join("\n"));
        match &m.mode {
            Mode::Explicit => {}
            Mode::Params(n) => extra.push(format!(
                "The optional arguments are keywords, the keys of `{n}`."
            )),
            Mode::Args(n) => extra.push(format!("The arguments are keywords, the keys of `{n}`.")),
        }
        let mut decorators = Vec::new();
        if op.deprecated {
            self.flags.borrow_mut().deprecated_ops = true;
            decorators.push(format!(
                "typing_extensions.deprecated({})",
                self.lit(DEPRECATED_OPERATION)
            ));
        }
        let view = OperationView {
            is_async,
            decorators,
            name: stream_of.map_or_else(|| m.name.clone(), str::to_owned),
            args: self.signature(m),
            ret,
            doc: docs::docstring(&docs::paragraphs(&op.doc, &extra)),
            body,
            handler,
            ok,
            errors,
            stream,
        };
        self.cx
            .render(&format!("{}/operation.py.jinja", self.templates), &view)
    }

    /// What a streaming method's docstring says about the handle.
    fn stream_doc(&self, op: &Operation, sp: &StreamPayload, alt: bool, primary: &str) -> String {
        let mut text = String::new();
        if alt {
            text.push_str(&format!(
                "The streaming alternative of `{primary}`: it sends `Accept: {}` and returns the \
                 stream instead of the JSON body.",
                sp.content_type
            ));
            if op.body.is_some() {
                text.push_str(" Set `stream` in the body if the server needs it.");
            }
            text.push_str("\n\n");
        }
        text.push_str("The stream has `status_code` and `headers` (a case-insensitive mapping)");
        if sp.kind == StreamKind::Sse {
            text.push_str(", `last_event_id` and `retry` (milliseconds; both `None` until the server sets them)");
        }
        text.push('.');
        let mut declared: Vec<&str> = op
            .responses
            .iter()
            .filter(|r| r.status.is_success())
            .flat_map(|r| r.headers.iter().map(|h| h.wire_name.as_str()))
            .collect();
        declared.sort_unstable();
        declared.dedup();
        if !declared.is_empty() {
            let list: Vec<String> = declared.iter().map(|h| format!("`{h}`")).collect();
            text.push_str(&format!(
                " The response declares the headers {}.",
                list.join(", ")
            ));
        }
        if sp.kind == StreamKind::Sse {
            text.push_str(
                " To resume after a broken connection, call again with \
                 `request_options={\"headers\": {\"Last-Event-ID\": stream.last_event_id}}`.",
            );
        }
        text
    }

    /// The return type of a streaming method and the statements that open
    /// and wrap the response.
    fn stream_tail(
        &self,
        sp: &StreamPayload,
        errors: &str,
        is_async: bool,
    ) -> (String, Vec<String>) {
        let io = self.stream_io;
        let mut flags = self.flags.borrow_mut();
        if is_async {
            flags.stream_async = true;
        } else {
            flags.stream_sync = true;
        }
        let sse = sp.kind == StreamKind::Sse;
        if sse {
            flags.sse = true;
        } else {
            flags.lines = true;
        }
        drop(flags);
        let item = sp.item_type();
        let item_ty = item
            .as_ref()
            .map_or_else(|| "str".to_owned(), |t| self.ty(t));
        let decoder = match (&item, sse) {
            (_, false) | (Some(_), true) => {
                let name = self.item_decoder(item.as_ref(), &item_ty);
                match (sse, sp.by_event()) {
                    (false, _) => format!("_LinesDecoder({name})"),
                    (true, false) => {
                        self.flags.borrow_mut().json_event = true;
                        format!("_SseDecoder(_json_event({name}))")
                    }
                    (true, true) => {
                        self.flags.borrow_mut().union_event = true;
                        let kinds = event_decl_table(&sp.events)
                            .into_iter()
                            .map(|(wire, kind)| (self.lit(&wire), self.lit(kind)));
                        format!("_SseDecoder(_union_event({}, {name}))", table(kinds))
                    }
                }
            }
            (None, true) => {
                self.flags.borrow_mut().text_event = true;
                "_SseDecoder(_text_event)".to_owned()
            }
        };
        let class = match (sse, is_async) {
            (true, false) => "EventStream",
            (true, true) => "AsyncEventStream",
            (false, false) => "JsonLines",
            (false, true) => "AsyncJsonLines",
        };
        let ret = format!("{class}[{item_ty}]");
        let (open, chunks, close) = if is_async {
            (
                format!(
                    "response = await {}(await self._open(request, request_options), {errors})",
                    io.acheck
                ),
                io.achunks,
                io.aclose,
            )
        } else {
            (
                format!("response = _check(self._open(request, request_options), {errors})"),
                io.chunks,
                io.close,
            )
        };
        (
            ret,
            vec![
                open,
                format!(
                    "return {class}(response.{status}, response.headers, {chunks}, {decoder}, {close})",
                    status = io.status
                ),
            ],
        )
    }

    /// The function decoding the JSON text of one stream item.
    fn item_decoder(&self, item: Option<&TypeRef>, ty: &str) -> String {
        if let Some(d) = self
            .item_decoders
            .borrow()
            .iter()
            .find(|d| d.ty == ty || (ty == "typing.Any" && d.ty == "object"))
        {
            return d.name.clone();
        }
        let expr = item.map_or_else(String::new, |t| {
            self.snip(&self.cx.codec().decode_json(self.cx, t, "data"))
        });
        let mut decoders = self.item_decoders.borrow_mut();
        let name = format!("_item_{}", decoders.len());
        decoders.push(DecoderView {
            name: name.clone(),
            // ruff ANN401: `object` stands in for `Any` in a signature.
            ty: if ty == "typing.Any" { "object" } else { ty }.to_owned(),
            expr,
        });
        name
    }

    /// The return type: the union of the success bodies (`None` last).
    fn result_ty(&self, r: &ResponsePlan) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut none = r.success.is_empty();
        for item in &r.success {
            match &item.payload {
                Payload::None => none = true,
                Payload::Json { ty, nullable } => {
                    parts.push(self.ty(ty));
                    none |= *nullable;
                }
                Payload::Text => parts.push("str".to_owned()),
                Payload::Bytes | Payload::Stream(_) => parts.push("bytes".to_owned()),
            }
        }
        let mut seen = BTreeSet::new();
        parts.retain(|p| seen.insert(p.clone()));
        if none {
            parts.push("None".to_owned());
        }
        parts.join(" | ")
    }

    /// The decoder function of a response payload.
    fn decoder(&self, p: &Payload) -> String {
        match p {
            Payload::None => {
                self.flags.borrow_mut().none = true;
                "_none".to_owned()
            }
            Payload::Text => {
                self.flags.borrow_mut().text = true;
                "_text".to_owned()
            }
            Payload::Bytes | Payload::Stream(_) => {
                self.flags.borrow_mut().bytes = true;
                "_bytes".to_owned()
            }
            Payload::Json { ty, nullable } => {
                let full = if *nullable {
                    TypeRef::nullable((*ty).clone())
                } else {
                    (*ty).clone()
                };
                let ty = self.ty(&full);
                if let Some(d) = self.decoders.borrow().iter().find(|d| d.ty == ty) {
                    return d.name.clone();
                }
                let expr = self.snip(&self.cx.codec().decode_json(
                    self.cx,
                    &full,
                    "response.content",
                ));
                let mut decoders = self.decoders.borrow_mut();
                let name = format!("_decode_{}", decoders.len());
                decoders.push(DecoderView {
                    name: name.clone(),
                    ty,
                    expr,
                });
                name
            }
        }
    }

    // -- authentication -----------------------------------------------------------

    fn auth_line(&self, op: &Operation) -> Option<String> {
        let anonymous = op.security.iter().any(|r| r.schemes.is_empty());
        let alternatives: Vec<String> = op
            .security
            .iter()
            .filter(|r| !r.schemes.is_empty())
            .map(|r| {
                let ids: Vec<String> = r
                    .schemes
                    .iter()
                    .map(|s| self.lit(s.scheme.as_str()))
                    .collect();
                format!("[{}]", ids.join(", "))
            })
            .collect();
        if alternatives.is_empty() {
            return None;
        }
        Some(format!(
            "request.authenticate(self._credentials, [{}], anonymous={})",
            alternatives.join(", "),
            if anonymous { "True" } else { "False" }
        ))
    }

    // -- parameters ---------------------------------------------------------------

    fn path_lines(&self, op: &Operation, m: &MethodPlan) -> Vec<String> {
        let mut lines = Vec::new();
        let mut literal = String::new();
        for seg in &op.path.segments {
            match seg {
                PathSegment::Literal { value } => literal.push_str(value),
                PathSegment::Param { wire_name } => {
                    let found = m.inputs.iter().find_map(|i| match i.source {
                        Source::Param(p) if geirs_plugin::client::is_path_param(p, wire_name) => {
                            Some((i, p))
                        }
                        _ => None,
                    });
                    if let Some((input, p)) = found {
                        if !literal.is_empty() {
                            lines.push(format!("request.literal({})", self.lit(&literal)));
                            literal.clear();
                        }
                        lines.push(self.param_line(m, input, p));
                    }
                }
            }
        }
        if !literal.is_empty() {
            lines.push(format!("request.literal({})", self.lit(&literal)));
        }
        lines
    }

    fn param_line(&self, m: &MethodPlan, input: &InputPlan, p: &Param) -> String {
        let a = Self::access(m, input, &self.lit(&input.name));
        let wire = self.lit(&p.wire_name);
        let enc = param_encoding(self.ir, p);
        let style = enc
            .args
            .style
            .map_or(String::new(), |s| self.lit(style_name(s)));
        let explode = py_bool(enc.args.explode.unwrap_or_default());
        let reserved = if enc.args.allow_reserved == Some(true) {
            ", allow_reserved=True"
        } else {
            ""
        };
        match enc.value {
            ValueEncoding::Text(form) => {
                let text = a.wrap(|v| self.text_of(&p.ty, form, v));
                match enc.location {
                    ParamLocation::Path => format!("request.path_scalar({wire}, {text}, {style})"),
                    ParamLocation::Query => {
                        format!("request.query_scalar({wire}, {text}{reserved})")
                    }
                    ParamLocation::Header => format!("request.header({wire}, {text})"),
                    ParamLocation::Cookie => format!("request.cookie({wire}, {text})"),
                }
            }
            ValueEncoding::Items {
                item,
                skip_null,
                form,
                ..
            } => {
                let filter = if skip_null {
                    " if item is not None"
                } else {
                    ""
                };
                let items = a.wrap(|v| {
                    format!(
                        "[{} for item in {v}{filter}]",
                        self.text_of(item, form, "item")
                    )
                });
                match enc.location {
                    ParamLocation::Path => {
                        format!("request.path_array({wire}, {items}, {style}, explode={explode})")
                    }
                    ParamLocation::Query => format!(
                        "request.query_array({wire}, {items}, {style}, explode={explode}{reserved})"
                    ),
                    ParamLocation::Header => format!("request.header_array({wire}, {items})"),
                    ParamLocation::Cookie => {
                        format!("request.cookie_array({wire}, {items}, explode={explode})")
                    }
                }
            }
            ValueEncoding::Pairs => {
                let data = a.wrap(|v| self.json_of(&p.ty, v));
                match enc.location {
                    ParamLocation::Path => {
                        format!("request.path_object({wire}, {data}, {style}, explode={explode})")
                    }
                    ParamLocation::Query => format!(
                        "request.query_object({wire}, {data}, {style}, explode={explode}{reserved})"
                    ),
                    ParamLocation::Header => {
                        format!("request.header_object({wire}, {data}, explode={explode})")
                    }
                    ParamLocation::Cookie => {
                        format!("request.cookie_object({wire}, {data}, explode={explode})")
                    }
                }
            }
        }
    }

    // -- request body -------------------------------------------------------------

    fn body_lines(&self, m: &MethodPlan) -> Vec<String> {
        let Some(content) = m.content else {
            return Vec::new();
        };
        let ct = content.content_type.trim();
        let codec = self.cx.codec();
        let body_input = m.inputs.iter().find(|i| matches!(i.source, Source::Body));
        let mut inner: Vec<String> = Vec::new();
        let access = body_input.map(|i| Self::access(m, i, &self.lit(&i.name)));
        // An optional body is sent only when given: the statements go in an
        // `if` that binds it. A required one may still be `None` (a nullable
        // JSON body, sent as `null`).
        let absent = body_input.is_some_and(|i| !i.required);
        let value = match &access {
            Some(a) if absent => a.value.clone(),
            Some(a) => a.raw.clone(),
            None => String::new(),
        };
        match &content.kind {
            BodyKind::Json { ty, nullable } => {
                let full = if *nullable {
                    TypeRef::nullable(ty.clone())
                } else {
                    ty.clone()
                };
                if let Some(v) = codec.validate(self.cx, &full, &value) {
                    inner.push(self.snip(&v));
                }
                let media = if ct.contains('*') {
                    codec.json_media_type()
                } else {
                    ct
                };
                inner.push(format!(
                    "request.body({}, {})",
                    self.json_of(&full, &value),
                    self.lit(media)
                ));
            }
            BodyKind::Text => {
                let media = if ct.contains('*') { "text/plain" } else { ct };
                inner.push(format!(
                    "request.body({value}.encode(), {})",
                    self.lit(media)
                ));
            }
            BodyKind::Binary => {
                let media = if ct.contains('*') {
                    "application/octet-stream"
                } else {
                    ct
                };
                inner.push(format!("request.body({value}, {})", self.lit(media)));
            }
            BodyKind::Multipart { id, parts } => {
                inner.extend(self.part_lines(m, parts, id.as_ref(), &value, true));
            }
            BodyKind::FormUrlEncoded { id, parts: fields } => {
                inner.extend(self.part_lines(m, fields, id.as_ref(), &value, false));
            }
        }
        let Some(a) = access.filter(|_| absent) else {
            return inner;
        };
        let mut lines = vec![format!("if {} is not None:", a.test)];
        lines.extend(inner.into_iter().map(|l| format!("    {l}")));
        lines
    }

    /// One statement per part of a multipart (`multipart`) or urlencoded
    /// body. `form` is the form model's variable when there is a model.
    fn part_lines(
        &self,
        m: &MethodPlan,
        parts: &[FormPart],
        schema: Option<&geirs_core::TypeId>,
        form: &str,
        multipart: bool,
    ) -> Vec<String> {
        let codec = self.cx.codec();
        let mut lines = Vec::new();
        for part in parts {
            let wire = self.lit(&part.wire_name);
            let (item, array) = part_item(part);
            let a = match schema {
                Some(id) => {
                    let expr = self.snip(&codec.form_field(self.cx, id, part, form));
                    Access::plain(&expr, self.field_optional(id, part))
                }
                None => {
                    let Some(input) = m.inputs.iter().find(
                        |i| matches!(i.source, Source::Part(p) if p.wire_name == part.wire_name),
                    ) else {
                        continue;
                    };
                    Self::access(m, input, &self.lit(&input.name))
                }
            };
            if schema.is_none() && is_bytes(item) {
                // The transport's own file type.
                let ct = self.lit(
                    part.content_type
                        .as_deref()
                        .unwrap_or("application/octet-stream"),
                );
                let raw = &a.raw;
                lines.push(match (multipart, array) {
                    (true, false) => format!("request.file_part({wire}, {raw}, {ct})"),
                    (true, true) => format!("request.file_parts({wire}, {raw}, {ct})"),
                    (false, false) => format!("request.file_field({wire}, {raw})"),
                    (false, true) => {
                        self.flags.borrow_mut().read = true;
                        format!(
                        "request.field_list({wire}, {})",
                        a.wrap(|v| format!(
                            "[_read(item[1] if isinstance(item, tuple) else item).decode(errors=\"replace\") for item in {v}]"
                        ))
                    )
                    }
                });
                continue;
            }
            let probe = codec.form_part(self.cx, part, "item");
            let ct = probe.content_type.clone();
            let file_ct = self.lit(ct.as_deref().unwrap_or("application/octet-stream"));
            let text_ct = ct
                .as_deref()
                .map_or_else(|| "None".to_owned(), |c| self.lit(c));
            let json_ct = self.lit(ct.as_deref().unwrap_or_else(|| codec.json_media_type()));
            if array {
                let code = self.snip(&probe.value);
                let list = |suffix: &str| a.wrap(|v| format!("[{code}{suffix} for item in {v}]"));
                lines.push(match (probe.kind, multipart) {
                    (PartKind::File, true) => {
                        format!("request.upload_parts({wire}, {}, {file_ct})", list(""))
                    }
                    (PartKind::Text, true) => {
                        format!("request.text_parts({wire}, {}, {text_ct})", list(""))
                    }
                    (PartKind::Json, true) => {
                        format!("request.json_parts({wire}, {}, {json_ct})", list(""))
                    }
                    (PartKind::File, false) => {
                        self.flags.borrow_mut().read = true;
                        format!(
                            "request.field_list({wire}, {})",
                            a.wrap(|v| format!(
                                "[_read({code}.content).decode(errors=\"replace\") for item in {v}]"
                            ))
                        )
                    }
                    (PartKind::Text, false) => format!("request.field_list({wire}, {})", list("")),
                    (PartKind::Json, false) => {
                        format!("request.field_list({wire}, {})", list(".decode()"))
                    }
                });
                continue;
            }
            let value = |v: &str| self.snip(&codec.form_part(self.cx, part, v).value);
            lines.push(match (probe.kind, multipart) {
                (PartKind::File, true) => {
                    format!("request.upload_part({wire}, {}, {file_ct})", a.wrap(value))
                }
                (PartKind::Text, true) => {
                    format!("request.text_part({wire}, {}, {text_ct})", a.wrap(value))
                }
                (PartKind::Json, true) => {
                    format!("request.json_part({wire}, {}, {json_ct})", a.wrap(value))
                }
                (PartKind::File, false) => {
                    format!("request.upload_field({wire}, {})", a.wrap(value))
                }
                (PartKind::Text, false) => format!("request.field({wire}, {})", a.wrap(value)),
                (PartKind::Json, false) => format!(
                    "request.field({wire}, {})",
                    a.wrap(|v| format!("{}.decode()", value(v)))
                ),
            });
        }
        lines
    }

    /// `true` when the form model's field for `part` may be `None`.
    fn field_optional(&self, id: &geirs_core::TypeId, part: &FormPart) -> bool {
        match self.ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Struct(s)) => s
                .fields
                .iter()
                .find(|f| f.wire_name == part.wire_name)
                .is_none_or(|f| f.presence != Presence::Required || f.nullable),
            _ => !part.presence.is_required() || part.nullable,
        }
    }
}

fn location(p: &Param) -> &'static str {
    match p.location {
        ParamLocation::Path => "path",
        ParamLocation::Query => "query",
        ParamLocation::Header => "header",
        ParamLocation::Cookie => "cookie",
    }
}

fn style_name(style: ParamStyle) -> &'static str {
    match style {
        ParamStyle::Simple => "simple",
        ParamStyle::Label => "label",
        ParamStyle::Matrix => "matrix",
        ParamStyle::Form => "form",
        ParamStyle::SpaceDelimited => "spaceDelimited",
        ParamStyle::PipeDelimited => "pipeDelimited",
        ParamStyle::DeepObject => "deepObject",
    }
}

fn py_bool(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}

fn status_key(status: StatusCode) -> String {
    match status {
        StatusCode::Code { code } => code.to_string(),
        StatusCode::Range { first_digit: class } => format!("\"{class}XX\""),
        StatusCode::Default => "\"default\"".to_owned(),
    }
}

/// A dict literal of `key: value` entries.
fn table(entries: impl Iterator<Item = (String, String)>) -> String {
    let items: Vec<String> = entries.map(|(k, v)| format!("{k}: {v}")).collect();
    format!("{{{}}}", items.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_keys_and_tables() {
        assert_eq!(status_key(StatusCode::Code { code: 204 }), "204");
        assert_eq!(status_key(StatusCode::Range { first_digit: 4 }), "\"4XX\"");
        assert_eq!(status_key(StatusCode::Default), "\"default\"");
        assert_eq!(
            table([("200".to_owned(), "_none".to_owned())].into_iter()),
            "{200: _none}"
        );
        assert_eq!(table(std::iter::empty()), "{}");
    }
}
