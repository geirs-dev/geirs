//! What the client of each operation looks like: the shared request plan
//! (`geirs_plugin::client::plan_client`, ADR `plugin-shared-request-plan`) in Go's words.
//! `codegen.rs` renders it; the conformance runner generator
//! (`crate::conformance`) calls the generated methods from the same plan,
//! so the two cannot drift apart.
//!
//! Decisions:
//!
//! - one method per supported request content (`Login`, `LoginJSON`): the
//!   first content keeps the operation's name, the others get a suffix from
//!   their media type;
//! - required parameters are arguments; optional ones are fields of
//!   `<Operation>Params` (pointers, slices and maps as they are); then the
//!   body;
//! - an inline multipart/form schema becomes `<Method>Body` (one field per
//!   part); a named one is passed as the model;
//! - one success response without declared headers: its payload is the
//!   return value; several, or declared headers: `*<Operation>Response`.
//!
//! Every exported name the client adds is checked against the names the
//! model backend declares ([`Output::declared`]) and gets a
//! number suffix when taken: fixed names (`Client`, `APIError`, ...; a
//! schema named `ApiError` is common) are then reported as
//! `I-NAME-COLLISION`, per-operation names (`<Operation>Params`, ...)
//! silently.

use std::collections::BTreeSet;

use geirs_core::{Ir, Name, TypeRef};
use geirs_plugin::client::{self as shared, BodyDecl, ClientSyntax, OptionalParams};
pub use geirs_plugin::client::{
    BodyPlan, BodyPlanKind, MethodPlan, OpPlan, ParamPlan, PartPlan, PartValue, Payload, Plan,
    RequestResponsePlan as ResponsePlan, ResponseItem, SchemeKind, SchemePlan, Shape,
    is_form_only_with_files,
};
use geirs_plugin::{Code, Dedupe, EmitCtx, Naming, Output};

use crate::options::{GoOptions, NullableStrategy};

/// The exported names every client declares (the auth options only when a
/// scheme of their kind is used, but they are always reserved).
pub const FIXED_NAMES: &[&str] = &[
    "Client",
    "Option",
    "NewClient",
    "WithHTTPClient",
    "WithRequestEditor",
    "WithCookie",
    "WithBearerToken",
    "WithBasicAuth",
    "WithAPIKey",
    "WithDefaults",
    "RequestOption",
    "WithHeader",
    "WithTimeout",
    "APIError",
    "DecodeError",
    "ErrMissingCredentials",
];

/// The exported names of the stream runtime, each reserved only when some
/// operation streams (so other outputs are unchanged).
pub const SSE_NAMES: &[&str] = &["SseEvent", "EventStream"];
/// See [`SSE_NAMES`].
pub const LINES_NAMES: &[&str] = &["JsonLines"];

/// [`FIXED_NAMES`] and the stream names the spec needs.
pub fn fixed_names(ir: &Ir) -> Vec<&'static str> {
    let mut names = FIXED_NAMES.to_vec();
    if shared::uses_event_stream(ir) {
        names.extend_from_slice(SSE_NAMES);
    }
    if shared::uses_json_lines(ir) {
        names.extend_from_slice(LINES_NAMES);
    }
    names
}

/// Package names the client's code refers to; never used for arguments.
pub const IMPORT_NAMES: &[&str] = &[
    "base64",
    "bufio",
    "bytes",
    "context",
    "errors",
    "fmt",
    "http",
    "io",
    "json",
    "jsontext",
    "multipart",
    "strconv",
    "strings",
    "textproto",
    "time",
    "url",
    "uuid",
];

/// Locals of the generated methods (and the receiver); never used for
/// arguments.
pub const LOCALS: &[&str] = &[
    "body", "buf", "c", "ctx", "data", "err", "form", "item", "items", "mw", "ok", "op", "opts",
    "out", "pairs", "params", "parsed", "rb", "resp", "s", "t", "v",
];

/// Unexported package-level names `client.go` declares.
pub const HELPERS: &[&str] = &[
    "apiError",
    "authScheme",
    "bodyError",
    "cookieArray",
    "cookieObject",
    "decodeError",
    "escapeQuery",
    "flattenPairs",
    "formEncode",
    "headerArray",
    "headerObject",
    "joinPath",
    "joinQuery",
    "lineReader",
    "namedEvent",
    "newEventStream",
    "newJsonLines",
    "newLineReader",
    "newRequestBuilder",
    "objectPairs",
    "paramError",
    "paramStyle",
    "queryDelimiter",
    "quoteEscaper",
    "readResponse",
    "requestBuilder",
    "requestOptions",
    "securitySchemes",
    "streamBody",
    "styleDeepObject",
    "styleForm",
    "styleLabel",
    "styleMatrix",
    "stylePipeDelimited",
    "styleSimple",
    "styleSpaceDelimited",
    "textPair",
    "writeFilePart",
    "writePart",
];

/// How Go holds a value: the shared plan's [`shared::Holder`], with "may be
/// absent" spelled as a pointer or as a slice or map held as is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// `T`: always present.
    Value,
    /// `*T`: `nil` is absent.
    Pointer,
    /// A slice or a map held as is: `nil` is absent.
    Nilable,
    /// `Nullable[T]` (a model field, `nullable = "generic"`): only a value
    /// is sent.
    Nullable,
}

/// The [`Holder`] of a parameter or a form part.
pub trait GoHolder {
    fn go_holder(&self) -> Holder;
}

impl GoHolder for ParamPlan<'_> {
    fn go_holder(&self) -> Holder {
        match self.holder {
            shared::Holder::Value => Holder::Value,
            shared::Holder::Optional if is_collection(&self.param.ty) => Holder::Nilable,
            shared::Holder::Optional => Holder::Pointer,
            shared::Holder::Nullable => Holder::Nullable,
        }
    }
}

impl GoHolder for PartPlan<'_> {
    fn go_holder(&self) -> Holder {
        match self.holder {
            shared::Holder::Value => Holder::Value,
            shared::Holder::Optional => Holder::Pointer,
            shared::Holder::Nullable => Holder::Nullable,
        }
    }
}

/// `client.go` must declare `FileUpload`: inline parts need it and the
/// models do not declare it.
pub fn declare_file_upload(plan: &Plan, out: &Output) -> bool {
    plan.inline_uploads && !out.declared().contains("FileUpload")
}

/// `true` for types held as they are when optional (`nil` is absent).
fn is_collection(ty: &TypeRef) -> bool {
    matches!(ty, TypeRef::Array { .. } | TypeRef::Map { .. })
}

/// Go's words for the shared plan.
struct Syntax {
    fixed: Vec<&'static str>,
    /// The names the model backend declares.
    models: BTreeSet<String>,
    /// Names arguments never take: what method bodies refer to.
    reserved: BTreeSet<String>,
    /// `nullable = "generic"`.
    generic: bool,
}

impl ClientSyntax for Syntax {
    fn unescape<'s>(&self, ident: &'s str) -> &'s str {
        ident
    }

    fn fixed_names(&self) -> Vec<&'static str> {
        self.fixed.clone()
    }

    fn shadowing_types(&self) -> &'static [&'static str] {
        &[]
    }

    fn client_members(&self) -> &'static [&'static str] {
        &[]
    }

    fn reserved_args(&self) -> &'static [&'static str] {
        &[]
    }

    /// The declared names ([`Self::reserve_types`]) stand for the models'
    /// definitions.
    fn claim_model_type(&self, _name: String, _taken: &mut BTreeSet<String>) {}

    fn reserve_types(&self, taken: &mut BTreeSet<String>) {
        taken.extend(self.models.iter().cloned());
        taken.insert("FileUpload".to_owned());
    }

    fn optional_params(&self) -> OptionalParams {
        OptionalParams::Grouped
    }

    fn params_field(&self, naming: &dyn Naming, name: &Name, taken: &BTreeSet<String>) -> String {
        let mut taken = taken.clone();
        shared::unique_number(&mut taken, &naming.field_name(name))
    }

    fn argument(&self, base: String, taken: &BTreeSet<String>) -> (String, String) {
        let mut taken: BTreeSet<String> = taken.union(&self.reserved).cloned().collect();
        let name = Dedupe::Underscore.claim(&mut taken, &base);
        (name.clone(), name)
    }

    fn bytes_ty(&self) -> &'static str {
        "[]byte"
    }

    fn response_bytes_ty(&self) -> &'static str {
        "io.ReadCloser"
    }

    fn string_ty(&self) -> &'static str {
        "string"
    }

    fn optional_ty(&self, ty: &Code) -> Code {
        Code::wrap("*", ty, "")
    }

    fn optional_param_ty(&self, ty: &Code, ir_ty: &TypeRef) -> Code {
        if is_collection(ir_ty) {
            ty.clone()
        } else {
            self.optional_ty(ty)
        }
    }

    fn nullable_ty(&self, ty: &Code) -> Code {
        Code::concat([&Code::generated("Nullable"), &Code::wrap("[", ty, "]")])
    }

    /// A bytes body is an `io.Reader`; `nil` leaves it out.
    fn body_decl(&self, body: BodyDecl<'_>, optional: bool) -> Code {
        match body {
            BodyDecl::Bytes => Code::new("io.Reader"),
            BodyDecl::Text if optional => self.optional_ty(&Code::new(self.string_ty())),
            BodyDecl::Text => Code::new(self.string_ty()),
            BodyDecl::Typed(ty) if optional => self.optional_ty(ty),
            BodyDecl::Typed(ty) => ty.clone(),
        }
    }

    /// Without `nullable = "generic"`, or in a form-only model (no JSON
    /// codec), an optional nullable field is a pointer.
    fn nullable_part(&self, form_only: bool) -> bool {
        self.generic && !form_only
    }

    fn response_body_type(&self) -> bool {
        false
    }

    fn array_ty(&self, item: &Code) -> Code {
        Code::wrap("[]", item, "")
    }

    fn none(&self) -> &'static str {
        "nil"
    }

    fn status_words(&self) -> (&'static str, &'static str) {
        ("Status", "Default")
    }

    fn event_stream_ty(&self, stream: &str, item: &str) -> String {
        format!("*{stream}[{item}]")
    }

    fn json_lines_ty(&self, lines: &str, item: &str) -> String {
        format!("*{lines}[{item}]")
    }
}

/// Plans the client. `out` holds the emitted models (their declared names
/// are avoided).
pub fn plan<'a>(cx: &EmitCtx<'a>, out: &Output) -> Plan<'a> {
    let generic = cx
        .options::<GoOptions>()
        .is_ok_and(|o| o.nullable == NullableStrategy::Generic);
    let models = out.declared().clone();

    // Argument names never shadow what method bodies refer to.
    let mut reserved: BTreeSet<String> = models
        .iter()
        .filter(|n| n.starts_with(|c: char| c.is_lowercase()))
        .cloned()
        .collect();
    reserved.extend(IMPORT_NAMES.iter().map(|s| (*s).to_owned()));
    reserved.extend(LOCALS.iter().map(|s| (*s).to_owned()));
    reserved.extend(HELPERS.iter().map(|s| (*s).to_owned()));
    for o in cx.target.types.values() {
        for i in o.import.to_vec() {
            if let Some(last) = i.trim_matches('"').rsplit('/').next() {
                reserved.insert(last.to_owned());
            }
        }
    }
    let syntax = Syntax {
        fixed: fixed_names(cx.ir),
        models,
        reserved,
        generic,
    };
    shared::plan_client(cx, &syntax)
}

/// The type of a response struct's field for `item`: `*T` (a nullable JSON
/// value is already a pointer), `*string`, `io.ReadCloser`.
pub fn struct_field_ty(item: &ResponseItem) -> Option<String> {
    match &item.payload {
        Payload::None => None,
        Payload::Json { ty, nullable } if *nullable || matches!(ty, TypeRef::Nullable { .. }) => {
            Some(item.value_ty.clone())
        }
        Payload::Json { .. } | Payload::Text => Some(format!("*{}", item.value_ty)),
        Payload::Bytes | Payload::Stream(_) => Some(item.value_ty.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_names() {
        let mut taken: BTreeSet<String> = ["A".to_owned()].into();
        assert_eq!(Dedupe::Underscore.claim(&mut taken, "A"), "A_");
        assert_eq!(Dedupe::Underscore.claim(&mut taken, "A"), "A__");
    }
}
