//! What the client of each operation looks like, decided from the IR alone
//! (names, argument lists, response shapes). `codegen.rs` renders it; the
//! conformance runner generator (`crate::conformance`) calls the generated
//! methods from the same plan, so the two cannot drift apart.
//!
//! Decisions:
//!
//! - one method per supported request content (`login`, `login_json`): the
//!   first content keeps the operation's name, the others get a suffix from
//!   their media type (the Rust transport's rule);
//! - required inputs come first and are positional-or-keyword (keyword-only
//!   when their type is `bool`: ruff's `FBT001`); optional ones are
//!   keyword-only with a `None` default;
//! - more than [`MAX_ARGS`] inputs (ruff's `PLR0913`) move the optional ones
//!   into a `TypedDict` taken as `**params: Unpack[<Method>Params]`; when the
//!   required ones alone are too many, every input goes into
//!   `**args: Unpack[<Method>Args]`. Callers write the same keyword
//!   arguments either way;
//! - one success response: its payload is the return type; several: the union
//!   of their payloads; declared success headers wrap it in `ApiResponse[T]`;
//! - an operation whose 2xx response offers JSON and a stream also gets one
//!   `<method>_stream` method per method (same inputs, `Accept` of the
//!   stream, returns the stream), named after all real operations so these
//!   keep their names;
//! - documented error responses raise `ApiError` with the decoded body in
//!   `parsed`; other statuses raise `UnexpectedStatusError`.

use std::collections::BTreeSet;

use geirs_core::{BodyContent, BodyKind, FormPart, Ir, Operation, Param, Primitive, TypeRef};
use geirs_plugin::Naming;
/// One documented response: Python names no type per response.
pub use geirs_plugin::client::Documented as ResponseItem;
use geirs_plugin::client::{
    Alternative, Dedupe, MethodNames, NamedMethod, accept_header_of, documented_responses,
    op_stream_alternative, used_schemes,
};
pub use geirs_plugin::client::{
    Payload, StreamKind, StreamPayload, TextForm, ValueEncoding, param_encoding,
};

/// Names `client.py` defines at module level (public ones and the type
/// variable). Generated `TypedDict`s avoid them.
pub const RESERVED_TYPES: &[&str] = &[
    "ApiError",
    "ApiResponse",
    "AsyncClient",
    "Client",
    "ClientError",
    "AsyncEventStream",
    "AsyncJsonLines",
    "DecodeError",
    "EventStream",
    "FilePart",
    "JsonLines",
    "MissingCredentialsError",
    "RequestOptions",
    "SseEvent",
    "StreamDecodeError",
    "Style",
    "T",
    "UnexpectedStatusError",
];

/// Method names of the client classes that are not operations.
pub const RESERVED_METHODS: &[&str] = &["aclose", "close"];

/// Keyword arguments of the constructors besides the credentials.
pub const RESERVED_CONSTRUCTOR: &[&str] =
    &["base_url", "headers", "http_client", "self", "timeout"];

/// More inputs than this (not counting `self`) do not fit a signature
/// (ruff's `PLR0913` default).
pub const MAX_ARGS: usize = 5;

/// Names that generated method bodies use as arguments, locals or
/// module-level names: an argument (or a local bound from a `TypedDict` key)
/// of that name would shadow them. Besides the client's own, the modules
/// and helpers codec snippets import (`to_text`, `to_upload` of the
/// pydantic backend; standard modules of type expressions).
const RESERVED_ARGS: &[&str] = &[
    "args",
    "base64",
    "body",
    "dataclasses",
    "datetime",
    "dt",
    "form",
    "httpx2",
    "item",
    "json",
    // ruff E741 (ambiguous name).
    "l",
    "models",
    "params",
    "pydantic",
    "re",
    "request",
    "request_options",
    "response",
    "self",
    "to_text",
    "to_upload",
    "typing",
    "typing_extensions",
    "urllib",
    "uuid",
];

/// How an operation's responses are handled.
#[derive(Debug, Clone)]
pub struct ResponsePlan {
    /// Documented 2xx responses (empty: any 2xx is a success without value).
    pub success: Vec<ResponseItem>,
    /// Documented non-2xx responses (including `default`).
    pub errors: Vec<ResponseItem>,
    /// A success response declares headers: the result is `ApiResponse[T]`.
    pub headers: bool,
    /// The one streamed success response (SSE or JSON lines), if any: the
    /// method returns the stream, headers are ignored.
    pub stream: Option<StreamPayload>,
    /// The `Accept` header a streaming call sends.
    pub accept: Option<String>,
}

/// Where an input comes from.
#[derive(Debug, Clone, Copy)]
pub enum Source<'a> {
    Param(&'a Param),
    /// The body: JSON, text or bytes (`body`), or a form model (`form`).
    Body,
    /// One part of an inline multipart/form body (no model type).
    Part(&'a FormPart),
}

/// One input of a method.
#[derive(Debug, Clone)]
pub struct InputPlan<'a> {
    /// The Python identifier (argument or `TypedDict` key).
    pub name: String,
    pub source: Source<'a>,
    /// The caller must pass it (no default).
    pub required: bool,
}

/// How a method takes its inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Every input is an argument.
    Explicit,
    /// Required inputs are arguments, optional ones keys of this `TypedDict`
    /// (`**params`).
    Params(String),
    /// Every input is a key of this `TypedDict` (`**args`).
    Args(String),
}

/// One generated method of an operation.
#[derive(Debug, Clone)]
pub struct MethodPlan<'a> {
    /// The method's name.
    pub name: String,
    /// The body content it sends (`None`: the operation has no body).
    pub content: Option<&'a BodyContent>,
    /// Inputs in signature order: required ones first.
    pub inputs: Vec<InputPlan<'a>>,
    pub mode: Mode,
}

impl MethodPlan<'_> {
    /// `true` when `input` is a key of the method's `TypedDict`.
    pub fn in_dict(&self, input: &InputPlan) -> bool {
        match self.mode {
            Mode::Explicit => false,
            Mode::Params(_) => !input.required,
            Mode::Args(_) => true,
        }
    }
}

/// The `<method>_stream` alternative of an operation.
#[derive(Debug, Clone)]
pub struct StreamAlternative {
    /// The stream methods' names, parallel to [`OpPlan::methods`].
    pub names: Vec<String>,
    /// The responses of these methods: the stream replaces the 2xx payload.
    pub response: ResponsePlan,
}

/// Everything about one operation.
#[derive(Debug, Clone)]
pub struct OpPlan<'a> {
    pub op: &'a Operation,
    pub methods: Vec<MethodPlan<'a>>,
    pub response: ResponsePlan,
    pub stream: Option<StreamAlternative>,
}

/// Plans every operation of the IR.
pub fn plan_all<'a>(ir: &'a Ir, naming: &dyn Naming) -> Vec<OpPlan<'a>> {
    let mut types: BTreeSet<String> = RESERVED_TYPES.iter().map(|s| (*s).to_owned()).collect();
    let mut used: BTreeSet<String> = RESERVED_METHODS.iter().map(|s| (*s).to_owned()).collect();
    let mut methods = MethodNames::new(&mut used, Dedupe::Underscore);
    let (mut plans, words): (Vec<_>, Vec<_>) = ir
        .operations
        .iter()
        .map(|op| plan_op(naming, op, &mut types, &mut methods))
        .unzip();
    // Second pass: the stream alternatives, after every real method name.
    for (plan, words) in plans.iter_mut().zip(words) {
        if op_stream_alternative(plan.op).is_none() {
            continue;
        }
        let names = words
            .iter()
            .map(|w| methods.claim_stream(naming, w))
            .collect();
        plan.stream = Some(StreamAlternative {
            names,
            response: plan_responses(plan.op, Alternative::Stream),
        });
    }
    plans
}

fn plan_op<'a>(
    naming: &dyn Naming,
    op: &'a Operation,
    types: &mut BTreeSet<String>,
    methods_used: &mut MethodNames,
) -> (OpPlan<'a>, Vec<geirs_core::Name>) {
    let named = methods_used.claim_op(naming, op);

    // Parameters: names unique among the operation's inputs.
    let mut taken: BTreeSet<String> = RESERVED_ARGS.iter().map(|s| (*s).to_owned()).collect();
    let params: Vec<InputPlan<'a>> = op
        .params
        .iter()
        .map(|p| InputPlan {
            name: Dedupe::Underscore.claim(&mut taken, &naming.param_name(&p.name)),
            source: Source::Param(p),
            required: p.presence.is_required(),
        })
        .collect();
    let body_required = op.body.as_ref().is_some_and(|b| b.presence.is_required());

    let mut methods = Vec::new();
    let mut all_words = Vec::new();
    for NamedMethod {
        name,
        words,
        content,
    } in named
    {
        all_words.push(words.clone());
        let mut taken = taken.clone();
        let mut body_inputs = Vec::new();
        match content.map(|c| &c.kind) {
            None => {}
            Some(
                BodyKind::Multipart { id: None, parts }
                | BodyKind::FormUrlEncoded { id: None, parts },
            ) => {
                for p in parts {
                    body_inputs.push(InputPlan {
                        name: Dedupe::Underscore.claim(&mut taken, &naming.param_name(&p.name)),
                        source: Source::Part(p),
                        required: p.presence.is_required(),
                    });
                }
            }
            Some(BodyKind::Multipart { .. } | BodyKind::FormUrlEncoded { .. }) => {
                body_inputs.push(InputPlan {
                    name: "form".to_owned(),
                    source: Source::Body,
                    required: body_required,
                });
            }
            Some(_) => body_inputs.push(InputPlan {
                name: "body".to_owned(),
                source: Source::Body,
                required: body_required,
            }),
        }
        let all: Vec<InputPlan<'a>> = params.iter().cloned().chain(body_inputs).collect();
        let (mut inputs, optional): (Vec<_>, Vec<_>) = all.into_iter().partition(|i| i.required);
        let required = inputs.len();
        inputs.extend(optional);
        let mode = if inputs.len() <= MAX_ARGS {
            Mode::Explicit
        } else if required <= MAX_ARGS {
            Mode::Params(
                Dedupe::Number.claim(types, &naming.type_name(&words.with_suffix("params"))),
            )
        } else {
            Mode::Args(Dedupe::Number.claim(types, &naming.type_name(&words.with_suffix("args"))))
        };
        methods.push(MethodPlan {
            name,
            content,
            inputs,
            mode,
        });
    }

    let plan = OpPlan {
        op,
        methods,
        response: plan_responses(op, Alternative::Primary),
        stream: None,
    };
    (plan, all_words)
}

/// The responses of one alternative of `op`'s methods.
fn plan_responses(op: &Operation, alternative: Alternative) -> ResponsePlan {
    let documented = documented_responses(op, alternative);
    ResponsePlan {
        stream: documented.stream().cloned(),
        success: documented.success,
        errors: documented.errors,
        headers: documented.headers,
        accept: accept_header_of(op, alternative),
    }
}

/// The Python name of a security scheme's credential: a keyword argument
/// of the constructors.
pub fn scheme_names(
    ir: &Ir,
    naming: &dyn Naming,
    plans: &[OpPlan],
) -> std::collections::BTreeMap<String, String> {
    let used = used_schemes(plans.iter().map(|p| p.op));
    let mut taken: BTreeSet<String> = RESERVED_CONSTRUCTOR
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let mut out = std::collections::BTreeMap::new();
    for s in &ir.security_schemes {
        if !used.contains(s.id.as_str()) {
            continue;
        }
        out.insert(
            s.id.to_string(),
            Dedupe::Underscore.claim(&mut taken, &naming.param_name(&s.name)),
        );
    }
    out
}

/// `true` for raw bytes (a file part).
pub fn is_bytes(ty: &TypeRef) -> bool {
    matches!(ty, TypeRef::Primitive(Primitive::Binary))
}

/// The type of one value of a part (the items of an array part, never
/// nullable), and whether the part is an array.
pub fn part_item(part: &FormPart) -> (&TypeRef, bool) {
    let array = matches!(part.ty, TypeRef::Array { .. });
    (geirs_plugin::client::part_item(part), array)
}
