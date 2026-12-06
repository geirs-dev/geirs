//! What the client of each operation looks like, decided from the IR alone
//! (names, argument lists, response shapes). The code generator in
//! `codegen.rs` renders it; the conformance harness generator
//! (`crate::conformance`) calls the generated methods from the same plan, so
//! the two cannot drift apart.
//!
//! Decisions:
//!
//! - an operation with several supported request contents gets one method
//!   per content (`login`, `login_json`): the first content keeps the
//!   operation's name, the others get a suffix from their media type;
//! - required parameters and the body are arguments; optional parameters
//!   (query, header, cookie) are fields of `<Operation>Params`;
//! - more than [`MAX_ARGS`] arguments (clippy's `too_many_arguments`) move
//!   every input into one `<Operation>Args` struct;
//! - one success response: its payload is the return type; several: the
//!   generated enum `<Operation>Response`; declared success headers wrap the
//!   result in `Response<T>`;
//! - documented error responses decode into `ApiError<<Operation>Error>`
//!   (one variant per documented status); everything else is
//!   `Error::UnexpectedStatus`.

use std::collections::BTreeSet;

use geirs_core::{BodyContent, BodyKind, Ir, Name, Operation, Param, StatusCode};
use geirs_plugin::Naming;
use geirs_plugin::client::{
    Alternative, Dedupe, Documented, MethodNames, ParamEncoding, Responses, documented_responses,
    op_stream_alternative, param_encoding, used_schemes,
};
pub use geirs_plugin::client::{Payload, TextForm, ValueEncoding};

/// Type names the generated client itself defines.
pub const RESERVED_TYPES: &[&str] = &[
    "Client",
    "ClientBuilder",
    "Credentials",
    "Error",
    "ApiError",
    "ApiResult",
    "RequestOptions",
    "Response",
    "UnexpectedStatus",
    "SseEvent",
    "EventStream",
    "JsonLines",
    "StreamError",
];

/// Method names of `Client` that are not operations.
pub const RESERVED_METHODS: &[&str] = &["new", "builder", "request", "credentials", "with_options"];

/// More arguments than this (not counting `self`) go into an `Args` struct.
pub const MAX_ARGS: usize = 6;

/// Names that generated method bodies use as arguments or locals.
const RESERVED_ARGS: &[&str] = &["self", "params", "args", "body", "form"];

/// One documented response.
#[derive(Debug, Clone)]
pub struct ResponseItem {
    pub status: StatusCode,
    /// `Status200`, `Status4xx`, `Default`.
    pub variant: String,
    pub payload: Payload,
}

/// How an operation's responses are handled.
#[derive(Debug, Clone)]
pub struct ResponsePlan {
    /// Documented 2xx responses (empty: any 2xx is a success without value).
    pub success: Vec<ResponseItem>,
    /// Documented non-2xx responses (including `default`).
    pub errors: Vec<ResponseItem>,
    /// A success response declares headers: the result is `Response<T>`.
    pub headers: bool,
    /// The enum of several success responses.
    pub response_enum: Option<String>,
    /// The enum of documented error responses.
    pub error_enum: Option<String>,
}

/// The `<op> stream` methods of an operation whose one success response
/// offers JSON and a stream (`I-STREAM-ALTERNATIVE`).
#[derive(Debug, Clone)]
pub struct StreamAlternative {
    /// Method names, parallel to [`OpPlan::methods`]; assigned after every
    /// primary method of every operation, so a real `chat_stream` keeps its
    /// name.
    pub names: Vec<String>,
    /// The responses of the stream methods: the success is the stream,
    /// errors (and their enum) are those of the primary methods.
    pub response: ResponsePlan,
    /// The `Accept` header the stream methods send.
    pub accept: String,
}

/// Where a request parameter lives in the generated signature.
#[derive(Debug, Clone)]
pub struct ParamPlan<'a> {
    pub param: &'a Param,
    /// The Rust identifier (argument or `Params` field).
    pub name: String,
    /// `true`: an argument; `false`: a field of `Params`.
    pub required: bool,
    pub encoding: ParamEncoding<'a>,
}

/// One part of an inline multipart/form body (no model type): an argument.
#[derive(Debug, Clone)]
pub struct PartArg {
    /// The Rust identifier.
    pub name: String,
}

/// One generated method of an operation.
#[derive(Debug, Clone)]
pub struct MethodPlan<'a> {
    /// The method's name.
    pub name: String,
    /// The body content it sends (`None`: the operation has no body).
    pub content: Option<&'a BodyContent>,
    /// Arguments for the parts of an inline multipart/form body, in part
    /// order (empty when the body is a model, or not a form).
    pub part_args: Vec<PartArg>,
    /// `<Operation>Args` when the arguments do not fit [`MAX_ARGS`]: every
    /// input of this method is then a field of it.
    pub args_type: Option<String>,
}

/// Everything about one operation.
#[derive(Debug, Clone)]
pub struct OpPlan<'a> {
    pub op: &'a Operation,
    pub methods: Vec<MethodPlan<'a>>,
    /// All parameters, in IR order.
    pub params: Vec<ParamPlan<'a>>,
    /// `<Operation>Params` when optional parameters exist.
    pub params_type: Option<String>,
    pub response: ResponsePlan,
    /// The stream alternative of the methods.
    pub stream: Option<StreamAlternative>,
}

impl OpPlan<'_> {
    /// `true` when the body (or the parts of the body) are request inputs.
    pub fn has_optional_params(&self) -> bool {
        self.params.iter().any(|p| !p.required)
    }
}

/// Plans every operation of the IR.
pub fn plan_all<'a>(ir: &'a Ir, naming: &dyn Naming) -> Vec<OpPlan<'a>> {
    let mut types: BTreeSet<String> = RESERVED_TYPES.iter().map(|s| (*s).to_owned()).collect();
    let mut used: BTreeSet<String> = RESERVED_METHODS.iter().map(|s| (*s).to_owned()).collect();
    let mut methods = MethodNames::new(&mut used, Dedupe::Underscore);
    let (mut plans, words): (Vec<OpPlan<'a>>, Vec<Vec<Name>>) = ir
        .operations
        .iter()
        .map(|op| plan_op(ir, naming, op, &mut types, &mut methods))
        .unzip();
    // Second pass: the stream methods, after every primary name is taken.
    for (plan, words) in plans.iter_mut().zip(&words) {
        let Some(alt) = op_stream_alternative(plan.op) else {
            continue;
        };
        let names = words
            .iter()
            .map(|w| methods.claim_stream(naming, w))
            .collect();
        let response = response_plan(
            documented_responses(plan.op, Alternative::Stream),
            None,
            plan.response.error_enum.clone(),
        );
        plan.stream = Some(StreamAlternative {
            names,
            response,
            accept: alt.content_type,
        });
    }
    plans
}

fn plan_op<'a>(
    ir: &'a Ir,
    naming: &dyn Naming,
    op: &'a Operation,
    types: &mut BTreeSet<String>,
    methods_used: &mut MethodNames,
) -> (OpPlan<'a>, Vec<Name>) {
    let base = naming.operation_name(&op.name);
    let type_base = |suffix: &str| {
        let mut name = op.name.clone();
        for word in suffix.split_whitespace() {
            name = name.with_suffix(word);
        }
        naming.type_name(&name)
    };

    let (mut methods, words): (Vec<MethodPlan<'a>>, Vec<Name>) = methods_used
        .claim_op(naming, op)
        .into_iter()
        .map(|m| {
            let plan = MethodPlan {
                name: m.name,
                content: m.content,
                part_args: Vec::new(),
                args_type: None,
            };
            (plan, m.words)
        })
        .unzip();

    // Parameters: names unique among the operation's inputs.
    let mut taken: BTreeSet<String> = RESERVED_ARGS.iter().map(|s| (*s).to_owned()).collect();
    let params: Vec<ParamPlan<'a>> = op
        .params
        .iter()
        .map(|p| ParamPlan {
            param: p,
            name: Dedupe::Underscore.claim(&mut taken, &naming.param_name(&p.name)),
            required: p.presence.is_required(),
            encoding: param_encoding(ir, p),
        })
        .collect();
    for m in &mut methods {
        if let Some(c) = m.content {
            let parts = match &c.kind {
                BodyKind::Multipart { id: None, parts } => parts.as_slice(),
                BodyKind::FormUrlEncoded {
                    id: None,
                    parts: fields,
                } => fields.as_slice(),
                _ => &[],
            };
            let mut taken = taken.clone();
            m.part_args = parts
                .iter()
                .map(|p| PartArg {
                    name: Dedupe::Underscore.claim(&mut taken, &naming.param_name(&p.name)),
                })
                .collect();
        }
    }

    let response = plan_responses(op, &mut |s| Dedupe::Underscore.claim(types, &type_base(s)));

    // Argument count of each method; too many: one `Args` struct.
    let required = params.iter().filter(|p| p.required).count();
    let has_optional = params.iter().any(|p| !p.required);
    let mut needs_params = false;
    for m in &mut methods {
        let body = match m.content.map(|c| &c.kind) {
            None => 0,
            Some(
                BodyKind::Multipart { id: None, .. } | BodyKind::FormUrlEncoded { id: None, .. },
            ) => m.part_args.len(),
            Some(_) => 1,
        };
        if required + body + usize::from(has_optional) > MAX_ARGS {
            let suffix = if m.name == base {
                "args".to_owned()
            } else {
                format!(
                    "{} args",
                    m.name
                        .strip_prefix(&base)
                        .unwrap_or(&m.name)
                        .replace('_', " ")
                )
            };
            m.args_type = Some(Dedupe::Underscore.claim(types, &type_base(&suffix)));
        } else {
            needs_params |= has_optional;
        }
    }
    let params_type = needs_params.then(|| Dedupe::Underscore.claim(types, &type_base("params")));

    let plan = OpPlan {
        op,
        methods,
        params,
        params_type,
        response,
        stream: None,
    };
    (plan, words)
}

fn variant_name(status: StatusCode) -> String {
    match status {
        StatusCode::Code { code } => format!("Status{code}"),
        StatusCode::Range { first_digit: class } => format!("Status{class}xx"),
        StatusCode::Default => "Default".to_owned(),
    }
}

fn plan_responses(op: &Operation, type_name: &mut dyn FnMut(&str) -> String) -> ResponsePlan {
    let documented = documented_responses(op, Alternative::Primary);
    let response_enum = (documented.success.len() > 1).then(|| type_name("response"));
    let error_enum = (!documented.errors.is_empty()).then(|| type_name("error"));
    response_plan(documented, response_enum, error_enum)
}

fn response_plan(
    documented: Responses,
    response_enum: Option<String>,
    error_enum: Option<String>,
) -> ResponsePlan {
    let item = |d: Documented| ResponseItem {
        status: d.status,
        variant: variant_name(d.status),
        payload: d.payload,
    };
    ResponsePlan {
        success: documented.success.into_iter().map(item).collect(),
        errors: documented.errors.into_iter().map(item).collect(),
        headers: documented.headers,
        response_enum,
        error_enum,
    }
}

/// The Rust names of a security scheme's credentials.
#[derive(Debug, Clone)]
pub struct SchemeName {
    /// The field of `Credentials`.
    pub field: String,
    /// The `ClientBuilder` setter (`auth_bearer`).
    pub method: String,
}

/// The names for every security scheme some planned operation requires,
/// by scheme id.
pub fn scheme_names(
    ir: &Ir,
    naming: &dyn Naming,
    plans: &[OpPlan],
) -> std::collections::BTreeMap<String, SchemeName> {
    let used = used_schemes(plans.iter().map(|p| p.op));
    let mut taken = BTreeSet::new();
    let mut out = std::collections::BTreeMap::new();
    for s in &ir.security_schemes {
        if !used.contains(s.id.as_str()) {
            continue;
        }
        let mut words = vec!["auth".to_owned()];
        words.extend(s.name.words.iter().cloned());
        let name = geirs_core::Name::from_words(s.name.original.clone(), words);
        let method = Dedupe::Underscore.claim(&mut taken, &naming.operation_name(&name));
        let field = Dedupe::Underscore.claim(&mut taken, &naming.field_name(&s.name));
        out.insert(s.id.to_string(), SchemeName { field, method });
    }
    out
}
