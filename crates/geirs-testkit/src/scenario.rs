//! Conformance scenarios: `conformance/scenarios/<spec>.yaml`.
//!
//! One file per spec. Each scenario names an operation, the inputs to call
//! it with, the exact request the client must send, the canned response
//! the mock answers with, and what the call must return.
//! `docs/conformance.md` is the full reference; this module is the source
//! of truth for the shape.
//!
//! ```yaml
//! spec: params-styles             # fixtures/specs/<spec>/openapi.* (or `acme`)
//! scenarios:
//!   - name: path_and_arrays       # unique in the file; id = "<spec>/<name>"
//!     operation: get_item         # operationId
//!     input:
//!       params: {id: 7, format: json, tags: [a, b]}   # by wire name, JSON values
//!       body: {json: {name: box}} # optional, see `Body`
//!       content_type: application/json   # optional: which declared body content
//!       auth: {bearer: tok}       # security scheme id → credential
//!     request:
//!       method: GET
//!       path: /items/7.json       # percent-encoded as sent; compared per decoded segment
//!       query: [[tags, a], [tags, b]]   # every pair; order matters within a key
//!                                 # (an exploded form object: its property keys)
//!       headers: {X-Request-Id: "…"}    # only these are checked (names case-insensitive)
//!       cookies: {session: s}
//!       body: {json: …}           # absent: the request has no body
//!     response:
//!       status: 200
//!       headers: {X-Rate-Limit: "10"}
//!       body: {json: …}           # absent: empty body
//!     expect:
//!       ok: {json: …}             # the returned value, re-encoded; `ok: null` for no value
//!       # streams: ok: {events: [{event: message, data: {text: hi}, id: "1", retry: 3000}]}
//!       #          ok: {lines: [{n: 1}, {n: 2}]}
//!       # or: error: {kind: status, status: 404, body: {json: …}}
//! ```
//!
//! A streaming response is served as its wire text (`body: {text: …}` with
//! the streaming `Content-Type`), optionally in `chunk_size`-byte pieces;
//! the runner collects the whole stream into a list and re-encodes it.

use std::path::{Path, PathBuf};

use geirs_core::{
    BodyKind, Ir, Operation, Param, ParamLocation, ParamStyle, PathSegment, StatusCode, TypeKind,
    TypeRef,
};
use geirs_plugin::client::StreamKind;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One `conformance/scenarios/*.yaml` file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioFile {
    /// The fixture name (`params-styles`, `multipart`, `acme`).
    pub spec: String,
    pub scenarios: Vec<Scenario>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// Unique within the file. The scenario id is `<spec>/<name>`.
    pub name: String,
    /// What the scenario shows (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The `operationId`.
    pub operation: String,
    #[serde(default)]
    pub input: Input,
    pub request: ExpectedRequest,
    pub response: CannedResponse,
    pub expect: Expectation,
    /// What the stream handle must expose (headers, last event ID, `retry`).
    /// Only for a scenario whose expectation is a stream (`events` /
    /// `lines`) or a `transport` error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamExpectation>,
}

impl Scenario {
    /// `true` when the scenario needs a runner that implements the stream
    /// handle of `docs/conformance.md` §4.1 (stream alternative, request
    /// headers, response metadata, transport errors): a runner that has not
    /// opted in ([`StreamExtras::Skip`]) does not run it.
    pub fn needs_stream_extras(&self) -> bool {
        self.input.stream
            || !self.input.headers.is_empty()
            || self.stream.is_some()
            || self.response.abort
            || matches!(&self.expect, Expectation::Error(e) if e.kind == ErrorKind::Transport)
    }
}

/// What a stream result must expose besides its items. Each field is
/// checked when set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamExpectation {
    /// Response headers (names case-insensitive) that must be present with
    /// these exact values.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub headers: IndexMap<String, String>,
    /// The stream's last event ID after the last dispatch (SSE only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_id: Option<String>,
    /// The latest valid `retry:` value in ms (SSE only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<u64>,
}

/// How the runner calls the generated client.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// Parameter values by **wire name**, as JSON (the runner converts them
    /// to the client's types: enums by value, date-times from RFC 3339…).
    /// Absent optional parameters are not passed.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub params: IndexMap<String, Value>,
    /// The request body value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    /// Which declared content type to send, when the operation has several
    /// (default: the first the client supports).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// Credentials by security scheme id: a bearer token, an API key, or
    /// `user:password` for HTTP basic.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub auth: IndexMap<String, String>,
    /// Call the stream alternative `<operation> stream` instead of the
    /// operation (`I-STREAM-ALTERNATIVE`). Only for an operation that has
    /// one; the expectation is then a stream (`events` / `lines`) or an
    /// error.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stream: bool,
    /// Request headers to send, through the client's per-request header
    /// option; each must also be in `request.headers`.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub headers: IndexMap<String, String>,
}

/// A body, by kind. Exactly one key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Body {
    /// JSON; compared semantically (key order ignored, numbers by value).
    Json(Value),
    /// Text; compared exactly.
    Text(String),
    /// Raw bytes, base64 (standard alphabet, padded); compared exactly.
    BytesBase64(String),
    /// `multipart/form-data` parts, in order.
    Multipart(Vec<Part>),
    /// `application/x-www-form-urlencoded` pairs (order matters within a key).
    Form(Vec<(String, String)>),
    /// Only under `expect.ok`: the events of a `text/event-stream` response,
    /// in order, as the runner collected and re-encoded them.
    Events(Vec<ExpectedEvent>),
    /// Only under `expect.ok`: the items of a JSON-lines response, in order,
    /// as the runner collected and re-encoded them (compared semantically).
    Lines(Vec<Value>),
}

/// One collected SSE event. The runner builds the same shape from the
/// stream's `SseEvent<T>` values: `event`, `data` re-encoded (`{json: …}`
/// for JSON data, for a by-event stream the union value
/// `{json: {event: …, data: …}}`; `{text: …}` for text data), `id` and
/// `retry` (`null`/absent when the event has none). All four are compared;
/// an absent `id` or `retry` means the event must not carry one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedEvent {
    /// The event name (`message` when the stream gave none).
    pub event: String,
    /// `Body::Json` or `Body::Text`.
    pub data: Body,
    /// The last event ID in effect when the event was dispatched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The reconnection time (ms) of the event's own block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<u64>,
}

/// One multipart part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    #[serde(flatten)]
    pub value: PartValue,
    /// Checked when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// Checked when set (parameters ignored, case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartValue {
    Text(String),
    Json(Value),
    BytesBase64(String),
}

/// The request the client must send.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedRequest {
    /// Uppercase (`GET`).
    pub method: String,
    /// Relative to the server URL the runner gives the client (the mock's
    /// root): **not** including the path of the spec's `servers`.
    pub path: String,
    /// Every query pair (decoded). Pairs with different keys may come in
    /// any order; pairs with the same key must keep this order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query: Vec<(String, String)>,
    /// Headers that must be present with these exact values. Others are
    /// ignored.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub headers: IndexMap<String, String>,
    /// Cookies (from `Cookie`) that must be present with these values.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub cookies: IndexMap<String, String>,
    /// `None`: the request must have an empty body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
}

/// What the mock answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CannedResponse {
    pub status: u16,
    /// Sent as given. `Content-Type` defaults from the body kind
    /// (`application/json`, `text/plain; charset=utf-8`,
    /// `application/octet-stream`).
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub headers: IndexMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    /// Serve the body in pieces of this many bytes (at least 1), each
    /// written and flushed on its own, so a client sees lines and
    /// multi-byte characters split across reads. Streaming scenarios use
    /// it; any response may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_size: Option<usize>,
    /// Serve the body (in `chunk_size` pieces when set), then break the
    /// connection without the final chunk, so a stream client fails while
    /// reading. The expectation is then `error: {kind: transport}`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub abort: bool,
}

/// What the client call must return.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Expectation {
    /// Success. `None` (`ok: null`): no value (a `204`). Otherwise the value
    /// as a body: JSON responses re-encoded with the model codec and
    /// compared semantically; text and bytes exactly. Declared response
    /// headers are not part of the comparison.
    Ok(Option<Body>),
    /// Failure.
    Error(ErrorExpectation),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorExpectation {
    pub kind: ErrorKind,
    /// For `status`: the response status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// For `status`: the decoded error body (when the status declares a
    /// JSON body) re-encoded, or the raw body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// A non-success status (declared or not).
    Status,
    /// A success status whose body does not decode as the declared type. For
    /// a stream: some item (or event) failed to decode; the call reports the
    /// error, not the items before it.
    Decode,
    /// The connection broke while reading a stream (`response.abort`); the
    /// result is the error, not the items before it. The stream's
    /// `last_event_id` / `retry` are still reported and checked against
    /// `stream`.
    Transport,
}

/// `true` when a runner's stream result equals an expected `events` /
/// `lines` body. The runner reports the collected stream as the same JSON
/// shape the scenario file uses (`{"events": [{"event", "data": {"json"|"text"}, "id"?,
/// "retry"?}]}` / `{"lines": [..]}`); events compare field by field (data
/// JSON semantically, text exactly), lines semantically. `false` for any
/// other [`Body`].
///
/// Only the `events` / `lines` key of `got` is compared; the metadata
/// around it is checked by [`check_stream_meta`].
pub fn stream_body_equal(got: &Value, want: &Body) -> bool {
    let key = match want {
        Body::Events(_) => "events",
        Body::Lines(_) => "lines",
        _ => return false,
    };
    let (Some(g), Ok(w)) = (got.get(key), serde_json::to_value(want)) else {
        return false;
    };
    w.get(key)
        .is_some_and(|w| crate::roundtrip::json_equal(g, w))
}

/// Checks the metadata of a runner's stream outcome against `s`: the
/// reported `status` equals `response.status` for a stream result (`events`
/// / `lines`), and the `stream` expectation holds (`headers` by lowercased
/// name, `last_event_id`, `retry`; also for a `transport` error, which
/// reports `{"error": {"kind": "transport"}, "last_event_id"?, "retry"?}`).
/// Returns one message per problem. A scenario without stream metadata
/// passes without the outcome carrying any.
pub fn check_stream_meta(outcome: &Value, s: &Scenario) -> Vec<String> {
    let mut errors = Vec::new();
    let streamed = outcome.get("events").is_some() || outcome.get("lines").is_some();
    if streamed {
        match outcome.get("status").and_then(Value::as_u64) {
            Some(st) if st == u64::from(s.response.status) => {}
            Some(st) => errors.push(format!(
                "stream status {st}, expected {}",
                s.response.status
            )),
            None => errors.push("the stream result has no `status`".into()),
        }
    }
    let Some(want) = &s.stream else {
        return errors;
    };
    for (name, value) in &want.headers {
        let got = outcome.get("headers").and_then(|h| {
            h.as_object().and_then(|h| {
                h.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v)
            })
        });
        match got.and_then(Value::as_str) {
            Some(v) if v == value => {}
            Some(v) => errors.push(format!("header `{name}` is `{v}`, expected `{value}`")),
            None => errors.push(format!("header `{name}` is missing from the stream")),
        }
    }
    if let Some(id) = &want.last_event_id {
        match outcome.get("last_event_id").and_then(Value::as_str) {
            Some(v) if v == id => {}
            other => errors.push(format!("last_event_id is {other:?}, expected `{id}`")),
        }
    }
    if let Some(ms) = want.retry {
        match outcome.get("retry").and_then(Value::as_u64) {
            Some(v) if v == ms => {}
            other => errors.push(format!("retry is {other:?}, expected {ms}")),
        }
    }
    errors
}

/// Whether a runner runs the scenarios that need the stream handle
/// ([`Scenario::needs_stream_extras`]); see [`load_runnable_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamExtras {
    /// Drop them (a runner that has not implemented them yet).
    Skip,
    /// Run them.
    Include,
}

/// `conformance/scenarios`.
pub fn scenarios_dir() -> PathBuf {
    crate::workspace_root()
        .join("conformance")
        .join("scenarios")
}

/// Reads every `*.yaml` file of a directory, sorted by file name.
pub fn load_dir(dir: &Path) -> Result<Vec<(PathBuf, ScenarioFile)>, String> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "yaml" || e == "yml"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| load_file(&p).map(|f| (p, f)))
        .collect()
}

/// Like [`load_dir`], for a runner of a transport: with
/// [`Streaming::Skip`] (the default of every transport that does not list
/// `event_stream_response` / `json_lines_response` in `supports()`) the files
/// of specs that use streaming responses are left out, matching
/// [`crate::generate::usable_fixtures`]. A transport that implements
/// streaming passes [`Streaming::Include`] here and to
/// [`crate::generate::usable_fixtures_with`].
///
/// Scenarios that need the stream handle (`input.stream`, `input.headers`,
/// `stream`, `response.abort`, a `transport` error) are dropped too, until
/// the runner opts in with [`load_runnable_with`].
pub fn load_runnable(
    dir: &Path,
    streaming: crate::generate::Streaming,
) -> Result<Vec<(PathBuf, ScenarioFile)>, String> {
    load_runnable_with(dir, streaming, StreamExtras::Skip)
}

/// [`load_runnable`] with the choice of [`StreamExtras`]: a runner that
/// implements the stream alternative, request headers, response metadata
/// and transport errors passes [`StreamExtras::Include`].
pub fn load_runnable_with(
    dir: &Path,
    streaming: crate::generate::Streaming,
    extras: StreamExtras,
) -> Result<Vec<(PathBuf, ScenarioFile)>, String> {
    let mut all = load_dir(dir)?;
    if streaming != crate::generate::Streaming::Include {
        all.retain(|(_, f)| !crate::generate::spec_uses_streaming(&f.spec));
    }
    if extras == StreamExtras::Skip {
        for (_, f) in &mut all {
            f.scenarios.retain(|s| !s.needs_stream_extras());
        }
    }
    Ok(all)
}

fn load_file(path: &Path) -> Result<ScenarioFile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Parses scenario YAML (through JSON, so `{json: …}` style single-key maps
/// select enum variants; no YAML tags).
pub fn parse(text: &str) -> Result<ScenarioFile, String> {
    let value: Value = serde_yaml_ng::from_str(text).map_err(|e| e.to_string())?;
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// Checks a scenario file against the IR of its spec. Returns one message
/// per problem (`<scenario>: …`).
pub fn check_file(file: &ScenarioFile, ir: &Ir) -> Vec<String> {
    let mut errors = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    for s in &file.scenarios {
        let mut err = |m: String| errors.push(format!("{}: {m}", s.name));
        if !names.insert(s.name.as_str()) {
            err("duplicate scenario name".into());
        }
        let Some(op) = ir.operations.iter().find(|o| o.id == s.operation) else {
            err(format!("no operation `{}`", s.operation));
            continue;
        };
        for e in check_scenario(s, op, ir) {
            err(e);
        }
    }
    errors
}

/// The query keys an exploded `form` object parameter may send in place of
/// its own name (`flat: {m: 3, n: z}` → `m=3&n=z`): `None` when the
/// parameter sends no such keys, `Some(None)` for any key (a map, a struct
/// keeping additional properties), `Some(Some(names))` for a struct's
/// property names.
fn exploded_object_keys<'a>(p: &Param, ir: &'a Ir) -> Option<Option<Vec<&'a str>>> {
    if p.location != ParamLocation::Query || p.style != ParamStyle::Form || !p.explode {
        return None;
    }
    let mut ty = &p.ty;
    // Aliases chain to the object they name; the guard stops a cycle.
    for _ in 0..=ir.types.len() {
        match ty {
            TypeRef::Map { .. } => return Some(None),
            TypeRef::Named { id } => match ir.types.get(id).map(|d| &d.kind) {
                Some(TypeKind::Struct(st)) if st.additional.is_some() => return Some(None),
                Some(TypeKind::Struct(st)) => {
                    return Some(Some(
                        st.fields.iter().map(|f| f.wire_name.as_str()).collect(),
                    ));
                }
                Some(TypeKind::Alias(a)) => ty = &a.target,
                _ => return None,
            },
            _ => return None,
        }
    }
    None
}

fn check_scenario(s: &Scenario, op: &Operation, ir: &Ir) -> Vec<String> {
    let mut errors = Vec::new();
    for k in s.input.params.keys() {
        if !op.params.iter().any(|p| &p.wire_name == k) {
            errors.push(format!(
                "input param `{k}` is not a parameter of `{}`",
                op.id
            ));
        }
    }
    for p in &op.params {
        if p.presence.is_required() && !s.input.params.contains_key(&p.wire_name) {
            errors.push(format!("required param `{}` has no input", p.wire_name));
        }
    }
    if s.request.method != op.method.as_http() {
        errors.push(format!(
            "request method {} but the operation is {}",
            s.request.method,
            op.method.as_http()
        ));
    }
    if !path_matches(&op.path.segments, &s.request.path, op) {
        errors.push(format!(
            "request path `{}` does not match `{}`",
            s.request.path, op.path.template
        ));
    }
    match (&op.body, &s.input.body) {
        (None, Some(_)) => errors.push("input body for an operation without a body".into()),
        (Some(b), None) if b.presence.is_required() => {
            errors.push("the operation requires a body".into())
        }
        (Some(b), Some(body)) => {
            let kinds: Vec<&BodyKind> = match &s.input.content_type {
                Some(ct) => b
                    .contents
                    .iter()
                    .filter(|c| &c.content_type == ct)
                    .map(|c| &c.kind)
                    .collect(),
                None => b.contents.iter().map(|c| &c.kind).take(1).collect(),
            };
            match kinds.first() {
                None => errors.push("input content_type is not declared".into()),
                Some(k) => {
                    let ok = matches!(
                        (k, body),
                        (BodyKind::Json { .. }, Body::Json(_))
                            | (BodyKind::Text, Body::Text(_))
                            | (BodyKind::Binary, Body::BytesBase64(_))
                            | (BodyKind::Multipart { .. }, Body::Multipart(_))
                            | (BodyKind::FormUrlEncoded { .. }, Body::Form(_))
                    );
                    if !ok {
                        errors.push("input body kind does not match the content type".into());
                    }
                    if let (BodyKind::Multipart { parts, .. }, Body::Multipart(given)) = (k, body) {
                        for g in given {
                            if !parts.iter().any(|p| p.wire_name == g.name) {
                                errors.push(format!("multipart part `{}` is not declared", g.name));
                            }
                        }
                    }
                }
            }
        }
        (None, None) | (Some(_), None) => {}
    }
    for (k, _) in &s.request.query {
        let known = op.params.iter().any(|p| {
            p.location == ParamLocation::Query
                && (k == &p.wire_name || k.starts_with(&format!("{}[", p.wire_name)))
        }) || op.params.iter().any(|p| {
            s.input.params.contains_key(&p.wire_name)
                && match exploded_object_keys(p, ir) {
                    Some(None) => true,
                    Some(Some(props)) => props.contains(&k.as_str()),
                    None => false,
                }
        }) || !s.input.auth.is_empty();
        if !known {
            errors.push(format!(
                "query key `{k}` is neither a query parameter, a property of an exploded \
                 form object parameter, nor auth"
            ));
        }
    }
    for (what, body) in [
        ("input", s.input.body.as_ref()),
        ("request", s.request.body.as_ref()),
        ("response", s.response.body.as_ref()),
    ] {
        if matches!(body, Some(Body::Events(_) | Body::Lines(_))) {
            errors.push(format!(
                "`events` and `lines` are only valid under `expect.ok` (found in {what} body)"
            ));
        }
    }
    if matches!(s.response.chunk_size, Some(0)) {
        errors.push("`chunk_size` must be at least 1".into());
    }
    let status_declared = op.responses.iter().any(|r| match r.status {
        StatusCode::Code { code } => code == s.response.status,
        StatusCode::Range { first_digit: class } => u16::from(class) == s.response.status / 100,
        StatusCode::Default => true,
    });
    let is_2xx = (200..300).contains(&s.response.status);
    let documents_2xx = op.responses.iter().any(|r| match r.status {
        StatusCode::Code { code } => (200..300).contains(&code),
        StatusCode::Range { first_digit } => first_digit == 2,
        StatusCode::Default => false,
    });
    let documented_2xx = op.responses.iter().any(|r| match r.status {
        StatusCode::Code { code } => code == s.response.status,
        StatusCode::Range { first_digit } => u16::from(first_digit) == s.response.status / 100,
        StatusCode::Default => false,
    });
    // A `default` alone documents every 2xx as the success; beside a
    // documented 2xx it does not.
    let success = is_2xx && (documented_2xx || !documents_2xx);
    if is_2xx && !status_declared {
        errors.push(format!(
            "success status {} is not declared",
            s.response.status
        ));
    }
    // The kind of stream the call returns: the primary content's, or the
    // alternative's for `input.stream`.
    let alternative = geirs_plugin::client::op_stream_alternative(op);
    let stream = if s.input.stream {
        alternative.as_ref().map(|p| p.kind == StreamKind::Sse)
    } else {
        op.responses
            .iter()
            .find(|r| match r.status {
                StatusCode::Code { code } => code == s.response.status,
                StatusCode::Range { first_digit: class } => {
                    u16::from(class) == s.response.status / 100
                }
                StatusCode::Default => true,
            })
            .and_then(|r| geirs_plugin::client::stream_of(r).map(|p| p.kind == StreamKind::Sse))
    };
    if s.input.stream && alternative.is_none() {
        errors.push("`input.stream` for an operation without a stream alternative".into());
    }
    for k in s.input.headers.keys() {
        let sent = s.request.headers.keys().any(|h| h.eq_ignore_ascii_case(k));
        if !sent {
            errors.push(format!("input header `{k}` is not in `request.headers`"));
        }
    }
    let transport = matches!(&s.expect, Expectation::Error(e) if e.kind == ErrorKind::Transport);
    if transport && stream.is_none() {
        errors.push("a `transport` error is only for a stream call".into());
    }
    if transport != s.response.abort {
        errors.push("`response.abort` and `error: {kind: transport}` go together".into());
    }
    if s.response.abort && !success {
        errors.push("`abort` is for a 2xx response".into());
    }
    if let Some(want) = &s.stream {
        let streamed = matches!(
            &s.expect,
            Expectation::Ok(Some(Body::Events(_) | Body::Lines(_)))
        ) || transport;
        if !streamed {
            errors.push(
                "`stream` needs an `events` / `lines` expectation or a transport error".into(),
            );
        }
        if (want.last_event_id.is_some() || want.retry.is_some()) && stream != Some(true) {
            errors.push("`stream.last_event_id` and `retry` are for an SSE stream".into());
        }
    }
    if let Expectation::Ok(Some(body)) = &s.expect {
        match (body, stream) {
            (Body::Events(_), Some(true)) | (Body::Lines(_), Some(false)) => {}
            (Body::Events(_), _) => {
                errors.push("`events` expects an event-stream response".into());
            }
            (Body::Lines(_), _) => errors.push("`lines` expects a JSON-lines response".into()),
            (_, Some(true)) => errors.push("a stream response expects `ok: {events: …}`".into()),
            (_, Some(false)) => errors.push("a stream response expects `ok: {lines: …}`".into()),
            _ => {}
        }
    }
    match &s.expect {
        Expectation::Ok(_) if !success => {
            errors.push("`ok` expected only for a status the operation treats as success".into())
        }
        Expectation::Error(e) if e.kind == ErrorKind::Status && success => {
            errors.push(
                "`error: status` expected for a status the operation does not treat as success"
                    .into(),
            );
        }
        Expectation::Error(e)
            if e.kind == ErrorKind::Status && e.status != Some(s.response.status) =>
        {
            errors.push("`error.status` must equal the response status".into());
        }
        _ => {}
    }
    errors
}

/// The literal segments of the template must appear in order around
/// non-empty parameter values.
fn path_matches(segments: &[PathSegment], path: &str, _op: &Operation) -> bool {
    let mut rest = path;
    let mut pending_param = false;
    for seg in segments {
        match seg {
            PathSegment::Literal { value } => {
                if pending_param {
                    match rest.find(value.as_str()) {
                        Some(i) if i > 0 => rest = &rest[i + value.len()..],
                        _ => return false,
                    }
                    pending_param = false;
                } else if let Some(r) = rest.strip_prefix(value.as_str()) {
                    rest = r;
                } else {
                    return false;
                }
            }
            PathSegment::Param { .. } => pending_param = true,
        }
    }
    if pending_param {
        !rest.is_empty()
    } else {
        rest.is_empty()
    }
}

/// `true` when the decoded base64 is valid (used by checks; the mock and
/// runners decode it themselves).
pub fn is_base64(s: &str) -> bool {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    clean.len().is_multiple_of(4)
        && clean
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_shape() {
        let yaml = r#"
spec: x
scenarios:
  - name: a
    operation: op
    input:
      params: {id: 7}
      body: {json: {n: 1}}
      auth: {bearer: tok}
    request:
      method: POST
      path: /x/7
      query: [[k, v]]
      headers: {X-A: b}
      body:
        multipart:
          - {name: file, bytes_base64: aGk=, file_name: a.txt, content_type: text/plain}
          - {name: meta, json: {t: 1}}
    response: {status: 200, body: {text: hi}}
    expect: {ok: {text: hi}}
  - name: b
    operation: op
    request: {method: GET, path: /}
    response: {status: 404}
    expect: {error: {kind: status, status: 404}}
  - name: c
    operation: op
    request: {method: GET, path: /}
    response: {status: 204}
    expect: {ok: null}
"#;
        let f = parse(yaml).unwrap();
        assert_eq!(f.scenarios.len(), 3);
        assert_eq!(f.scenarios[2].expect, Expectation::Ok(None));
        let Some(Body::Multipart(parts)) = &f.scenarios[0].request.body else {
            panic!()
        };
        assert_eq!(parts[0].value, PartValue::BytesBase64("aGk=".into()));
        assert!(is_base64("aGk="));
    }

    /// `events` and `lines` belong under `expect.ok` and must match the
    /// response kind; `chunk_size` is at least 1.
    #[test]
    fn stream_bodies_are_checked() {
        let (out, diags) = geirs_normalize::normalize_path(
            &crate::fixtures_dir().join("streaming").join("openapi.yaml"),
            &geirs_normalize::Options::default(),
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let ir = out.unwrap().ir;
        let check = |op: &str, extra: &str, expect: &str| {
            let yaml = format!(
                "spec: streaming\nscenarios:\n  - name: s\n    operation: {op}\n    request: {{method: GET, path: /x}}\n    response: {{status: 200{extra}}}\n    expect: {{ok: {expect}}}\n"
            );
            let f = parse(&yaml).unwrap();
            // Path and method follow the operation; only report body problems.
            check_file(&f, &ir)
                .into_iter()
                .filter(|e| !e.contains("path") && !e.contains("method"))
                .collect::<Vec<_>>()
        };
        assert!(check("stream_text", "", "{events: []}").is_empty());
        assert!(check("stream_rows", "", "{lines: [{n: 1}]}").is_empty());
        assert_eq!(check("stream_text", "", "{lines: []}").len(), 1);
        assert_eq!(check("stream_rows", "", "{events: []}").len(), 1);
        assert_eq!(check("stream_text", "", "{text: hi}").len(), 1);
        assert_eq!(
            check("stream_text", ", body: {events: []}", "{events: []}").len(),
            1
        );
        assert_eq!(
            check("stream_text", ", chunk_size: 0", "{events: []}").len(),
            1
        );
        // A JSON alternative is the operation's return value
        // (I-STREAM-ALTERNATIVE); `input.stream` selects the stream.
        assert!(check("stream_or_json", "", "{json: []}").is_empty());
        assert_eq!(check("stream_or_json", "", "{lines: []}").len(), 1);
        let got =
            serde_json::json!({"events": [{"event": "message", "data": {"text": "a"}, "id": "1"}]});
        let want = Body::Events(vec![ExpectedEvent {
            event: "message".into(),
            data: Body::Text("a".into()),
            id: Some("1".into()),
            retry: None,
        }]);
        assert!(stream_body_equal(&got, &want));
        assert!(!stream_body_equal(
            &serde_json::json!({"events": []}),
            &want
        ));
    }

    /// The stream alternative, request headers, stream metadata and
    /// transport errors are checked against the IR and each other.
    #[test]
    fn stream_extras_are_checked() {
        let (out, diags) = geirs_normalize::normalize_path(
            &crate::fixtures_dir().join("streaming").join("openapi.yaml"),
            &geirs_normalize::Options::default(),
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let ir = out.unwrap().ir;
        // `op` is the operation, `extra` lines of the scenario (indented
        // four spaces); the path is `/text` / `/either`.
        let check = |op: &str, path: &str, extra: &str, expect: &str| {
            let yaml = format!(
                "spec: streaming\nscenarios:\n  - name: s\n    operation: {op}\n    request: {{method: GET, path: {path}, headers: {{X-A: b}}}}\n{extra}    expect: {expect}\n"
            );
            check_file(&parse(&yaml).unwrap(), &ir)
        };
        let ok = |what: &str| format!("{{ok: {what}}}");
        let resp = "    response: {status: 200}\n";
        let abort = "    response: {status: 200, abort: true}\n";
        // input.stream: only for an operation with an alternative, and its
        // kind decides the expectation.
        let stream = format!("    input: {{stream: true}}\n{resp}");
        assert!(check("stream_or_json", "/either", &stream, &ok("{lines: []}")).is_empty());
        assert_eq!(
            check("stream_or_json", "/either", &stream, &ok("{events: []}")).len(),
            1
        );
        assert_eq!(
            check("stream_or_json", "/either", &stream, &ok("{json: []}")).len(),
            1
        );
        let e = check("stream_text", "/text", &stream, &ok("{events: []}"));
        assert!(
            e.iter().any(|m| m.contains("without a stream alternative")),
            "{e:?}"
        );
        // input.headers must be sent.
        let headers = |h: &str| format!("    input: {{headers: {{{h}}}}}\n{resp}");
        assert!(
            check(
                "stream_text",
                "/text",
                &headers("x-a: b"),
                &ok("{events: []}")
            )
            .is_empty()
        );
        let e = check(
            "stream_text",
            "/text",
            &headers("X-B: c"),
            &ok("{events: []}"),
        );
        assert!(e.iter().any(|m| m.contains("`X-B`")), "{e:?}");
        // abort <-> transport; transport only for a stream call.
        let t = "{error: {kind: transport}}";
        assert!(check("stream_text", "/text", abort, t).is_empty());
        let e = check("stream_text", "/text", resp, t);
        assert!(e.iter().any(|m| m.contains("go together")), "{e:?}");
        let e = check("stream_text", "/text", abort, &ok("{events: []}"));
        assert!(e.iter().any(|m| m.contains("go together")), "{e:?}");
        let e = check("stream_or_json", "/either", abort, t);
        assert!(
            e.iter().any(|m| m.contains("only for a stream call")),
            "{e:?}"
        );
        // stream: only with a stream expectation or a transport error;
        // last_event_id and retry only for SSE.
        let meta = |m: &str| format!("{resp}    stream: {m}\n");
        assert!(
            check(
                "stream_text",
                "/text",
                &meta("{last_event_id: '1', retry: 5}"),
                &ok("{events: []}")
            )
            .is_empty()
        );
        assert!(
            check(
                "stream_rows",
                "/rows",
                &meta("{headers: {x-a: b}}"),
                &ok("{lines: []}")
            )
            .is_empty()
        );
        let e = check(
            "stream_rows",
            "/rows",
            &meta("{retry: 5}"),
            &ok("{lines: []}"),
        );
        assert!(e.iter().any(|m| m.contains("SSE")), "{e:?}");
        let e = check(
            "stream_or_json",
            "/either",
            &meta("{headers: {x-a: b}}"),
            &ok("{json: []}"),
        );
        assert!(e.iter().any(|m| m.contains("needs an `events`")), "{e:?}");
        let both = format!("{abort}    stream: {{last_event_id: '1'}}\n");
        assert!(check("stream_text", "/text", &both, t).is_empty());
    }

    fn scenario_of(yaml: &str) -> Scenario {
        parse(&format!("spec: x\nscenarios:\n  - name: s\n    operation: o\n    request: {{method: GET, path: /}}\n{yaml}"))
            .unwrap()
            .scenarios
            .remove(0)
    }

    /// Stream outcomes: the status always, then the metadata the scenario
    /// asks for.
    #[test]
    fn stream_meta_is_checked() {
        use serde_json::json;
        let s = scenario_of(
            "    response: {status: 200}\n    expect: {ok: {events: []}}\n    stream: {headers: {X-Id: abc}, last_event_id: '7', retry: 3000}\n",
        );
        assert!(s.needs_stream_extras());
        let good = json!({"events": [], "status": 200, "headers": {"x-id": "abc"}, "last_event_id": "7", "retry": 3000});
        assert!(check_stream_meta(&good, &s).is_empty());
        assert_eq!(check_stream_meta(&json!({"events": []}), &s).len(), 4);
        let bad = json!({"events": [], "status": 201, "headers": {"x-id": "z"}, "last_event_id": "8", "retry": 1});
        assert_eq!(check_stream_meta(&bad, &s).len(), 4);
        // Without a `stream` expectation only the status of a stream result
        // is compared.
        let plain = scenario_of("    response: {status: 200}\n    expect: {ok: {lines: []}}\n");
        assert!(!plain.needs_stream_extras());
        assert!(check_stream_meta(&json!({"lines": [], "status": 200}), &plain).is_empty());
        assert_eq!(
            check_stream_meta(&json!({"lines": [], "status": 500}), &plain).len(),
            1
        );
        assert!(check_stream_meta(&json!({"error": {"kind": "decode"}}), &plain).is_empty());
        // A transport error reports the ID and retry at the top level.
        let t = scenario_of(
            "    response: {status: 200, abort: true}\n    expect: {error: {kind: transport}}\n    stream: {last_event_id: '1'}\n",
        );
        assert!(t.needs_stream_extras());
        assert!(
            check_stream_meta(
                &json!({"error": {"kind": "transport"}, "last_event_id": "1"}),
                &t
            )
            .is_empty()
        );
        assert_eq!(
            check_stream_meta(&json!({"error": {"kind": "transport"}}), &t).len(),
            1
        );
    }

    /// The runner's extra keys do not affect the items comparison, and the
    /// opt-in filter drops exactly the scenarios that need the stream handle.
    #[test]
    fn runnable_scenarios_follow_the_opt_in() {
        use crate::generate::Streaming;
        let count = |extras| {
            load_runnable_with(&scenarios_dir(), Streaming::Include, extras)
                .unwrap()
                .iter()
                .flat_map(|(_, f)| f.scenarios.iter())
                .count()
        };
        let all = count(StreamExtras::Include);
        let base = count(StreamExtras::Skip);
        assert!(base < all);
        let want = Body::Lines(vec![serde_json::json!({"n": 1})]);
        let got = serde_json::json!({"lines": [{"n": 1}], "status": 200, "headers": {}});
        assert!(stream_body_equal(&got, &want));
        assert!(!stream_body_equal(
            &serde_json::json!({"events": []}),
            &want
        ));
    }

    /// An exploded `form` object parameter sends its properties as query
    /// keys (`m=3&n=z`): accepted for a struct's property names and any key
    /// of a map, only when the parameter has an input, and not for other
    /// styles.
    #[test]
    fn exploded_form_object_parameters_send_property_keys() {
        let spec = r##"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /q:
    get:
      operationId: op
      parameters:
        - name: flat
          in: query
          schema: {$ref: "#/components/schemas/Flat"}
        - name: aliased
          in: query
          schema: {$ref: "#/components/schemas/Bag"}
        - name: tight
          in: query
          explode: false
          schema: {type: object, properties: {t: {type: integer}}}
        - name: deep
          in: query
          style: deepObject
          schema: {type: object, properties: {d: {type: integer}}}
      responses:
        "204": {description: ok}
components:
  schemas:
    Flat:
      type: object
      properties:
        m: {type: integer}
        n: {type: string}
    Bag:
      type: object
      additionalProperties: {type: string}
"##;
        let dir = crate::generate::scratch_dir("scenario-exploded-object");
        let path = dir.join("openapi.yaml");
        std::fs::write(&path, spec).unwrap();
        let (out, diags) =
            geirs_normalize::normalize_path(&path, &geirs_normalize::Options::default());
        assert!(!diags.has_errors(), "{diags:?}");
        let ir = out.unwrap().ir;
        let check = |params: &str, query: &str| {
            let yaml = format!(
                "spec: t\nscenarios:\n  - name: s\n    operation: op\n    input: {{params: {params}}}\n    request: {{method: GET, path: /q, query: {query}}}\n    response: {{status: 204}}\n    expect: {{ok: null}}\n"
            );
            check_file(&parse(&yaml).unwrap(), &ir)
        };
        // A struct: its property names.
        assert_eq!(
            check("{flat: {m: 3, n: z}}", "[[m, '3'], [n, z]]"),
            Vec::<String>::new()
        );
        let errors = check("{flat: {m: 3}}", "[[m, '3'], [o, x]]");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("query key `o`"), "{errors:?}");
        // Only for a parameter the scenario gives.
        assert_eq!(check("{}", "[[m, '3']]").len(), 1);
        // A map (through an alias): any key.
        assert_eq!(
            check("{aliased: {k1: a, k2: b}}", "[[k1, a], [k2, b]]"),
            Vec::<String>::new()
        );
        // Not exploded, or deepObject: the parameter's own name only.
        assert_eq!(check("{tight: {t: 1}}", "[[t, '1']]").len(), 1);
        assert!(check("{tight: {t: 1}}", "[[tight, 't,1']]").is_empty());
        assert_eq!(check("{deep: {d: 1}}", "[[d, '1']]").len(), 1);
        assert!(check("{deep: {d: 1}}", "[['deep[d]', '1']]").is_empty());
    }
}
