//! What the client of each operation looks like, decided from the IR, the
//! type mapper and the names the models declare. `codegen.rs` renders it;
//! the conformance runner generator (`crate::conformance`) calls the
//! generated methods from the same plan, so the two cannot drift apart.
//!
//! Decisions:
//!
//! - one method per supported request content (`login`, `loginJSON`): the
//!   first content keeps the operation's name, the others get a suffix from
//!   their media type;
//! - parameters are arguments in IR order (path first), optional ones with a
//!   `nil` default, then the body, then `options: RequestOptions`;
//! - an inline multipart/form schema becomes `<Method>Body` (one property
//!   per part); a named one is passed as the model;
//! - one success response without declared headers: its payload is the
//!   return value; several, or declared headers: `<Operation>Response`
//!   (`statusCode`, `headers`, `body: <Operation>ResponseBody`).
//!
//! Every type name the client adds is checked against the names the models
//! declare and gets a number when taken: fixed names (`Client`, `APIError`,
//! ...) are then reported as `I-NAME-COLLISION`, per-operation names
//! silently.

use std::collections::BTreeSet;

pub use geirs_plugin::client::RequestResponsePlan as ResponsePlan;
pub use geirs_plugin::client::{
    BodyPlan, BodyPlanKind, ClientSyntax, Holder, MethodPlan, OpPlan, ParamPlan, PartPlan,
    PartValue, Payload, Plan, ResponseItem, SchemeKind, SchemePlan, Shape, TextForm, ValueEncoding,
    is_form_only_with_files,
};
use geirs_plugin::{Code, EmitCtx};

use crate::naming::{SHADOWING_TYPES, unescape};

/// The type names every client declares (the credentials only when a scheme
/// needs them, but all are reserved).
pub const FIXED_NAMES: &[&str] = &[
    "Client",
    "RequestOptions",
    "Timeout",
    "Credentials",
    "HTTPHeaders",
    "APIError",
    "UnexpectedStatusError",
    "DecodeError",
    "MissingCredentialsError",
    "GeirsWire",
];

/// The stream types the client of a spec with an event stream declares.
pub const SSE_NAMES: &[&str] = &["SseEvent", "EventStream"];

/// The stream type the client of a spec with JSON lines declares.
pub const LINES_NAMES: &[&str] = &["JsonLines"];

/// Names of free functions and values the generated method bodies use; an
/// argument with one of these names keeps its label and gets another local
/// name.
pub const BODY_NAMES: &[&str] = &[
    "encodeText",
    "decodeText",
    "decodeValue",
    "print",
    "min",
    "max",
    "type",
    "String",
    "Data",
];

/// Argument names (label and local name) the signature reserves.
pub const RESERVED_ARGS: &[&str] = &["options", "body", "form"];

/// Members of `Client` a method name must not take.
pub const CLIENT_MEMBERS: &[&str] = &["baseURL", "session"];

/// The words of the Swift client for the shared request plan.
struct Syntax {
    /// Some operation returns an event stream.
    sse: bool,
    /// Some operation returns JSON lines.
    lines: bool,
}

impl ClientSyntax for Syntax {
    fn unescape<'s>(&self, ident: &'s str) -> &'s str {
        unescape(ident)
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

    /// A model's storage twin `_Name` is reserved too.
    fn claim_model_type(&self, name: String, taken: &mut BTreeSet<String>) {
        taken.insert(format!("_{name}"));
        taken.insert(name);
    }

    /// The label is the cased name, made unique; a label the method bodies
    /// use keeps its label and gets another local name.
    fn argument(&self, mut label: String, taken: &BTreeSet<String>) -> (String, String) {
        while taken.contains(self.unescape(&label)) {
            label = self.underscored(&label);
        }
        let name = if BODY_NAMES.contains(&self.unescape(&label)) {
            self.underscored(&label)
        } else {
            label.clone()
        };
        (label, name)
    }

    fn bytes_ty(&self) -> &'static str {
        "Data"
    }

    fn array_ty(&self, item: &Code) -> Code {
        Code::wrap("[", item, "]")
    }

    fn none(&self) -> &'static str {
        "nil"
    }

    fn status_words(&self) -> (&'static str, &'static str) {
        ("status", "other")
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

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTAX: Syntax = Syntax {
        sse: false,
        lines: false,
    };

    #[test]
    fn underscores_drop_backticks() {
        assert_eq!(SYNTAX.underscored("`default`"), "default_");
        assert_eq!(SYNTAX.underscored("body"), "body_");
    }

    #[test]
    fn a_body_name_keeps_its_label() {
        let taken = BTreeSet::new();
        assert_eq!(
            SYNTAX.argument("type".into(), &taken),
            ("type".to_owned(), "type_".to_owned())
        );
        let taken = BTreeSet::from(["id".to_owned()]);
        assert_eq!(
            SYNTAX.argument("id".into(), &taken),
            ("id_".to_owned(), "id_".to_owned())
        );
    }
}
