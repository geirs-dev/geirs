//! What the client of each operation looks like, decided from the IR, the
//! type mapper and the names the models declare. `codegen.rs` renders it;
//! the conformance runner generator (`crate::conformance`) calls the
//! generated methods from the same plan, so the two cannot drift apart.
//!
//! Decisions:
//!
//! - one method per supported request content (`login`, `loginJson`): the
//!   first content keeps the operation's name, the others get a suffix from
//!   their media type;
//! - parameters are arguments in IR order (path first), optional ones with a
//!   `null` default, then the body, then `options: RequestOptions`;
//! - an inline multipart/form schema becomes `<Method>Body` (one property
//!   per part); a named one is passed as the model;
//! - one success response without declared headers: its payload is the
//!   return value; several, or declared headers: `<Operation>Response`
//!   (`statusCode`, `headers`, `body: <Operation>ResponseBody`).
//!
//! Every type name the client adds is checked against the names the models
//! declare and gets a number when taken: fixed names (`Client`,
//! `ApiException`, ...) are then reported as `I-NAME-COLLISION`,
//! per-operation names silently.

pub use geirs_plugin::client::RequestResponsePlan as ResponsePlan;
pub use geirs_plugin::client::{
    BodyPlan, BodyPlanKind, ClientSyntax, Holder, MethodPlan, OpPlan, ParamPlan, PartPlan,
    PartValue, Payload, Plan, ResponseItem, SchemeKind, SchemePlan, Shape, StatusTest, TextForm,
    ValueEncoding, is_form_only_with_files,
};
use geirs_plugin::{Code, EmitCtx};
use std::collections::BTreeSet;

use crate::naming::{SHADOWING_TYPES, unescape};

/// The type names every client declares (the credentials only when a scheme
/// needs them, but all are reserved).
pub const FIXED_NAMES: &[&str] = &[
    "Client",
    "RequestOptions",
    "Credentials",
    "ResponseException",
    "ApiException",
    "UnexpectedStatusException",
    "DecodeException",
    "MissingCredentialsException",
    "GeirsWire",
];

/// [`FIXED_NAMES`] and the stream types the client of a spec with an event
/// stream (`SseEvent`, `EventStream`) declares.
pub const FIXED_NAMES_SSE: &[&str] = &[
    "Client",
    "RequestOptions",
    "Credentials",
    "ResponseException",
    "ApiException",
    "UnexpectedStatusException",
    "DecodeException",
    "MissingCredentialsException",
    "GeirsWire",
    "SseEvent",
    "EventStream",
];

/// [`FIXED_NAMES`] and `JsonLines`: the client of a spec with JSON lines.
pub const FIXED_NAMES_LINES: &[&str] = &[
    "Client",
    "RequestOptions",
    "Credentials",
    "ResponseException",
    "ApiException",
    "UnexpectedStatusException",
    "DecodeException",
    "MissingCredentialsException",
    "GeirsWire",
    "JsonLines",
];

/// [`FIXED_NAMES_SSE`] and `JsonLines`.
pub const FIXED_NAMES_BOTH: &[&str] = &[
    "Client",
    "RequestOptions",
    "Credentials",
    "ResponseException",
    "ApiException",
    "UnexpectedStatusException",
    "DecodeException",
    "MissingCredentialsException",
    "GeirsWire",
    "SseEvent",
    "EventStream",
    "JsonLines",
];

/// Names the generated method bodies use unqualified (the codec's helpers,
/// the roots of qualified names): a parameter with one of these names would
/// shadow them, so it takes a trailing `_` (Kotlin has no separate argument
/// label).
pub const BODY_NAMES: &[&str] = &[
    "defaultJson",
    "encodeText",
    "decodeText",
    "kotlinx",
    "kotlin",
    "java",
    "okhttp3",
    "okio",
];

/// Argument names the signature reserves.
pub const RESERVED_ARGS: &[&str] = &["options", "body", "form"];

/// Members of `Client` (its properties and those of `Any`) a method name must
/// not take.
pub const CLIENT_MEMBERS: &[&str] = &["baseUrl", "httpClient", "equals", "hashCode", "toString"];

/// The words of the Kotlin client for the shared request plan.
struct Syntax {
    /// Some operation returns an event stream (`SseEvent` and `EventStream`
    /// are declared).
    sse: bool,
    /// Some operation returns JSON lines (`JsonLines` is declared).
    lines: bool,
}

impl ClientSyntax for Syntax {
    fn unescape<'s>(&self, ident: &'s str) -> &'s str {
        unescape(ident)
    }

    fn fixed_names(&self) -> Vec<&'static str> {
        match (self.sse, self.lines) {
            (false, false) => FIXED_NAMES,
            (true, false) => FIXED_NAMES_SSE,
            (false, true) => FIXED_NAMES_LINES,
            (true, true) => FIXED_NAMES_BOTH,
        }
        .to_vec()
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

    /// Kotlin has no argument label: a name taken or used by the bodies is
    /// renamed, label and local name alike.
    fn argument(&self, mut base: String, taken: &BTreeSet<String>) -> (String, String) {
        while taken.contains(self.unescape(&base)) || BODY_NAMES.contains(&self.unescape(&base)) {
            base = self.underscored(&base);
        }
        (base.clone(), base)
    }

    fn bytes_ty(&self) -> &'static str {
        "ByteArray"
    }

    fn array_ty(&self, item: &Code) -> Code {
        Code::wrap("List<", item, ">")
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
        sse: geirs_plugin::client::uses_event_stream(cx.ir),
        lines: geirs_plugin::client::uses_json_lines(cx.ir),
    };
    geirs_plugin::client::plan_client(cx, &syntax)
}

/// A `when` branch pattern for a status test (`404`, `in 400..499`,
/// `!in 200..299`).
pub fn pattern(test: StatusTest) -> String {
    match test {
        StatusTest::Exact(code) => code.to_string(),
        StatusTest::Range { lo, hi } => format!("in {lo}..{hi}"),
        StatusTest::Outside2xx => "!in 200..299".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_drop_backticks_and_dodge_the_bodies_names() {
        let taken = BTreeSet::from(["id".to_owned()]);
        let syntax = Syntax {
            sse: false,
            lines: false,
        };
        assert_eq!(syntax.underscored("`default`"), "default_");
        assert_eq!(syntax.underscored("body"), "body_");
        assert_eq!(syntax.argument("id".into(), &taken).0, "id_");
        assert_eq!(syntax.argument("okio".into(), &taken).1, "okio_");
    }
}
