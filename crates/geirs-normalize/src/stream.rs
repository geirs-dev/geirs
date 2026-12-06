//! Streaming responses: `text/event-stream` and newline-delimited JSON
//! (`docs/ir.md` §11, ADR `ir-streaming-responses`).
//!
//! Only 2xx responses are lowered here; other statuses keep the old
//! handling (`text/event-stream` is text, the JSON-lines types are bytes).
//!
//! Where the item schema lives:
//!
//! - `itemSchema` (OpenAPI 3.2 media type field, accepted in 3.0/3.1 too);
//! - else `schema`: for JSON lines an `array` schema stands for its items,
//!   any other schema for one item; for SSE an object with only the
//!   properties `event`, `data`, `id`, `retry` (and `data`) is an event
//!   object, otherwise the schema is the type of `data`.
//!
//! Named SSE events (a `oneOf`/`anyOf` of event objects whose `event` is a
//! `const`, or one such object) become an adjacently tagged union
//! (`tag = "event"`, `content = "data"`) the runtime fills with
//! `{"event": name, "data": ...}` before calling the union codec.

use geirs_core::diag::codes;
use geirs_core::{
    EventData, Name, NamedEvent, NamedEventData, ResponseKind, TagStyle, TaggedUnionDef, TypeKind,
    TypeOrigin, TypeRef, UnionVariant, VariantPayload,
};
use geirs_openapi::{self as oa, Schema, SchemaType};

use crate::context::Ctx;
use crate::hoist::{ScopeNames, join, words};
use crate::lower::{self, Use};
use crate::nullable::fold;
use crate::resolve;
use crate::unions::value_payload;

/// Which stream framing a media type announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamMedia {
    Sse,
    Lines,
}

/// Classifies a content type (case-insensitive, parameters ignored).
pub(crate) fn stream_media(content_type: &str) -> Option<StreamMedia> {
    let ct = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match ct.as_str() {
        "text/event-stream" => Some(StreamMedia::Sse),
        "application/x-ndjson"
        | "application/ndjson"
        | "application/jsonl"
        | "application/x-jsonlines"
        | "application/json-seq" => Some(StreamMedia::Lines),
        _ if ct.ends_with("+json-seq") => Some(StreamMedia::Lines),
        _ => None,
    }
}

/// Where the response is: its operation's words, the status words and the
/// media type.
pub(crate) struct Where<'a> {
    pub op_words: &'a [String],
    pub status_words: &'a [String],
    pub ct: &'a str,
    pub mt: &'a oa::MediaType,
}

/// Lowers a 2xx streaming media type. `None` after an error diagnostic.
pub(crate) fn lower_stream(
    ctx: &mut Ctx<'_>,
    media: StreamMedia,
    at: &Where<'_>,
) -> Option<ResponseKind> {
    match media {
        StreamMedia::Lines => Some(json_lines(ctx, at)),
        StreamMedia::Sse => event_stream(ctx, at),
    }
}

/// The schema as the stream rules look at it: `$ref`s followed, nullability
/// folded.
fn inspect(ctx: &mut Ctx<'_>, s: &Schema) -> Option<Schema> {
    let s = if resolve::is_pure_ref(s) {
        resolve::deref_chain(ctx, s)?
    } else {
        s.clone()
    };
    Some(fold(ctx, &s).schema)
}

fn is_array(s: &Schema) -> bool {
    s.types == [SchemaType::Array] && s.items.is_some()
}

fn item_note(ctx: &mut Ctx<'_>, at: &Where<'_>, what: &str) {
    ctx.diags.emit(
        codes::I_STREAM_ITEM_SCHEMA,
        &at.mt.pointer,
        format!(
            "`{}`: `schema` is read as {what}; use `itemSchema` to say it explicitly",
            at.ct
        ),
    );
}

// -- JSON lines -------------------------------------------------------------

fn json_lines(ctx: &mut Ctx<'_>, at: &Where<'_>) -> ResponseKind {
    let item_words = join(at.op_words, &join(at.status_words, &["item".to_owned()]));
    let item = if let Some(s) = &at.mt.item_schema {
        Some(s.clone())
    } else if let Some(s) = &at.mt.schema {
        match inspect(ctx, s) {
            Some(i) if is_array(&i) => {
                item_note(ctx, at, "an array whose items are the stream items");
                i.items.as_deref().cloned()
            }
            _ => {
                item_note(ctx, at, "the schema of one item");
                Some(s.clone())
            }
        }
    } else {
        None
    };
    match item {
        Some(s) => {
            let u = lower::lower_use(ctx, &s, &item_words);
            ResponseKind::JsonLines {
                item: u.ty,
                nullable: u.nullable,
            }
        }
        None => ResponseKind::JsonLines {
            item: TypeRef::json_value(),
            nullable: false,
        },
    }
}

// -- Server-Sent Events -----------------------------------------------------

const EVENT_FIELDS: &[&str] = &["event", "data", "id", "retry"];

/// An object schema shaped like an SSE event: only event fields, with
/// `data` and/or `event`.
fn is_event_object(s: &Schema) -> bool {
    !s.properties.is_empty()
        && s.one_of.is_none()
        && s.any_of.is_none()
        && s.all_of.is_none()
        && s.properties
            .keys()
            .all(|k| EVENT_FIELDS.contains(&k.as_str()))
        && (s.properties.contains_key("data") || s.properties.contains_key("event"))
}

/// The single string `const` (or one-value `enum`) of an `event` property.
fn event_const(ctx: &mut Ctx<'_>, s: &Schema) -> Option<String> {
    let p = inspect(ctx, s.properties.get("event")?)?;
    if let Some(c) = p.const_value.as_ref().and_then(|v| v.as_str()) {
        return Some(c.to_owned());
    }
    match p.enum_values.as_deref() {
        Some([v]) => v.as_str().map(str::to_owned),
        _ => None,
    }
}

/// How an event's `data` property is decoded.
enum Data {
    Text,
    Json(Box<Use>),
}

/// `data` schema → how it is read. `None` after an error diagnostic.
fn data_of(ctx: &mut Ctx<'_>, s: Option<&Schema>, ptr: &str, words: &[String]) -> Option<Data> {
    let Some(s) = s else {
        return Some(Data::Text);
    };
    let i = inspect(ctx, s)?;
    if let Some(cs) = &i.content_schema {
        return Some(Data::Json(Box::new(lower::lower_use(ctx, cs, words))));
    }
    let stringy = i.is_empty() || i.types == [SchemaType::String];
    if let Some(m) = &i.content_media_type {
        if m.to_ascii_lowercase().contains("json") {
            return Some(Data::Json(Box::new(Use {
                ty: TypeRef::json_value(),
                nullable: false,
                schema: i,
            })));
        }
        if !stringy {
            ctx.diags.emit(
                codes::E_STREAM_INVALID,
                ptr,
                format!("an event `data` with `contentMediaType: {m}` must be a string schema"),
            );
            return None;
        }
    }
    if stringy {
        Some(Data::Text)
    } else {
        Some(Data::Json(Box::new(lower::lower_use(ctx, s, words))))
    }
}

fn stream_data(d: Data) -> EventData {
    match d {
        Data::Text => EventData::Text,
        Data::Json(u) => EventData::Json {
            ty: u.ty,
            nullable: u.nullable,
        },
    }
}

fn event_stream(ctx: &mut Ctx<'_>, at: &Where<'_>) -> Option<ResponseKind> {
    let ptr = at.mt.pointer.as_str();
    let by_item = at.mt.item_schema.is_some();
    let Some(source) = at.mt.item_schema.as_ref().or(at.mt.schema.as_ref()) else {
        return Some(ResponseKind::EventStream {
            data: EventData::Text,
            events: Vec::new(),
        });
    };
    let inspected = inspect(ctx, source)?;

    // 1. Event members: a union of event objects, or one event object.
    let union_members: Option<Vec<Schema>> = {
        let list = inspected
            .one_of
            .as_ref()
            .or(inspected.any_of.as_ref())
            .cloned();
        match list {
            Some(list) => {
                let mut members = Vec::new();
                let mut all = true;
                for m in &list {
                    match inspect(ctx, m) {
                        Some(i) if is_event_object(&i) => members.push(i),
                        _ => all = false,
                    }
                }
                all.then_some(members)
            }
            None => None,
        }
    };
    let single = union_members.is_none() && is_event_object(&inspected);
    if single && !by_item {
        item_note(ctx, at, "an SSE event object");
    }
    let members = match (union_members, single) {
        (Some(m), _) => Some(m),
        (None, true) => Some(vec![inspected.clone()]),
        _ => None,
    };

    if let Some(members) = members {
        let one = members.len() == 1;
        let named = {
            let mut out = Vec::new();
            for m in &members {
                out.push(event_const(ctx, m));
            }
            out
        };
        if one && named[0].is_none() {
            // One event object without a fixed `event`: every event carries
            // `data` read as described.
            let words = join(at.op_words, &join(at.status_words, &["data".to_owned()]));
            let d = data_of(ctx, members[0].properties.get("data"), ptr, &words)?;
            return Some(ResponseKind::EventStream {
                data: stream_data(d),
                events: Vec::new(),
            });
        }
        if named.iter().any(Option::is_none) {
            ctx.diags.emit_hint(
                codes::E_STREAM_INVALID,
                ptr,
                "every member of a union of events needs an `event` property with a single `const` (or one-value `enum`) value",
                "name each event, e.g. `event: {const: message}`",
            );
            return None;
        }
        return by_event(
            ctx,
            at,
            &inspected,
            &members,
            named.into_iter().flatten().collect(),
        );
    }

    // 2. `schema` is the type of `data`.
    let mut s = source.clone();
    if !by_item {
        if is_array(&inspected) {
            item_note(ctx, at, "an array whose items are the event `data`");
            s = inspected.items.as_deref().cloned().unwrap_or(s);
        } else if !inspected.is_empty() && inspected.types != [SchemaType::String] {
            item_note(ctx, at, "the schema of the event `data`");
        }
    }
    let words = join(at.op_words, &join(at.status_words, &["data".to_owned()]));
    let d = data_of(ctx, Some(&s), ptr, &words)?;
    Some(ResponseKind::EventStream {
        data: stream_data(d),
        events: Vec::new(),
    })
}

fn by_event(
    ctx: &mut Ctx<'_>,
    at: &Where<'_>,
    union: &Schema,
    members: &[Schema],
    names: Vec<String>,
) -> Option<ResponseKind> {
    let ptr = at.mt.pointer.as_str();
    let mut seen = std::collections::BTreeSet::new();
    for n in &names {
        if !seen.insert(n.clone()) {
            ctx.diags.emit(
                codes::E_STREAM_INVALID,
                ptr,
                format!("the event `{n}` is declared more than once"),
            );
            return None;
        }
    }
    let mut variants = Vec::new();
    let mut events = Vec::new();
    let mut scope = ScopeNames::default();
    let mut ok = true;
    for (m, wire) in members.iter().zip(&names) {
        let name = scope.unique(
            Name::for_value(wire.as_str()),
            &m.pointer,
            "variant",
            &mut ctx.diags,
        );
        let data_words = join(at.op_words, &join(&words(wire), &["data".to_owned()]));
        let (kind, payload) = match m.properties.get("data") {
            None => (NamedEventData::Absent, VariantPayload::Unit),
            Some(d) => match data_of(ctx, Some(d), ptr, &data_words) {
                Some(Data::Text) => (
                    NamedEventData::Text,
                    VariantPayload::Value {
                        ty: TypeRef::string(),
                    },
                ),
                Some(Data::Json(u)) => (NamedEventData::Json, value_payload(ctx, *u)),
                None => {
                    ok = false;
                    continue;
                }
            },
        };
        events.push(NamedEvent {
            wire_name: wire.clone(),
            data: kind,
        });
        variants.push(UnionVariant {
            tag_value: wire.clone(),
            name,
            payload,
            doc: lower::doc_of(m),
        });
    }
    if !ok {
        return None;
    }
    let id = ctx.add_hoisted(
        &join(at.op_words, &["event".to_owned()]),
        &union.pointer,
        lower::doc_of(union),
        false,
        TypeOrigin::Derived,
        TypeKind::TaggedUnion(TaggedUnionDef {
            style: TagStyle::Adjacent {
                tag: "event".to_owned(),
                content: "data".to_owned(),
            },
            variants,
            open: union.extension_bool("x-geirs-open").unwrap_or(false),
        }),
    );
    Some(ResponseKind::EventStream {
        data: EventData::Json {
            ty: TypeRef::Named { id },
            nullable: false,
        },
        events,
    })
}
