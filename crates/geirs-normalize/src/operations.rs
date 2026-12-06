//! Operations, parameters, bodies, responses and security schemes.
//!
//! Schemas met here go through the same passes 2–5 as component schemas
//! ([`lower::lower_use`]), with hoisting names rooted at the operation name
//! (`<Op>Request`, `<Op><Status>Response`, `<Op><Param>`).

use std::collections::HashSet;

use geirs_core::diag::codes;
use geirs_core::{
    ApiKeyLocation, BodyContent, BodyKind, Doc, FormPart, HttpMethod, Name, OAuthFlow, Operation,
    OperationId, Param, ParamLocation, ParamStyle, PathSegment, PathTemplate, Presence,
    RequestBody, Response, ResponseContent, ResponseHeader, ResponseKind, SchemeId, SchemeUse,
    SecurityKind, SecurityRequirement, SecurityScheme, Server, ServerVariable, StatusCode, TypeId,
    TypeRef,
};
use geirs_openapi::{self as oa, Document, Schema, SchemaType};

use crate::allof;
use crate::context::Ctx;
use crate::hoist::{ScopeNames, join, words};
use crate::lower;
use crate::nullable::fold;
use crate::resolve;
use crate::stream;

/// How a media type is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Json,
    Multipart,
    Form,
    Text,
    Binary,
}

/// Classifies a content type (case-insensitive, parameters ignored).
pub(crate) fn media_kind(content_type: &str) -> MediaKind {
    let ct = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if ct == "application/json" || ct.ends_with("+json") || ct == "text/json" {
        MediaKind::Json
    } else if ct.starts_with("multipart/") {
        MediaKind::Multipart
    } else if ct == "application/x-www-form-urlencoded" {
        MediaKind::Form
    } else if ct.starts_with("text/") {
        MediaKind::Text
    } else {
        MediaKind::Binary
    }
}

pub(crate) fn lower_servers(servers: &[oa::Server]) -> Vec<Server> {
    servers
        .iter()
        .map(|s| Server {
            url: s.url.clone(),
            description: s.description.clone(),
            variables: s
                .variables
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        ServerVariable {
                            default: v.default.clone(),
                            values: v.values.clone(),
                            description: v.description.clone(),
                        },
                    )
                })
                .collect(),
        })
        .collect()
}

/// Lowers every operation, in spec order.
pub(crate) fn lower_operations(ctx: &mut Ctx<'_>) -> Vec<Operation> {
    let doc: &Document = ctx.doc;
    let mut out = Vec::new();
    let mut ids: HashSet<String> = HashSet::new();
    let mut op_names = ScopeNames::default();
    for (path, item) in &doc.paths {
        for (method, op) in &item.operations {
            if op
                .extensions
                .get("x-geirs-ignore")
                .and_then(|v| v.as_bool())
                == Some(true)
            {
                ctx.diags.emit(
                    codes::I_IGNORE_APPLIED,
                    &op.pointer,
                    format!(
                        "operation `{} {path}` is ignored (`x-geirs-ignore`)",
                        method.to_uppercase()
                    ),
                );
                continue;
            }
            let Some(m) = HttpMethod::parse(method) else {
                continue;
            };
            let id = match &op.operation_id {
                Some(id) => id.clone(),
                None => {
                    let id = format!("{method}_{}", Name::new(path.as_str()).words.join("_"));
                    ctx.diags.emit(
                        codes::I_OPERATION_ID_SYNTHESIZED,
                        &op.pointer,
                        format!("operation has no `operationId`; using `{id}`"),
                    );
                    id
                }
            };
            if !ids.insert(id.clone()) {
                ctx.diags.emit(
                    codes::E_OPERATION_ID_DUPLICATE,
                    &op.pointer,
                    format!("`operationId` `{id}` is used by more than one operation"),
                );
                continue;
            }
            let name = op_names.unique(
                Name::for_value(id.as_str()),
                &op.pointer,
                "operation",
                &mut ctx.diags,
            );
            let op_words = name.words.clone();
            let path_template = parse_template(path);
            let params = lower_params(ctx, item, op, &path_template, &op_words);
            let body = op
                .request_body
                .as_ref()
                .map(|b| lower_body(ctx, b, &op_words));
            let responses = op
                .responses
                .iter()
                .filter_map(|(status, r)| lower_response(ctx, status, r, &op_words))
                .collect::<Vec<_>>();
            check_stream_responses(ctx, &responses, &op.pointer);
            let security = lower_requirements(ctx, op.security.as_ref().or(doc.security.as_ref()));
            let mut servers = lower_servers(&op.servers);
            if servers.is_empty() {
                servers = lower_servers(&item.servers);
            }
            out.push(Operation {
                id: OperationId::new(id),
                name,
                tags: op.tags.clone(),
                method: m,
                path: path_template,
                servers,
                params,
                body,
                responses,
                security,
                doc: Doc {
                    summary: op.summary.clone(),
                    description: op.description.clone(),
                    examples: Vec::new(),
                },
                deprecated: op.deprecated,
                source: op.pointer.clone(),
            });
        }
    }
    out
}

/// Splits `/a/{id}/b` into literal and parameter segments.
pub(crate) fn parse_template(path: &str) -> PathTemplate {
    let mut segments = Vec::new();
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        if start > 0 {
            segments.push(PathSegment::Literal {
                value: rest[..start].to_owned(),
            });
        }
        segments.push(PathSegment::Param {
            wire_name: rest[start + 1..start + len].to_owned(),
        });
        rest = &rest[start + len + 1..];
    }
    if !rest.is_empty() {
        segments.push(PathSegment::Literal {
            value: rest.to_owned(),
        });
    }
    PathTemplate {
        template: path.to_owned(),
        segments,
    }
}

fn lower_params(
    ctx: &mut Ctx<'_>,
    item: &oa::PathItem,
    op: &oa::Operation,
    template: &PathTemplate,
    op_words: &[String],
) -> Vec<Param> {
    // Operation parameters override path-item ones by (name, location).
    let mut merged: Vec<&oa::Parameter> = Vec::new();
    for p in item.parameters.iter().chain(&op.parameters) {
        if let Some(pos) = merged
            .iter()
            .position(|q| q.name == p.name && q.location == p.location)
        {
            merged[pos] = p;
        } else {
            merged.push(p);
        }
    }
    let mut scope = ScopeNames::default();
    let mut params = Vec::new();
    for p in merged {
        if let Some(param) = lower_param(ctx, p, op_words, &mut scope) {
            params.push(param);
        }
    }
    // Template variables and path parameters must match.
    let template_vars: Vec<&str> = template
        .segments
        .iter()
        .filter_map(|s| match s {
            PathSegment::Param { wire_name } => Some(wire_name.as_str()),
            PathSegment::Literal { .. } => None,
        })
        .collect();
    for var in &template_vars {
        if !params
            .iter()
            .any(|p| p.location == ParamLocation::Path && p.wire_name == *var)
        {
            ctx.diags.emit(
                codes::E_PATH_PARAM_MISSING,
                &op.pointer,
                format!("path template variable `{{{var}}}` has no matching `in: path` parameter"),
            );
        }
    }
    for p in &params {
        if p.location == ParamLocation::Path && !template_vars.contains(&p.wire_name.as_str()) {
            ctx.diags.emit(
                codes::E_PATH_PARAM_MISSING,
                &p.source,
                format!(
                    "path parameter `{}` does not appear in the path template",
                    p.wire_name
                ),
            );
        }
    }
    // Path parameters first, in template order; then the rest in spec order.
    let mut ordered: Vec<Param> = Vec::with_capacity(params.len());
    for var in &template_vars {
        if let Some(pos) = params
            .iter()
            .position(|p| p.location == ParamLocation::Path && p.wire_name == *var)
        {
            ordered.push(params.remove(pos));
        }
    }
    ordered.extend(params);
    ordered
}

fn lower_param(
    ctx: &mut Ctx<'_>,
    p: &oa::Parameter,
    op_words: &[String],
    scope: &mut ScopeNames,
) -> Option<Param> {
    let location = match p.location.as_str() {
        "path" => ParamLocation::Path,
        "query" => ParamLocation::Query,
        "header" => ParamLocation::Header,
        _ => ParamLocation::Cookie,
    };
    if p.extensions.get("x-geirs-ignore").and_then(|v| v.as_bool()) == Some(true) {
        if location == ParamLocation::Path || p.required {
            ctx.diags.emit(
                codes::E_IGNORE_INVALID,
                &p.pointer,
                format!("required parameter `{}` cannot be ignored", p.name),
            );
        } else {
            ctx.diags.emit(
                codes::I_IGNORE_APPLIED,
                &p.pointer,
                format!("parameter `{}` is ignored (`x-geirs-ignore`)", p.name),
            );
            return None;
        }
    }
    if location == ParamLocation::Header
        && ["accept", "content-type", "authorization"]
            .contains(&p.name.to_ascii_lowercase().as_str())
    {
        ctx.diags.emit(
            codes::W_PARAM_IGNORED,
            &p.pointer,
            format!(
                "header parameter `{}` is ignored: OpenAPI says it is controlled by the content type or security scheme",
                p.name
            ),
        );
        return None;
    }
    if p.has_content {
        ctx.diags.emit_hint(
            codes::E_PARAM_INVALID,
            &p.pointer,
            format!(
                "parameter `{}` uses `content`, which is not supported",
                p.name
            ),
            "describe the parameter with `schema` and `style`",
        );
        return None;
    }
    let Some(schema) = &p.schema else {
        ctx.diags.emit(
            codes::E_PARAM_INVALID,
            &p.pointer,
            format!("parameter `{}` has no `schema`", p.name),
        );
        return None;
    };
    let style = match p.style.as_deref() {
        None => match location {
            ParamLocation::Path | ParamLocation::Header => ParamStyle::Simple,
            ParamLocation::Query | ParamLocation::Cookie => ParamStyle::Form,
        },
        Some("simple") => ParamStyle::Simple,
        Some("label") => ParamStyle::Label,
        Some("matrix") => ParamStyle::Matrix,
        Some("form") => ParamStyle::Form,
        Some("spaceDelimited") => ParamStyle::SpaceDelimited,
        Some("pipeDelimited") => ParamStyle::PipeDelimited,
        Some("deepObject") => ParamStyle::DeepObject,
        Some(other) => {
            ctx.diags.emit(
                codes::E_PARAM_INVALID,
                &p.pointer,
                format!("unknown parameter style `{other}`"),
            );
            return None;
        }
    };
    let allowed = match location {
        ParamLocation::Path => matches!(
            style,
            ParamStyle::Simple | ParamStyle::Label | ParamStyle::Matrix
        ),
        ParamLocation::Query => matches!(
            style,
            ParamStyle::Form
                | ParamStyle::SpaceDelimited
                | ParamStyle::PipeDelimited
                | ParamStyle::DeepObject
        ),
        ParamLocation::Header => style == ParamStyle::Simple,
        ParamLocation::Cookie => style == ParamStyle::Form,
    };
    if !allowed {
        ctx.diags.emit(
            codes::E_PARAM_INVALID,
            &p.pointer,
            format!(
                "style `{style:?}` is not allowed for `in: {}` parameters",
                p.location
            ),
        );
        return None;
    }
    let mut required = p.required;
    if location == ParamLocation::Path && !required {
        ctx.diags.emit(
            codes::W_PATH_PARAM_OPTIONAL,
            &p.pointer,
            format!(
                "path parameter `{}` is not marked `required: true`; treated as required",
                p.name
            ),
        );
        required = true;
    }
    let u = lower::lower_use(ctx, schema, &join(op_words, &words(&p.name)));
    let name = scope.unique(
        Name::for_value(p.name.as_str()),
        &p.pointer,
        "parameter",
        &mut ctx.diags,
    );
    let mut doc = lower::doc_named(&u.schema, &[p.name.as_str()]);
    if p.description.is_some() {
        doc.description = p.description.clone();
    }
    let mut examples = p.examples.clone();
    examples.extend(doc.examples);
    doc.examples = examples;
    Some(Param {
        wire_name: p.name.clone(),
        name,
        location,
        presence: Presence::from_required(required),
        style,
        explode: p.explode.unwrap_or(style == ParamStyle::Form),
        allow_reserved: p.allow_reserved,
        ty: u.ty,
        nullable: u.nullable,
        default: u.schema.default.clone(),
        doc,
        deprecated: p.deprecated,
        constraints: lower::constraints_of(&u.schema),
        source: p.pointer.clone(),
    })
}

fn is_string_schema(ctx: &mut Ctx<'_>, s: &Schema) -> bool {
    let s = fold(ctx, s).schema;
    let s = if resolve::is_pure_ref(&s) {
        match resolve::deref_chain(ctx, &s) {
            Some(t) => fold(ctx, &t).schema,
            None => return true,
        }
    } else {
        s
    };
    s.is_empty() || s.types == [SchemaType::String]
}

fn lower_body(ctx: &mut Ctx<'_>, b: &oa::RequestBody, op_words: &[String]) -> RequestBody {
    let request_words = join(op_words, &["request".to_owned()]);
    let mut contents = Vec::new();
    for (ct, mt) in &b.content {
        let kind = match media_kind(ct) {
            MediaKind::Json => match &mt.schema {
                Some(s) => {
                    let u = lower::lower_use(ctx, s, &request_words);
                    BodyKind::Json {
                        ty: u.ty,
                        nullable: u.nullable,
                    }
                }
                None => BodyKind::Json {
                    ty: TypeRef::json_value(),
                    nullable: false,
                },
            },
            kind @ (MediaKind::Multipart | MediaKind::Form) => {
                let Some((id, parts)) = form_parts(ctx, mt, &request_words) else {
                    continue;
                };
                if kind == MediaKind::Multipart {
                    BodyKind::Multipart { id, parts }
                } else {
                    BodyKind::FormUrlEncoded { id, parts }
                }
            }
            MediaKind::Text | MediaKind::Binary => {
                if let Some(s) = &mt.schema
                    && !is_string_schema(ctx, s)
                {
                    ctx.diags.emit_hint(
                        codes::E_REQUEST_CONTENT_UNSUPPORTED,
                        &mt.pointer,
                        format!("a `{ct}` request body with a non-string schema cannot be encoded"),
                        "use application/json for structured bodies",
                    );
                    continue;
                }
                if media_kind(ct) == MediaKind::Text {
                    BodyKind::Text
                } else {
                    BodyKind::Binary
                }
            }
        };
        contents.push(BodyContent {
            content_type: ct.clone(),
            kind,
            examples: mt.examples.clone(),
        });
    }
    RequestBody {
        presence: Presence::from_required(b.required),
        contents,
        doc: Doc {
            description: b.description.clone(),
            ..Doc::default()
        },
    }
}

/// Parts of a multipart or form body: the object schema's properties.
fn form_parts(
    ctx: &mut Ctx<'_>,
    mt: &oa::MediaType,
    request_words: &[String],
) -> Option<(Option<TypeId>, Vec<FormPart>)> {
    let Some(s) = &mt.schema else {
        ctx.diags.emit(
            codes::E_REQUEST_CONTENT_UNSUPPORTED,
            &mt.pointer,
            "a multipart or form body needs an object schema",
        );
        return None;
    };
    let mut schema_id = None;
    if resolve::is_pure_ref(s)
        && let TypeRef::Named { id } = lower::lower_use(ctx, s, request_words).ty
    {
        schema_id = Some(id);
    }
    let comp = allof::composite(ctx, s);
    if !comp.non_objects.is_empty()
        || !comp.never.is_empty()
        || !comp.unions.is_empty()
        || comp.all.props.is_empty()
    {
        ctx.diags.emit(
            codes::E_REQUEST_CONTENT_UNSUPPORTED,
            &mt.pointer,
            "a multipart or form body schema must be an object with properties",
        );
        return None;
    }
    let mut scope = ScopeNames::default();
    let mut parts = Vec::new();
    for (wire, ps) in &comp.all.props {
        let u = lower::lower_use(ctx, ps, &join(request_words, &words(wire)));
        let name = scope.unique(
            Name::for_value(wire.as_str()),
            &ps.pointer,
            "part",
            &mut ctx.diags,
        );
        parts.push(FormPart {
            wire_name: wire.clone(),
            name,
            ty: u.ty.clone(),
            presence: Presence::from_required(comp.all.is_required(wire)),
            nullable: u.nullable,
            content_type: mt.encoding.get(wire).cloned().flatten(),
            doc: lower::doc_named(&u.schema, &[wire]),
            constraints: lower::constraints_of(&u.schema),
        });
    }
    Some((schema_id, parts))
}

fn parse_status(status: &str) -> Option<(StatusCode, Vec<String>)> {
    if status == "default" {
        return Some((StatusCode::Default, vec!["default".to_owned()]));
    }
    let bytes = status.as_bytes();
    if bytes.len() != 3 {
        return None;
    }
    let class = match bytes[0] {
        c @ b'1'..=b'5' => c - b'0',
        _ => return None,
    };
    if status[1..].eq_ignore_ascii_case("xx") {
        return Some((
            StatusCode::Range { first_digit: class },
            vec![format!("{class}xx")],
        ));
    }
    let code: u16 = status.parse().ok()?;
    Some((StatusCode::Code { code }, vec![status.to_owned()]))
}

fn lower_response(
    ctx: &mut Ctx<'_>,
    status: &str,
    r: &oa::Response,
    op_words: &[String],
) -> Option<Response> {
    let Some((code, status_words)) = parse_status(status) else {
        ctx.diags.emit(
            codes::E_SPEC_INVALID,
            &r.pointer,
            format!("`{status}` is not a status code, a range like `2XX`, or `default`"),
        );
        return None;
    };
    let resp_words = join(op_words, &join(&status_words, &["response".to_owned()]));
    let mut contents = Vec::new();
    for (ct, mt) in &r.content {
        if code.is_success()
            && let Some(media) = stream::stream_media(ct)
        {
            let at = stream::Where {
                op_words,
                status_words: &status_words,
                ct,
                mt,
            };
            if let Some(kind) = stream::lower_stream(ctx, media, &at) {
                contents.push(ResponseContent {
                    content_type: ct.clone(),
                    kind,
                    examples: mt.examples.clone(),
                });
            }
            continue;
        }
        let kind = match media_kind(ct) {
            MediaKind::Json => match &mt.schema {
                Some(s) => {
                    let u = lower::lower_use(ctx, s, &resp_words);
                    ResponseKind::Json {
                        ty: u.ty,
                        nullable: u.nullable,
                    }
                }
                None => ResponseKind::Json {
                    ty: TypeRef::json_value(),
                    nullable: false,
                },
            },
            mk => {
                let raw = mk == MediaKind::Multipart
                    || mk == MediaKind::Form
                    || mt
                        .schema
                        .as_ref()
                        .is_some_and(|s| !is_string_schema(ctx, s));
                if raw {
                    ctx.diags.emit(
                        codes::W_RESPONSE_CONTENT_RAW,
                        &mt.pointer,
                        format!(
                            "`{ct}` responses are not decoded; the body is returned as raw bytes"
                        ),
                    );
                    ResponseKind::Binary
                } else if mk == MediaKind::Text {
                    ResponseKind::Text
                } else {
                    ResponseKind::Binary
                }
            }
        };
        contents.push(ResponseContent {
            content_type: ct.clone(),
            kind,
            examples: mt.examples.clone(),
        });
    }
    let mut headers = Vec::new();
    let mut scope = ScopeNames::default();
    for (name, h) in &r.headers {
        if name.eq_ignore_ascii_case("content-type") {
            continue;
        }
        let (ty, nullable, constraints, doc) = match &h.schema {
            Some(s) => {
                let u = lower::lower_use(ctx, s, &join(&resp_words, &words(name)));
                (
                    u.ty,
                    u.nullable,
                    lower::constraints_of(&u.schema),
                    lower::doc_named(&u.schema, &[name]),
                )
            }
            None => (
                TypeRef::string(),
                false,
                geirs_core::Constraints::default(),
                Doc::default(),
            ),
        };
        headers.push(ResponseHeader {
            wire_name: name.clone(),
            name: scope.unique(
                Name::for_value(name.as_str()),
                &h.pointer,
                "header",
                &mut ctx.diags,
            ),
            ty,
            presence: Presence::from_required(h.required),
            nullable,
            doc: Doc {
                description: h.description.clone().or(doc.description),
                ..doc
            },
            constraints,
            source: h.pointer.clone(),
        });
    }
    let streams = contents.iter().any(|c| is_stream(&c.kind));
    if streams {
        let json = contents
            .iter()
            .any(|c| matches!(c.kind, ResponseKind::Json { .. }));
        if json {
            ctx.diags.emit(
                codes::I_STREAM_ALTERNATIVE,
                &r.pointer,
                "this response offers JSON and a stream: the operation returns the JSON, `<operation> stream` the stream (transports that stream)",
            );
        }
    }
    Some(Response {
        status: code,
        contents,
        headers,
        doc: Doc {
            description: r.description.clone(),
            ..Doc::default()
        },
    })
}

fn is_stream(k: &ResponseKind) -> bool {
    matches!(
        k,
        ResponseKind::EventStream { .. } | ResponseKind::JsonLines { .. }
    )
}

/// A streaming success response (the client returns the stream, JSON
/// alternatives aside) must be the operation's only success response.
fn check_stream_responses(ctx: &mut Ctx<'_>, responses: &[Response], pointer: &str) {
    let streams = |r: &Response| {
        r.status.is_success()
            && r.contents.iter().any(|c| is_stream(&c.kind))
            && !r
                .contents
                .iter()
                .any(|c| matches!(c.kind, ResponseKind::Json { .. }))
    };
    if responses.iter().any(streams)
        && responses.iter().filter(|r| r.status.is_success()).count() > 1
    {
        ctx.diags.emit(
            codes::E_STREAM_INVALID,
            pointer,
            "a streaming success response must be the operation's only 2xx response",
        );
    }
}

fn lower_requirements(
    ctx: &mut Ctx<'_>,
    reqs: Option<&Vec<oa::SecurityRequirement>>,
) -> Vec<SecurityRequirement> {
    let Some(reqs) = reqs else {
        return Vec::new();
    };
    let declared = &ctx.doc.components.security_schemes;
    let mut out = Vec::new();
    for r in reqs {
        let mut schemes = Vec::new();
        for (name, scopes) in &r.schemes {
            if !declared.contains_key(name) {
                ctx.diags.emit(
                    codes::E_SECURITY_UNDEFINED,
                    &r.pointer,
                    format!(
                        "security scheme `{name}` is not declared in `components.securitySchemes`"
                    ),
                );
                continue;
            }
            schemes.push(SchemeUse {
                scheme: SchemeId::new(name.as_str()),
                scopes: scopes.clone(),
            });
        }
        out.push(SecurityRequirement { schemes });
    }
    out
}

/// Lowers `components.securitySchemes`.
pub(crate) fn lower_security_schemes(ctx: &mut Ctx<'_>) -> Vec<SecurityScheme> {
    let doc = ctx.doc;
    let mut out = Vec::new();
    for (id, def) in &doc.components.security_schemes {
        let kind = match def.kind.as_str() {
            "apiKey" => {
                let location = match def.location.as_deref() {
                    Some("header") => ApiKeyLocation::Header,
                    Some("query") => ApiKeyLocation::Query,
                    Some("cookie") => ApiKeyLocation::Cookie,
                    other => {
                        ctx.diags.emit(
                            codes::E_SPEC_INVALID,
                            &def.pointer,
                            format!(
                                "apiKey `in` must be header, query or cookie (found {other:?})"
                            ),
                        );
                        continue;
                    }
                };
                let Some(name) = def.name.clone() else {
                    ctx.diags.emit(
                        codes::E_SPEC_INVALID,
                        &def.pointer,
                        "apiKey scheme without `name`",
                    );
                    continue;
                };
                SecurityKind::ApiKey {
                    wire_name: name,
                    location,
                }
            }
            "http" => match def
                .scheme
                .as_deref()
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("bearer") => SecurityKind::HttpBearer {
                    bearer_format: def.bearer_format.clone(),
                },
                Some("basic") => SecurityKind::HttpBasic,
                other => {
                    ctx.diags.emit(
                        codes::E_SECURITY_UNSUPPORTED,
                        &def.pointer,
                        format!(
                            "HTTP auth scheme {other:?} is not supported (bearer and basic are)"
                        ),
                    );
                    continue;
                }
            },
            "oauth2" => SecurityKind::OAuth2 {
                flows: def
                    .flows
                    .iter()
                    .map(|(flow, f)| OAuthFlow {
                        flow: flow.clone(),
                        authorization_url: f.authorization_url.clone(),
                        token_url: f.token_url.clone(),
                        refresh_url: f.refresh_url.clone(),
                        scopes: f.scopes.clone(),
                    })
                    .collect(),
            },
            "openIdConnect" => SecurityKind::OpenIdConnect {
                url: def.open_id_connect_url.clone().unwrap_or_default(),
            },
            "mutualTLS" => SecurityKind::MutualTls,
            other => {
                ctx.diags.emit(
                    codes::E_SECURITY_UNSUPPORTED,
                    &def.pointer,
                    format!("security scheme type `{other}` is not supported"),
                );
                continue;
            }
        };
        out.push(SecurityScheme {
            id: SchemeId::new(id.as_str()),
            name: Name::for_value(id.as_str()),
            kind,
            doc: Doc {
                description: def.description.clone(),
                ..Doc::default()
            },
            source: def.pointer.clone(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates() {
        let t = parse_template("/a/{id}/b{x}.json");
        assert_eq!(
            t.segments,
            vec![
                PathSegment::Literal {
                    value: "/a/".into()
                },
                PathSegment::Param {
                    wire_name: "id".into()
                },
                PathSegment::Literal { value: "/b".into() },
                PathSegment::Param {
                    wire_name: "x".into()
                },
                PathSegment::Literal {
                    value: ".json".into()
                },
            ]
        );
    }

    #[test]
    fn media_kinds() {
        assert_eq!(
            media_kind("application/json; charset=utf-8"),
            MediaKind::Json
        );
        assert_eq!(media_kind("application/problem+json"), MediaKind::Json);
        assert_eq!(media_kind("multipart/form-data"), MediaKind::Multipart);
        assert_eq!(
            media_kind("application/x-www-form-urlencoded"),
            MediaKind::Form
        );
        assert_eq!(media_kind("text/csv"), MediaKind::Text);
        assert_eq!(media_kind("application/zip"), MediaKind::Binary);
    }

    #[test]
    fn statuses() {
        assert_eq!(
            parse_status("200").unwrap().0,
            StatusCode::Code { code: 200 }
        );
        assert_eq!(
            parse_status("4XX").unwrap().0,
            StatusCode::Range { first_digit: 4 }
        );
        assert_eq!(parse_status("default").unwrap().0, StatusCode::Default);
        assert!(parse_status("abc").is_none());
        assert!(parse_status("600").is_none());
    }
}
