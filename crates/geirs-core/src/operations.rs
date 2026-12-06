//! Operations: methods, paths, parameters, bodies and responses.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::*;

/// Identity of an [`Operation`]: its `operationId`, or `<method>_<path
/// words>` when the spec has none. `[names]` and `[filter]` entries refer to
/// operations by it.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct OperationId(pub String);

impl OperationId {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for OperationId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

impl From<String> for OperationId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl std::borrow::Borrow<str> for OperationId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for OperationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl PartialEq<str> for OperationId {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for OperationId {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl PartialEq<String> for OperationId {
    fn eq(&self, other: &String) -> bool {
        &self.0 == other
    }
}

/// One HTTP operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Operation {
    /// `operationId`, or `<method>_<path words>` when absent (with an info
    /// diagnostic). **Invariant:** unique.
    pub id: OperationId,
    pub name: Name,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub method: HttpMethod,
    pub path: PathTemplate,
    /// Operation- or path-level `servers`; empty means [`ApiInfo::servers`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<Server>,
    /// Path-level parameters merged with operation-level ones (the latter win
    /// by name and location). Path parameters first in template order, then
    /// the others in spec order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<RequestBody>,
    /// In spec order.
    pub responses: Vec<Response>,
    /// Alternatives (any one suffices). Each requirement lists schemes that
    /// must all be applied. A requirement with no schemes means "anonymous is
    /// allowed". An empty list means the operation needs no auth. Operation
    /// `security` overrides the document default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub security: Vec<SecurityRequirement>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deprecated: bool,
    pub source: Pointer,
}

/// The HTTP method of an operation. A client's methods are named by
/// plugins; this is only the verb on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HttpMethod {
    Get,
    Put,
    Post,
    Delete,
    Options,
    Head,
    Patch,
    Trace,
}

impl HttpMethod {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "get" => Self::Get,
            "put" => Self::Put,
            "post" => Self::Post,
            "delete" => Self::Delete,
            "options" => Self::Options,
            "head" => Self::Head,
            "patch" => Self::Patch,
            "trace" => Self::Trace,
            _ => return None,
        })
    }

    /// Uppercase HTTP method name.
    pub fn as_http(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Put => "PUT",
            Self::Post => "POST",
            Self::Delete => "DELETE",
            Self::Options => "OPTIONS",
            Self::Head => "HEAD",
            Self::Patch => "PATCH",
            Self::Trace => "TRACE",
        }
    }
}

/// A path template, e.g. `/documents/{document_id}/export`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PathTemplate {
    /// The template as written in the spec.
    pub template: String,
    /// Alternating literal and parameter segments, in order. Concatenating
    /// literals and encoded parameter values gives the request path.
    pub segments: Vec<PathSegment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PathSegment {
    Literal {
        value: String,
    },
    /// The [`Param::wire_name`] of a path parameter.
    Param {
        wire_name: String,
    },
}

/// A parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Param {
    /// The wire name, verbatim.
    pub wire_name: String,
    pub name: Name,
    pub location: ParamLocation,
    /// Always [`Presence::Required`] for path parameters.
    pub presence: Presence,
    /// Resolved: the spec value or the location's default (`simple` for
    /// path and header, `form` for query and cookie).
    pub style: ParamStyle,
    /// Resolved: the spec value or the default (`true` for `form`, else
    /// `false`).
    pub explode: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_reserved: bool,
    /// **Invariant:** never [`TypeRef::Nullable`].
    pub ty: TypeRef,
    /// The schema allows `null` (clients treat it like an absent value).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nullable: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present_value"
    )]
    pub default: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deprecated: bool,
    /// Validation constraints of the value (see [`Constraints`]).
    #[serde(default, skip_serializing_if = "Constraints::is_empty")]
    pub constraints: Constraints,
    pub source: Pointer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParamLocation {
    Path,
    Query,
    Header,
    Cookie,
}

/// Serialization style (OpenAPI `style`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParamStyle {
    /// Path, header. `a,b,c`.
    Simple,
    /// Path. `.a.b.c`.
    Label,
    /// Path. `;id=a,b,c`.
    Matrix,
    /// Query, cookie. `id=a&id=b` (explode) or `id=a,b`.
    Form,
    /// Query. `id=a%20b`.
    SpaceDelimited,
    /// Query. `id=a|b`.
    PipeDelimited,
    /// Query, objects only. `filter[name]=x`.
    DeepObject,
}

/// A request body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RequestBody {
    pub presence: Presence,
    /// One entry per content type, in spec order. A client sends one of them;
    /// plugins pick the first they support.
    pub contents: Vec<BodyContent>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BodyContent {
    /// The media type as written (e.g. `application/json; charset=utf-8`).
    pub content_type: String,
    pub kind: BodyKind,
    /// Media-type examples, verbatim.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<serde_json::Value>,
}

/// How a request body is encoded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BodyKind {
    /// `application/json` and `application/*+json`.
    Json {
        /// **Invariant:** never [`TypeRef::Nullable`].
        ty: TypeRef,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        nullable: bool,
    },
    /// `multipart/form-data`.
    Multipart {
        /// The object schema's type when it is a named type (a `$ref`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<TypeId>,
        parts: Vec<FormPart>,
    },
    /// `application/x-www-form-urlencoded`. Each part is one form field.
    FormUrlEncoded {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<TypeId>,
        parts: Vec<FormPart>,
    },
    /// `application/octet-stream` and any other binary type: raw binary data.
    Binary,
    /// `text/*`: a string.
    Text,
}

/// One part of a multipart body, or one field of a form body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FormPart {
    pub wire_name: String,
    pub name: Name,
    /// [`Primitive::Binary`] for file parts; an [`TypeRef::Array`] means the
    /// part repeats. **Invariant:** never [`TypeRef::Nullable`].
    pub ty: TypeRef,
    pub presence: Presence,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nullable: bool,
    /// `encoding.<part>.contentType`, when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
    /// Validation constraints of the value (see [`Constraints`]).
    #[serde(default, skip_serializing_if = "Constraints::is_empty")]
    pub constraints: Constraints,
}

/// One response entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
    pub status: StatusCode,
    /// Empty when the response has no body (e.g. `204`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contents: Vec<ResponseContent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<ResponseHeader>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

impl Response {
    /// The content a method returns: the JSON content if there is one,
    /// else the first. A stream beside it is an alternative
    /// (`I-STREAM-ALTERNATIVE`).
    pub fn primary_content(&self) -> Option<&ResponseContent> {
        self.contents
            .iter()
            .find(|c| matches!(c.kind, ResponseKind::Json { .. }))
            .or_else(|| self.contents.first())
    }

    /// The stream this response asks of a transport: its primary content
    /// when that is a stream. A stream beside the primary content is only
    /// an alternative and demands nothing.
    pub fn demanded_stream(&self) -> Option<&ResponseContent> {
        self.primary_content().filter(|c| {
            matches!(
                c.kind,
                ResponseKind::EventStream { .. } | ResponseKind::JsonLines { .. }
            )
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StatusCode {
    /// An exact status, e.g. `200`.
    Code {
        code: u16,
    },
    /// `1XX`..`5XX`: every status that starts with `first_digit`.
    Range {
        first_digit: u8,
    },
    Default,
}

impl StatusCode {
    /// `true` for 2xx codes and the `2XX` range.
    pub fn is_success(self) -> bool {
        match self {
            Self::Code { code } => (200..300).contains(&code),
            Self::Range { first_digit } => first_digit == 2,
            Self::Default => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResponseContent {
    pub content_type: String,
    pub kind: ResponseKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<serde_json::Value>,
}

/// How a response body is decoded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResponseKind {
    /// JSON-decoded into `ty` (`application/json`, `*+json`).
    Json {
        /// **Invariant:** never [`TypeRef::Nullable`].
        ty: TypeRef,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        nullable: bool,
    },
    /// `text/*`: a string.
    Text,
    /// Anything else: raw binary data.
    Binary,
    /// `text/event-stream` (Server-Sent Events). Only on 2xx responses.
    ///
    /// The runtime parses the stream per the WHATWG SSE rules and yields one
    /// item per dispatched event (see `docs/ir.md` §11).
    EventStream {
        /// How the `data` field of each event is decoded.
        data: EventData,
        /// Named events. Empty: every event carries `data` decoded as
        /// `data`. Non-empty: `data` is [`EventData::Json`] of a named
        /// adjacently tagged union (tag `event`, content `data`) and the
        /// runtime builds `{"event": name, "data": ...}` per event, using
        /// the matching entry to parse `data`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        events: Vec<NamedEvent>,
    },
    /// Newline-delimited JSON (`application/x-ndjson`, `application/ndjson`,
    /// `application/jsonl`, `application/x-jsonlines`, `application/json-seq`
    /// and `*+json-seq`). Only on 2xx responses. One JSON value per line;
    /// lines are split on `\n`, a trailing `\r` and a leading `\x1E` are
    /// trimmed and blank lines are skipped.
    JsonLines {
        /// One item. **Invariant:** never [`TypeRef::Nullable`].
        item: TypeRef,
        /// An item may be `null`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        nullable: bool,
    },
}

/// How the `data` of every event of an SSE stream is decoded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventData {
    /// The raw `data` string.
    Text,
    /// `data` is JSON, decoded into `ty`.
    Json {
        /// **Invariant:** never [`TypeRef::Nullable`].
        ty: TypeRef,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        nullable: bool,
    },
}

/// One named event of a by-event SSE stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NamedEvent {
    /// The `event:` field value, verbatim.
    pub wire_name: String,
    pub data: NamedEventData,
}

/// How the `data` of a named event is parsed before it is handed to the
/// union codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NamedEventData {
    /// `data` is parsed as JSON.
    Json,
    /// `data` is passed as a string.
    Text,
    /// The event has no `data` (the member is omitted).
    Absent,
}

/// One declared response header (`Content-Type` is never listed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResponseHeader {
    pub wire_name: String,
    pub name: Name,
    /// **Invariant:** never [`TypeRef::Nullable`].
    pub ty: TypeRef,
    pub presence: Presence,
    /// The schema allows `null`. A header cannot carry JSON `null`, so
    /// clients treat it like an absent header, as for [`Param::nullable`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nullable: bool,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
    /// Validation constraints of the value (see [`Constraints`]).
    #[serde(default, skip_serializing_if = "Constraints::is_empty")]
    pub constraints: Constraints,
    pub source: Pointer,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(content_type: &str, kind: ResponseKind) -> ResponseContent {
        ResponseContent {
            content_type: content_type.to_owned(),
            kind,
            examples: Vec::new(),
        }
    }

    fn response(contents: Vec<ResponseContent>) -> Response {
        Response {
            status: StatusCode::Code { code: 200 },
            contents,
            headers: Vec::new(),
            doc: Doc::default(),
        }
    }

    fn sse() -> ResponseContent {
        content(
            "text/event-stream",
            ResponseKind::EventStream {
                data: EventData::Text,
                events: Vec::new(),
            },
        )
    }

    fn json() -> ResponseContent {
        content(
            "application/json",
            ResponseKind::Json {
                ty: TypeRef::string(),
                nullable: false,
            },
        )
    }

    #[test]
    fn demanded_stream_is_the_primary_content_when_a_stream() {
        let r = response(vec![sse()]);
        assert_eq!(r.demanded_stream(), r.contents.first());
    }

    #[test]
    fn a_stream_beside_json_is_an_alternative() {
        assert!(response(vec![sse(), json()]).demanded_stream().is_none());
    }

    #[test]
    fn no_stream_demanded_without_one() {
        assert!(response(vec![json()]).demanded_stream().is_none());
        assert!(response(Vec::new()).demanded_stream().is_none());
    }
}
