//! What a response carries and the documented responses of an operation:
//! the payload of each, the variant or field it gets, and what the method
//! returns on success.
//!
//! [`documented_responses`] decides without language words; Rust, Python
//! and TypeScript name their own response types from it.
//! [`plan_responses_with`] adds the words of a `plan_client` transport.

use geirs_core::{Operation, Response, ResponseContent, ResponseKind, StatusCode, TypeRef};

use super::stream::{StreamKind, StreamPayload, stream_alternative, stream_payload};

/// What a response carries.
#[derive(Debug, Clone, PartialEq)]
pub enum Payload {
    /// No content (or content the client ignores).
    None,
    /// JSON decoded as `ty` (`null` too when `nullable`; see
    /// [`value_type`] for the type with that folded in).
    Json { ty: TypeRef, nullable: bool },
    /// `text/*`: a string.
    Text,
    /// Anything else: raw bytes.
    Bytes,
    /// A streamed body (`text/event-stream`, newline-delimited JSON); see
    /// [`super::stream`](super::StreamPayload).
    Stream(StreamPayload),
}

/// The type of a JSON payload's value: `ty`, wrapped in
/// `TypeRef::Nullable` when the response is nullable (what a language type
/// expression is built from).
pub fn value_type(ty: &TypeRef, nullable: bool) -> TypeRef {
    if nullable {
        TypeRef::nullable(ty.clone())
    } else {
        ty.clone()
    }
}

/// The payload of a response: its JSON content if it has one, else its
/// first content.
pub fn payload_of(r: &Response) -> Payload {
    payload_of_content(r.primary_content())
}

fn payload_of_content(pick: Option<&ResponseContent>) -> Payload {
    if let Some(s) = pick.and_then(stream_payload) {
        return Payload::Stream(s);
    }
    match pick.map(|c| &c.kind) {
        None => Payload::None,
        Some(ResponseKind::Json { ty, nullable }) => Payload::Json {
            ty: ty.clone(),
            nullable: *nullable,
        },
        Some(ResponseKind::Text) => Payload::Text,
        Some(
            ResponseKind::Binary
            | ResponseKind::EventStream { .. }
            | ResponseKind::JsonLines { .. },
        ) => Payload::Bytes,
    }
}

/// Exact codes first, then ranges, then `default` (a sort key).
pub fn status_rank(s: StatusCode) -> u8 {
    match s {
        StatusCode::Code { .. } => 0,
        StatusCode::Range { .. } => 1,
        StatusCode::Default => 2,
    }
}

/// `<prefix>200`, `<prefix>2XX` or `other`.
pub fn status_name(status: StatusCode, prefix: &str, other: &str) -> String {
    match status {
        StatusCode::Code { code } => format!("{prefix}{code}"),
        StatusCode::Range { first_digit: class } => format!("{prefix}{class}XX"),
        StatusCode::Default => other.to_owned(),
    }
}

/// The statuses a documented response matches, without any language's
/// spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTest {
    Exact(u16),
    /// `lo..=hi`, both inclusive.
    Range {
        lo: u16,
        hi: u16,
    },
    /// `default`: every status outside `200..=299`.
    Outside2xx,
}

impl StatusTest {
    pub fn of(status: StatusCode) -> Self {
        match status {
            StatusCode::Code { code } => Self::Exact(code),
            StatusCode::Range { first_digit } => {
                let lo = u16::from(first_digit) * 100;
                Self::Range { lo, hi: lo + 99 }
            }
            StatusCode::Default => Self::Outside2xx,
        }
    }
}

/// A status for docs: `404` or `4XX` passed through `code` (the language's
/// code markup), or `not documented` for `default`.
pub fn status_label(status: StatusCode, code: impl Fn(&str) -> String) -> String {
    match status {
        StatusCode::Code { code: n } => code(&n.to_string()),
        StatusCode::Range { first_digit } => code(&format!("{first_digit}XX")),
        StatusCode::Default => "not documented".to_owned(),
    }
}

/// The value an error carries in a language that has one untyped slot for
/// it (Go, Java, Kotlin, Swift).
#[derive(Debug, Clone, PartialEq)]
pub enum ErrorValue {
    /// No value: no content, bytes or a stream.
    Absent,
    /// The body as text.
    Text,
    /// The body decoded as this type (nullability folded in); a body that
    /// does not decode leaves the value absent.
    Json(TypeRef),
}

impl Payload {
    /// The value an error response with this payload carries.
    pub fn error_value(&self) -> ErrorValue {
        match self {
            Payload::None | Payload::Bytes | Payload::Stream(_) => ErrorValue::Absent,
            Payload::Text => ErrorValue::Text,
            Payload::Json { ty, nullable } => ErrorValue::Json(value_type(ty, *nullable)),
        }
    }
}

/// One documented response.
#[derive(Debug, Clone)]
pub struct ResponseItem {
    pub status: StatusCode,
    pub payload: Payload,
    /// The variant or field of the response body (`Status200`, `Status2XX`,
    /// a default case); the transport's casing.
    pub case: String,
    /// The language type of the value, empty for no content.
    pub value_ty: String,
}

/// What a method returns on success, before the transport names the
/// struct it may return.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeKind {
    /// Nothing.
    Nothing,
    /// The payload of the one success response, of type `value_ty`.
    Value(String),
    /// A struct (several success responses, or declared headers).
    Struct,
    /// The one success response is a stream: the method returns the stream
    /// (response headers, if any, are ignored). `item_ty` is the language
    /// type of one item (`T` in `SseEvent<T>` / `JsonLines<T>`), `value_ty`
    /// of the [`ShapeKind::Value`] case is replaced by the wrapped type the
    /// [`ResponseTypes`] closures build.
    Stream {
        item_ty: String,
        value_ty: String,
        kind: StreamKind,
    },
}

/// The documented responses of an operation and what the method returns;
/// `S` is the transport's own shape type.
#[derive(Debug, Clone)]
pub struct ResponsePlan<S> {
    /// Documented 2xx responses (empty: any 2xx is a success without value).
    pub success: Vec<ResponseItem>,
    /// Documented non-2xx responses (`default` included).
    pub errors: Vec<ResponseItem>,
    /// A 2xx response whose payload is not a stream declares headers.
    pub headers: bool,
    pub shape: S,
}

impl<S> ResponsePlan<S> {
    /// `true` when nothing is documented for a 2xx status: then any 2xx
    /// status succeeds and returns nothing. A `default` response alone
    /// counts as documenting 2xx: [`documented_responses`] files it as a
    /// `2XX` success too.
    pub fn any_2xx_succeeds(&self) -> bool {
        self.success.is_empty()
    }

    /// Every documented response, exact codes first, then ranges, then
    /// `default`; `true` marks success responses.
    pub fn ordered(&self) -> Vec<(&ResponseItem, bool)> {
        let mut all: Vec<(&ResponseItem, bool)> = self
            .success
            .iter()
            .map(|i| (i, true))
            .chain(self.errors.iter().map(|i| (i, false)))
            .collect();
        all.sort_by_key(|(i, _)| status_rank(i.status));
        all
    }
}

/// The language words of [`plan_responses_with`].
pub struct ResponseTypes<'f> {
    /// The type of a text payload.
    pub text: &'static str,
    /// The type of a bytes payload.
    pub bytes: &'static str,
    /// The type expression of a JSON payload.
    pub json: &'f mut dyn FnMut(&TypeRef) -> String,
    /// The words of a status case: the prefix of `Status404` and the name of
    /// the `default` case (see [`status_name`]).
    pub status_words: (&'f str, &'f str),
    /// The stream type wrapping an item type, for an SSE stream
    /// (`EventStream<T>`).
    pub event_stream: &'f dyn Fn(&str) -> String,
    /// The same for a JSON-lines stream (`JsonLines<T>`).
    pub json_lines: &'f dyn Fn(&str) -> String,
}

impl std::fmt::Debug for ResponseTypes<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResponseTypes")
            .field("text", &self.text)
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

/// Which method of an operation a plan is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alternative {
    /// The method returning the primary payload (JSON when offered).
    Primary,
    /// The `<op> stream` alternative: the 2xx payload is the stream the
    /// response offers beside its primary content (see
    /// [`op_stream_alternative`](super::op_stream_alternative)); error
    /// responses are unchanged. Planning it for an operation without an
    /// alternative is the same as [`Alternative::Primary`].
    Stream,
}

/// One documented response, without language words.
#[derive(Debug, Clone, PartialEq)]
pub struct Documented {
    pub status: StatusCode,
    pub payload: Payload,
}

/// The documented responses of one method of an operation, without
/// language words.
#[derive(Debug, Clone, PartialEq)]
pub struct Responses {
    /// Documented 2xx responses (empty: any 2xx is a success without value).
    pub success: Vec<Documented>,
    /// Documented non-2xx responses (`default` included).
    pub errors: Vec<Documented>,
    /// A 2xx response whose payload is not a stream declares headers.
    pub headers: bool,
}

impl Responses {
    /// `true` when nothing is documented for a 2xx status: then any 2xx
    /// status succeeds and returns nothing. A `default` response alone
    /// counts as documenting 2xx: [`documented_responses`] files it as a
    /// `2XX` success too.
    pub fn any_2xx_succeeds(&self) -> bool {
        self.success.is_empty()
    }

    /// The stream the method returns: the payload of its one success
    /// response, when that payload is a stream.
    pub fn stream(&self) -> Option<&StreamPayload> {
        match self.success.as_slice() {
            [
                Documented {
                    payload: Payload::Stream(s),
                    ..
                },
            ] => Some(s),
            _ => None,
        }
    }

    /// `true` when the method returns a struct ([`ShapeKind::Struct`]):
    /// several success responses, or one that declares headers.
    pub fn returns_struct(&self) -> bool {
        self.success.len() > 1 || self.headers
    }
}

/// The documented responses of `op` for one [`Alternative`] of its method,
/// in spec order. A transport that names its own response types plans from
/// this; [`plan_responses_with`] adds the words of a `plan_client`
/// transport.
pub fn documented_responses(op: &Operation, alternative: Alternative) -> Responses {
    let mut success = Vec::new();
    let mut errors = Vec::new();
    let mut headers = false;
    for r in &op.responses {
        let alt = (alternative == Alternative::Stream && r.status.is_success())
            .then(|| stream_alternative(r))
            .flatten();
        let payload = match alt {
            Some(s) => Payload::Stream(s),
            None => payload_of(r),
        };
        let item = Documented {
            status: r.status,
            payload,
        };
        if r.status.is_success() {
            headers |= !r.headers.is_empty() && !matches!(item.payload, Payload::Stream(_));
            success.push(item);
        } else {
            errors.push(item);
        }
    }
    if success.is_empty()
        && let Some(default) = errors.iter().find(|d| d.status == StatusCode::Default)
    {
        success.push(Documented {
            status: StatusCode::Range { first_digit: 2 },
            payload: default.payload.clone(),
        });
    }
    Responses {
        success,
        errors,
        headers,
    }
}

/// Plans the responses of `op` for one [`Alternative`] of the method, with
/// the language words in `types`. `shape` turns the decision (see
/// [`ShapeKind`]) into the transport's shape and is where it names the
/// struct.
pub fn plan_responses_with<S>(
    op: &Operation,
    types: ResponseTypes<'_>,
    shape: &mut dyn FnMut(ShapeKind) -> S,
    alternative: Alternative,
) -> ResponsePlan<S> {
    let ResponseTypes {
        text,
        bytes,
        json,
        status_words: (prefix, other),
        event_stream,
        json_lines,
    } = types;
    let documented = documented_responses(op, alternative);
    let mut item = |d: Documented| {
        let value_ty = match &d.payload {
            Payload::None => String::new(),
            Payload::Json { ty, nullable } => json(&value_type(ty, *nullable)),
            Payload::Text => text.to_owned(),
            Payload::Bytes => bytes.to_owned(),
            Payload::Stream(s) => {
                let item = match s.item_type() {
                    Some(t) => json(&t),
                    None => text.to_owned(),
                };
                match s.kind {
                    StreamKind::Sse => event_stream(&item),
                    StreamKind::Lines => json_lines(&item),
                }
            }
        };
        ResponseItem {
            status: d.status,
            case: status_name(d.status, prefix, other),
            payload: d.payload,
            value_ty,
        }
    };
    let headers = documented.headers;
    let returns_struct = documented.returns_struct();
    let success: Vec<ResponseItem> = documented.success.into_iter().map(&mut item).collect();
    let errors: Vec<ResponseItem> = documented.errors.into_iter().map(&mut item).collect();
    let kind = match success.as_slice() {
        _ if returns_struct => ShapeKind::Struct,
        [
            ResponseItem {
                payload: Payload::Stream(s),
                value_ty,
                ..
            },
        ] => ShapeKind::Stream {
            item_ty: match s.item_type() {
                Some(t) => json(&t),
                None => text.to_owned(),
            },
            value_ty: value_ty.clone(),
            kind: s.kind,
        },
        [one] => match one.payload {
            Payload::None => ShapeKind::Nothing,
            _ => ShapeKind::Value(one.value_ty.clone()),
        },
        _ => ShapeKind::Nothing,
    };
    ResponsePlan {
        success,
        errors,
        headers,
        shape: shape(kind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names() {
        assert_eq!(
            status_name(StatusCode::Code { code: 200 }, "status", "other"),
            "status200"
        );
        assert_eq!(
            status_name(StatusCode::Default, "Status", "Default"),
            "Default"
        );
    }

    #[test]
    fn status_tests_carry_inclusive_bounds() {
        assert_eq!(
            StatusTest::of(StatusCode::Code { code: 404 }),
            StatusTest::Exact(404)
        );
        assert_eq!(
            StatusTest::of(StatusCode::Range { first_digit: 4 }),
            StatusTest::Range { lo: 400, hi: 499 }
        );
        assert_eq!(StatusTest::of(StatusCode::Default), StatusTest::Outside2xx);
    }

    #[test]
    fn status_labels_mark_up_codes_only() {
        let code = |s: &str| format!("`{s}`");
        assert_eq!(status_label(StatusCode::Code { code: 404 }, code), "`404`");
        assert_eq!(
            status_label(StatusCode::Range { first_digit: 5 }, code),
            "`5XX`"
        );
        assert_eq!(status_label(StatusCode::Default, code), "not documented");
    }

    #[test]
    fn error_values_keep_text_and_json_only() {
        let ty = TypeRef::named("Problem");
        assert_eq!(Payload::None.error_value(), ErrorValue::Absent);
        assert_eq!(Payload::Bytes.error_value(), ErrorValue::Absent);
        assert_eq!(Payload::Text.error_value(), ErrorValue::Text);
        assert_eq!(
            Payload::Json {
                ty: ty.clone(),
                nullable: false
            }
            .error_value(),
            ErrorValue::Json(ty.clone())
        );
        assert_eq!(
            Payload::Json {
                ty: ty.clone(),
                nullable: true
            }
            .error_value(),
            ErrorValue::Json(TypeRef::nullable(ty))
        );
    }

    #[test]
    fn only_undocumented_success_lets_any_2xx_through() {
        let error = Documented {
            status: StatusCode::Code { code: 404 },
            payload: Payload::Text,
        };
        let mut r = Responses {
            success: Vec::new(),
            errors: vec![error],
            headers: false,
        };
        assert!(r.any_2xx_succeeds());
        r.success.push(Documented {
            status: StatusCode::Code { code: 204 },
            payload: Payload::None,
        });
        assert!(!r.any_2xx_succeeds());
    }

    fn op_with(responses: serde_json::Value) -> Operation {
        serde_json::from_value(serde_json::json!({
            "id": "op", "name": {"original": "op", "words": ["op"]}, "method": "get",
            "path": {"template": "/", "segments": []}, "params": [],
            "responses": responses, "source": "#/x"
        }))
        .expect("operation")
    }

    fn text(status: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "status": status,
            "contents": [{"content_type": "text/plain", "kind": {"kind": "text"}}]
        })
    }

    #[test]
    fn only_default_succeeds_with_its_payload_and_still_errors() {
        let op = op_with(serde_json::json!([text(
            serde_json::json!({"kind": "default"})
        )]));
        let r = documented_responses(&op, Alternative::Primary);
        assert!(!r.any_2xx_succeeds());
        assert_eq!(
            r.success,
            [Documented {
                status: StatusCode::Range { first_digit: 2 },
                payload: Payload::Text
            }]
        );
        assert_eq!(r.errors.len(), 1);
        assert_eq!(r.errors[0].status, StatusCode::Default);
    }

    #[test]
    fn default_beside_a_success_is_only_an_error() {
        let op = op_with(serde_json::json!([
            text(serde_json::json!({"kind": "code", "code": 200})),
            text(serde_json::json!({"kind": "default"})),
        ]));
        let r = documented_responses(&op, Alternative::Primary);
        assert_eq!(r.success.len(), 1);
        assert_eq!(r.success[0].status, StatusCode::Code { code: 200 });
        assert_eq!(r.errors.len(), 1);
    }

    #[test]
    fn statuses_rank_codes_then_ranges_then_default() {
        let mut s = [
            StatusCode::Default,
            StatusCode::Range { first_digit: 4 },
            StatusCode::Code { code: 404 },
        ];
        s.sort_by_key(|s| status_rank(*s));
        assert_eq!(s[0], StatusCode::Code { code: 404 });
        assert_eq!(s[2], StatusCode::Default);
    }
}
