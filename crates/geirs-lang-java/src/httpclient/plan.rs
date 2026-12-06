//! What the client of each operation looks like: the shared request plan
//! (`geirs_plugin::client::plan_client`, ADR `plugin-shared-request-plan`) in Java's words.
//! `codegen.rs` renders it; the conformance runner generator
//! (`crate::conformance`) calls the generated methods from the same plan,
//! so the two cannot drift apart.
//!
//! Decisions:
//!
//! - one method per supported request content (`login`, `loginJson`): the
//!   first content keeps the operation's name, the others get a suffix from
//!   their media type;
//! - required parameters are arguments in IR order (path first); optional
//!   ones are properties of `<Operation>Params` (a fluent class; `null`
//!   sends none); then the body, then `RequestOptions options`. Overloads
//!   without `options`, and without the `Params` argument, call the full
//!   method;
//! - an inline multipart/form schema becomes the record `<Method>Body` (one
//!   component per part); a named one is passed as the model;
//! - one success response without declared headers: its payload is the
//!   return value; several, or declared headers: the record
//!   `<Operation>Response` (`statusCode`, `headers`, `body`: a sealed
//!   `Body` with one record per documented status).
//!
//! Every class name the client adds is checked against the names the
//! models declare and gets a number when taken: fixed names (`ApiClient`,
//! `ApiStatusException`, ...) are then reported as `I-NAME-COLLISION`,
//! per-operation names silently.

use std::collections::BTreeSet;

use geirs_core::TypeRef;
use geirs_plugin::client::{
    self as shared, ClientSyntax, OptionalParams, uses_event_stream, uses_json_lines,
};
pub use geirs_plugin::client::{
    BodyPlan, BodyPlanKind, Holder, MethodPlan, OpPlan, ParamPlan, PartPlan, PartValue, Payload,
    Plan, RequestResponsePlan as ResponsePlan, ResponseItem, SchemeKind, SchemePlan, Shape,
    StreamKind, StreamPayload,
};
use geirs_plugin::{Code, EmitCtx};

use crate::naming::{SHADOWING_TYPES, unescape};
use crate::types::unboxed;

/// The class names every client declares (all reserved, whether used or
/// not).
pub const FIXED_NAMES: &[&str] = &[
    "ApiClient",
    "RequestOptions",
    "ApiException",
    "ApiStatusException",
    "UnexpectedStatusException",
    "ResponseDecodeException",
    "MissingCredentialsException",
    "ApiTransportException",
    "GeirsHttp",
];

/// The class names a client adds when the API streams Server-Sent Events.
pub const SSE_NAMES: &[&str] = &["SseEvent", "EventStream"];

/// The class name a client adds when the API streams JSON lines.
pub const LINES_NAMES: &[&str] = &["JsonLines"];

/// Argument names the signatures reserve.
pub const RESERVED_ARGS: &[&str] = &["params", "body", "form", "options"];

/// Members of `ApiClient` a method name must not take.
pub const CLIENT_MEMBERS: &[&str] = &[
    "builder",
    "baseUri",
    "httpClient",
    "geirsSend",
    "geirsSendAsync",
    "geirsHttpRequest",
    "geirsAuthorize",
    "geirsCredential",
];

/// The helpers each method reserves after its name
/// ([`ClientSyntax::companions`]).
pub trait Companions {
    /// The asynchronous variant (`<name>Async`).
    fn async_name(&self) -> &str;
    /// The private helper that builds the request.
    fn request_fn(&self) -> &str;
    /// The private helper that decodes the response.
    fn response_fn(&self) -> &str;
}

impl Companions for MethodPlan<'_> {
    fn async_name(&self) -> &str {
        self.companions.first().map_or("", String::as_str)
    }

    fn request_fn(&self) -> &str {
        self.companions.get(1).map_or("", String::as_str)
    }

    fn response_fn(&self) -> &str {
        self.companions.get(2).map_or("", String::as_str)
    }
}

/// `null` is a value of the body (sent as JSON `null`).
pub fn body_is_nullable(b: &BodyPlan) -> bool {
    !b.optional
        && matches!(
            &b.kind,
            BodyPlanKind::Json {
                ty: TypeRef::Nullable { .. },
                ..
            }
        )
}

/// The stream the one success response is (the method returns
/// `EventStream<T>` / `JsonLines<T>`).
pub fn stream_payload(r: &ResponsePlan) -> Option<StreamPayload> {
    match r.shape {
        Shape::Stream { .. } => r.success.iter().find_map(|i| match &i.payload {
            Payload::Stream(s) => Some(s.clone()),
            _ => None,
        }),
        _ => None,
    }
}

/// `ident` + `_`.
fn underscored(ident: &str) -> String {
    format!("{ident}_")
}

/// Java's words for the shared plan.
struct Syntax {
    sse: bool,
    lines: bool,
}

impl ClientSyntax for Syntax {
    /// Java escapes with a trailing `_`, which a name may also end with:
    /// names are compared as written.
    fn unescape<'s>(&self, ident: &'s str) -> &'s str {
        ident
    }

    fn fixed_names(&self) -> Vec<&'static str> {
        let mut names = FIXED_NAMES.to_vec();
        if self.sse {
            names.extend(SSE_NAMES);
        }
        if self.lines {
            names.extend(LINES_NAMES);
        }
        names
    }

    fn shadowing_types(&self) -> &'static [&'static str] {
        SHADOWING_TYPES
    }

    fn client_members(&self) -> &'static [&'static str] {
        CLIENT_MEMBERS
    }

    fn reserved_args(&self) -> &'static [&'static str] {
        RESERVED_ARGS
    }

    fn optional_params(&self) -> OptionalParams {
        OptionalParams::Grouped
    }

    /// `<name>Async`, `geirs<Name>Request`, `geirs<Name>Response`.
    fn companions(&self, method: &str) -> Vec<String> {
        let mut c = method.chars();
        let pascal = c
            .next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default();
        vec![
            format!("{}Async", unescape(method)),
            format!("geirs{}Request", unescape(&pascal)),
            format!("geirs{}Response", unescape(&pascal)),
        ]
    }

    /// Two parameters of one name (a path and a query `id`) get a trailing
    /// `_`, and so does a name the signature reserves.
    fn argument(&self, mut base: String, taken: &BTreeSet<String>) -> (String, String) {
        while taken.contains(&base) {
            base = underscored(&base);
        }
        (base.clone(), base)
    }

    fn bytes_ty(&self) -> &'static str {
        "byte[]"
    }

    /// References are nullable already.
    fn optional_ty(&self, ty: &Code) -> Code {
        ty.clone()
    }

    fn present_ty(&self, ty: &Code) -> Code {
        let text = ty.to_string();
        match unboxed(&text) {
            primitive if primitive != text => Code::new(primitive),
            _ => ty.clone(),
        }
    }

    fn inline_arrays_present(&self) -> bool {
        false
    }

    fn response_body_type(&self) -> bool {
        false
    }

    fn array_ty(&self, item: &Code) -> Code {
        Code::wrap("java.util.List<", item, ">")
    }

    fn none(&self) -> &'static str {
        "null"
    }

    fn status_words(&self) -> (&'static str, &'static str) {
        ("Status", "Other")
    }
}

/// Plans the client.
pub fn plan<'a>(cx: &EmitCtx<'a>) -> Plan<'a> {
    let syntax = Syntax {
        sse: uses_event_stream(cx.ir),
        lines: uses_json_lines(cx.ir),
    };
    shared::plan_client(cx, &syntax)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn underscores_always_add_one() {
        assert_eq!(underscored("class_"), "class__");
        assert_eq!(underscored("body"), "body_");
    }
}
