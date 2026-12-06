//! Language-neutral helpers for transport backends: the decisions every
//! client planner makes the same way from the IR, before it renders a line
//! of code. They are building blocks, not a plan: a transport keeps what is
//! its language's (reserved-name tables, type expressions, argument naming,
//! imports and its own `Plan`/`OpPlan`/`ParamPlan` structs) and calls these
//! for the rest.
//!
//! | submodule | decides |
//! |---|---|
//! | `deprecation` | which methods mention a deprecated model |
//! | `encoding` | how a parameter value goes on the wire: its text and the runtime call's arguments |
//! | `names` | unique names, the fixed class names, method names (one per request content, stream alternatives) |
//! | `request` | the whole client: operations, methods, arguments, bodies (`plan_client`, `ClientSyntax`) |
//! | `responses` | what a response carries, the documented responses of an operation (with or without language words), status tests and error values |
//! | `security` | which security schemes the client needs, which credentials an operation accepts |
//! | `stream` | streaming responses: payload, `Accept` header, runtime gating |
//! | `types` | how a parameter value is serialized, which parameter fills a path segment, bytes and deprecation in types |
//!
//! Everything is re-exported flat: callers write `geirs_plugin::client::X`.
//! Everything is deterministic (`BTreeMap`/`BTreeSet`, IR order).

mod body;
mod deprecation;
mod encoding;
mod names;
mod request;
mod responses;
mod security;
mod stream;
mod types;

pub use body::{BodyDecl, BodyPlanner, PlannedBody, PlannedBodyKind, plan_body};
pub use deprecation::{body_uses_deprecated, signature_uses_deprecated, stream_uses_deprecated};
pub use encoding::{ParamEncoding, TextForm, ValueEncoding, WireArgs, param_encoding};
pub use names::{
    Dedupe, FixedNames, MethodNames, NamedMethod, body_is_optional, claim_type_names,
    content_words, method_words, request_contents, unique_number, with_words,
};
pub use request::{
    BodyPlan, BodyPlanKind, ClientSyntax, Holder, MethodPlan, OpPlan, OptionalParams, ParamPlan,
    PartPlan, PartValue, Plan, ResponsePlan as RequestResponsePlan, Shape, StreamAlternative,
    plan_client,
};
pub use responses::{
    Alternative, Documented, ErrorValue, Payload, ResponseItem, ResponsePlan, ResponseTypes,
    Responses, ShapeKind, StatusTest, documented_responses, payload_of, plan_responses_with,
    status_label, status_name, status_rank, value_type,
};
pub use security::{
    Alternatives, SchemeKind, SchemePlan, alternatives, plan_schemes, used_schemes,
};
pub use stream::{
    StreamKind, StreamPayload, accept_header, accept_header_of, event_decl_table, event_kind_word,
    op_stream_alternative, stream_alternative, stream_method_name, stream_of, stream_payload,
    uses_event_stream, uses_event_union, uses_json_lines,
};
pub use types::{
    ParamShape, has_bytes, is_bytes_part, is_form_only_def, is_form_only_with_files, is_path_param,
    mentions_deprecated, param_shape, part_item,
};
