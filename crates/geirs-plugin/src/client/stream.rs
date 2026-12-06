//! Streaming responses: Server-Sent Events and newline-delimited JSON
//! (`docs/writing-a-plugin.md` §8.3).
//!
//! A transport that lists [`Feature::EventStreamResponse`] or
//! [`Feature::JsonLinesResponse`] in `supports()` uses these helpers to
//! decide what a streaming operation returns, which `Accept` header it
//! sends and whether the stream runtime has to be emitted at all.
//!
//! [`Feature::EventStreamResponse`]: geirs_core::Feature::EventStreamResponse
//! [`Feature::JsonLinesResponse`]: geirs_core::Feature::JsonLinesResponse

use geirs_core::{
    EventData, Ir, Name, NamedEvent, NamedEventData, Operation, Response, ResponseContent,
    ResponseKind, TypeRef,
};

use super::names::with_words;
use super::responses::{Alternative, Payload, payload_of};

/// The framing of a streamed response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// `text/event-stream`: one [`SseEvent`](docs/ir.md) per dispatched event.
    Sse,
    /// Newline-delimited JSON: one item per non-blank line.
    Lines,
}

/// A streaming response body.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamPayload {
    pub kind: StreamKind,
    /// The media type as written in the spec.
    pub content_type: String,
    /// What each item is: for [`StreamKind::Lines`] always
    /// [`EventData::Json`]; for [`StreamKind::Sse`] the decoded `data`.
    pub data: EventData,
    /// Named events of a by-event SSE stream (see
    /// [`geirs_core::ResponseKind::EventStream`]); empty otherwise.
    pub events: Vec<NamedEvent>,
}

impl StreamPayload {
    /// The type of one item's value (`T` in `SseEvent<T>` / `JsonLines<T>`),
    /// `None` for [`EventData::Text`]. Nullability is folded in with
    /// [`super::value_type`].
    pub fn item_type(&self) -> Option<TypeRef> {
        match &self.data {
            EventData::Text => None,
            EventData::Json { ty, nullable } => Some(super::value_type(ty, *nullable)),
        }
    }

    /// `true` for a by-event stream (the runtime builds `{event, data}`
    /// objects before decoding the union).
    pub fn by_event(&self) -> bool {
        !self.events.is_empty()
    }
}

/// The streaming payload of one response content, if it is one.
pub fn stream_payload(c: &ResponseContent) -> Option<StreamPayload> {
    match &c.kind {
        ResponseKind::EventStream { data, events } => Some(StreamPayload {
            kind: StreamKind::Sse,
            content_type: c.content_type.clone(),
            data: data.clone(),
            events: events.clone(),
        }),
        ResponseKind::JsonLines { item, nullable } => Some(StreamPayload {
            kind: StreamKind::Lines,
            content_type: c.content_type.clone(),
            data: EventData::Json {
                ty: item.clone(),
                nullable: *nullable,
            },
            events: Vec::new(),
        }),
        _ => None,
    }
}

/// The streaming payload of a response: `Some` when [`payload_of`] picks a
/// stream (a JSON alternative wins over it).
pub fn stream_of(r: &Response) -> Option<StreamPayload> {
    match payload_of(r) {
        Payload::Stream(s) => Some(s),
        _ => None,
    }
}

/// The `Accept` header a streaming call sends: the content type of its
/// first streaming success response. `None` for every other operation
/// (their requests are unchanged).
pub fn accept_header(op: &Operation) -> Option<String> {
    op.responses
        .iter()
        .filter(|r| r.status.is_success())
        .find_map(stream_of)
        .map(|s| s.content_type)
}

/// The stream a response offers beside its primary content
/// (`I-STREAM-ALTERNATIVE`): its first streaming content, when the primary
/// content ([`Response::primary_content`]) is not a stream itself.
pub fn stream_alternative(r: &Response) -> Option<StreamPayload> {
    if stream_of(r).is_some() {
        return None;
    }
    r.contents.iter().find_map(stream_payload)
}

/// The stream alternative of an operation: its only 2xx response has one.
pub fn op_stream_alternative(op: &Operation) -> Option<StreamPayload> {
    let mut ok = op.responses.iter().filter(|r| r.status.is_success());
    match (ok.next(), ok.next()) {
        (Some(r), None) => stream_alternative(r),
        _ => None,
    }
}

/// The method name of the stream alternative of the method `name`
/// (`complete` becomes `complete stream`).
pub fn stream_method_name(name: &Name) -> Name {
    with_words(name, &["stream".to_owned()])
}

/// The `Accept` header a method of `alternative` sends: for
/// [`Alternative::Primary`] [`accept_header`]; for [`Alternative::Stream`] the
/// content type of the alternative (`None` without one).
pub fn accept_header_of(op: &Operation, alternative: Alternative) -> Option<String> {
    match alternative {
        Alternative::Primary => accept_header(op),
        Alternative::Stream => op_stream_alternative(op).map(|s| s.content_type),
    }
}

/// Streams of `op` as the client sees them: the primary stream and the
/// alternative.
fn op_streams(op: &Operation) -> impl Iterator<Item = StreamPayload> + '_ {
    op.responses
        .iter()
        .filter_map(|r| stream_of(r).or_else(|| stream_alternative(r)))
}

fn any_stream(ir: &Ir, kind: StreamKind) -> bool {
    ir.operations
        .iter()
        .flat_map(op_streams)
        .any(|s| s.kind == kind)
}

/// `true` when some operation streams SSE: emit the SSE decoder and its
/// dependencies only then (existing outputs stay unchanged).
pub fn uses_event_stream(ir: &Ir) -> bool {
    any_stream(ir, StreamKind::Sse)
}

/// `true` when some operation streams JSON lines.
pub fn uses_json_lines(ir: &Ir) -> bool {
    any_stream(ir, StreamKind::Lines)
}

/// `true` when some operation streams by event (the runtime needs the
/// event table).
pub fn uses_event_union(ir: &Ir) -> bool {
    ir.operations
        .iter()
        .flat_map(op_streams)
        .any(|s| s.by_event())
}

/// The word a runtime table uses for an [`NamedEventData`].
pub fn event_kind_word(k: NamedEventData) -> &'static str {
    match k {
        NamedEventData::Json => "json",
        NamedEventData::Text => "text",
        NamedEventData::Absent => "none",
    }
}

/// The `(event name, data kind word)` rows of a by-event stream, in IR
/// order (what a runtime table is built from).
pub fn event_decl_table(events: &[NamedEvent]) -> Vec<(String, &'static str)> {
    events
        .iter()
        .map(|e| (e.wire_name.clone(), event_kind_word(e.data)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{
        Documented, Payload, ResponseTypes, ShapeKind, documented_responses, plan_responses_with,
    };

    fn streaming_ir() -> Ir {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/specs/streaming/openapi.yaml");
        let (out, diags) = geirs_normalize::normalize_path(&path, &Default::default());
        assert!(!diags.has_errors(), "{diags:?}");
        out.expect("ir").ir
    }

    fn op<'a>(ir: &'a Ir, id: &str) -> &'a Operation {
        ir.operations.iter().find(|o| o.id == id).expect("op")
    }

    fn shape_of(op: &Operation, alternative: Alternative) -> (ShapeKind, Vec<String>) {
        let mut json = |t: &TypeRef| format!("{t:?}");
        let plan = plan_responses_with(
            op,
            ResponseTypes {
                text: "String",
                bytes: "Bytes",
                json: &mut json,
                status_words: ("S", "Other"),
                event_stream: &|i| format!("EventStream<{i}>"),
                json_lines: &|i| format!("JsonLines<{i}>"),
            },
            &mut |k| k,
            alternative,
        );
        let errors = plan.errors.iter().map(|e| e.case.clone()).collect();
        (plan.shape, errors)
    }

    #[test]
    fn a_stream_beside_json_is_an_alternative() {
        let ir = streaming_ir();
        let complete = op(&ir, "complete");
        let alt = op_stream_alternative(complete).expect("alternative");
        assert_eq!(alt.kind, StreamKind::Sse);
        assert_eq!(alt.content_type, "text/event-stream");
        // The primary payload stays JSON; the stream is not primary.
        assert!(stream_of(&complete.responses[0]).is_none());
        assert_eq!(accept_header(complete), None);
        assert_eq!(
            accept_header_of(complete, Alternative::Stream).as_deref(),
            Some("text/event-stream")
        );
        let (primary, _) = shape_of(complete, Alternative::Primary);
        assert!(matches!(primary, ShapeKind::Value(_)), "{primary:?}");
        let (stream, errors) = shape_of(complete, Alternative::Stream);
        assert!(
            matches!(
                stream,
                ShapeKind::Stream {
                    kind: StreamKind::Sse,
                    ..
                }
            ),
            "{stream:?}"
        );
        assert_eq!(errors, ["Other"]);
        let either = op_stream_alternative(op(&ir, "stream_or_json")).expect("alternative");
        assert_eq!(either.kind, StreamKind::Lines);
        // A pure stream and a plain operation have none.
        assert!(op_stream_alternative(op(&ir, "stream_text")).is_none());
        assert!(op_stream_alternative(op(&ir, "stream_rows")).is_none());
        assert_eq!(
            accept_header_of(op(&ir, "stream_rows"), Alternative::Primary).as_deref(),
            Some("application/x-ndjson")
        );
        // The Stream variant of an operation without an alternative is the
        // primary plan.
        assert_eq!(
            shape_of(op(&ir, "stream_chat"), Alternative::Stream),
            shape_of(op(&ir, "stream_chat"), Alternative::Primary)
        );
        // Without words, the stream alternative's one success is the stream
        // and its headers are not typed.
        let plain = documented_responses(complete, Alternative::Stream);
        assert_eq!(plain.stream(), Some(&alt));
        assert!(!plain.headers);
        assert!(!plain.returns_struct());
        assert!(
            documented_responses(complete, Alternative::Primary)
                .stream()
                .is_none()
        );
        assert!(matches!(
            documented_responses(complete, Alternative::Primary).success[..],
            [Documented {
                payload: Payload::Json { .. },
                ..
            }]
        ));
    }

    #[test]
    fn alternatives_count_for_the_runtime_gates() {
        let mut ir = streaming_ir();
        // Keep only the two JSON+stream operations.
        ir.operations
            .retain(|o| matches!(o.id.as_str(), "complete" | "stream_or_json"));
        assert!(uses_event_stream(&ir));
        assert!(uses_json_lines(&ir));
        assert!(!uses_event_union(&ir));
        ir.operations.retain(|o| o.id == "stream_or_json");
        assert!(!uses_event_stream(&ir));
        assert!(uses_json_lines(&ir));
    }

    #[test]
    fn stream_method_names_append_the_word() {
        let n = Name::new("complete_json");
        assert_eq!(stream_method_name(&n).snake(), "complete_json_stream");
    }

    #[test]
    fn kind_words() {
        let t = event_decl_table(&[
            NamedEvent {
                wire_name: "a".into(),
                data: NamedEventData::Json,
            },
            NamedEvent {
                wire_name: "b".into(),
                data: NamedEventData::Absent,
            },
        ]);
        assert_eq!(t, vec![("a".into(), "json"), ("b".into(), "none")]);
    }
}
