//! What the client of each operation looks like, decided from the IR alone
//! (names, argument shapes, response shapes). `codegen.rs` renders it; the
//! conformance runner generator calls the generated functions from the
//! same plan, so the two cannot drift apart.
//!
//! - One module per operation (`src/operations/<name>.ts`), named after
//!   the operation's function.
//! - An operation with several request contents gets one function per
//!   content (`login`, `loginJson`): the first keeps the operation's name,
//!   the others get a suffix from their media type (as in Rust).
//! - Inputs go into one `args` object (`<Op>Args`): parameters by
//!   `camelCase` name, the body as `body`. No input: the function takes no
//!   `args`; no required input: `args` defaults to `{}`.
//! - One success response without declared headers: its value is the
//!   result. Several, or declared headers: `<Op>Result`, `{ status,
//!   headers, body }` variants.

use std::collections::BTreeSet;

use geirs_core::{BodyContent, BodyKind, Ir, Name, Operation, Param, StatusCode};
use geirs_plugin::Naming;
use geirs_plugin::client::{
    Alternative, Dedupe, Documented, MethodNames, Responses, StreamPayload, content_words,
    documented_responses, op_stream_alternative, status_rank,
};
pub use geirs_plugin::client::{ParamShape as Shape, Payload, param_shape as shape};

use crate::naming::{RESERVED_MODULES, RESERVED_TYPES, RUNTIME_FUNCTIONS};

/// One documented response.
#[derive(Debug, Clone)]
pub struct ResponseItem {
    pub status: StatusCode,
    /// `404`, `4xx`, `default`: the suffix of local names.
    pub label: String,
    pub payload: Payload,
}

#[derive(Debug, Clone)]
pub struct ResponsePlan {
    /// Documented 2xx responses (empty: any 2xx is a success without value).
    pub success: Vec<ResponseItem>,
    /// Documented non-2xx responses (`default` included).
    pub errors: Vec<ResponseItem>,
    /// `<Op>Result` when the result is the `{ status, headers, body }` union.
    pub result_type: Option<String>,
    /// `<Op>ErrorBody` when some error response has a body.
    pub error_type: Option<String>,
    /// The stream the operation returns, when its one success response is
    /// one (response headers are ignored then).
    pub stream: Option<StreamPayload>,
    /// The local function decoding one item or event of `stream`.
    pub stream_fn: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ParamPlan<'a> {
    pub param: &'a Param,
    /// The property of `args`.
    pub key: String,
}

/// One field of an inline form body (`id: None`).
#[derive(Debug, Clone)]
pub struct InlinePart {
    pub key: String,
}

/// One generated function.
#[derive(Debug, Clone)]
pub struct FnPlan<'a> {
    pub name: String,
    /// The operation's name with the content suffix (what `name` is made from).
    pub base: Name,
    /// The body content it sends (`None`: the operation has no body).
    pub content: Option<&'a BodyContent>,
    /// `<Op>Args` (`None` when the function takes no input).
    pub args_type: Option<String>,
    /// `true` when no input is required (`args` defaults to `{}`).
    pub args_optional: bool,
    /// The interface of an inline multipart/form body, with its fields.
    pub inline_body: Option<(String, Vec<InlinePart>)>,
}

#[derive(Debug, Clone)]
pub struct OpPlan<'a> {
    pub op: &'a Operation,
    /// The module stem (`src/operations/<module>.ts`): the first function's
    /// name, made distinct from the barrel, device names and other modules.
    pub module: String,
    pub functions: Vec<FnPlan<'a>>,
    pub params: Vec<ParamPlan<'a>>,
    pub response: ResponsePlan,
    /// The `<op>Stream` functions, when the one success response offers
    /// JSON and a stream (`I-STREAM-ALTERNATIVE`).
    pub stream: Option<StreamAlternative>,
}

/// The stream alternative of an operation's functions.
#[derive(Debug, Clone)]
pub struct StreamAlternative {
    /// Function names, parallel to [`OpPlan::functions`]; assigned after
    /// every primary function of every operation, so a real `chatStream`
    /// keeps its name.
    pub names: Vec<String>,
    /// The responses of the stream functions: the success is the stream,
    /// the errors those of the primary functions.
    pub response: ResponsePlan,
    /// The `Accept` header the stream functions send.
    pub accept: String,
}

impl OpPlan<'_> {
    /// `true` when the body (when any) must be given.
    pub fn body_required(&self) -> bool {
        self.op
            .body
            .as_ref()
            .is_some_and(|b| b.presence.is_required())
    }
}

/// Names generated code must not take: model type names and values,
/// security scheme constants, runtime helpers.
#[derive(Debug, Clone, Default)]
pub struct Taken {
    pub types: BTreeSet<String>,
    pub values: BTreeSet<String>,
}

impl Taken {
    pub fn new(ir: &Ir, naming: &dyn Naming, schemes: &[String]) -> Self {
        let mut types: BTreeSet<String> = RESERVED_TYPES.iter().map(|s| (*s).to_owned()).collect();
        types.insert("Style".to_owned());
        let mut values: BTreeSet<String> =
            RUNTIME_FUNCTIONS.iter().map(|s| (*s).to_owned()).collect();
        values.extend(schemes.iter().cloned());
        for def in ir.types.values() {
            let n = naming.type_name(&def.name);
            for prefix in ["decode", "encode", "is", "isKnown"] {
                values.insert(format!("{prefix}{n}"));
            }
            values.insert(n.clone());
            types.insert(n);
        }
        Self { types, values }
    }
}

/// Plans every operation.
pub fn plan_all<'a>(ir: &'a Ir, naming: &dyn Naming, taken: &mut Taken) -> Vec<OpPlan<'a>> {
    // Case-folded: macOS and Windows file systems treat `fooBar.ts` and
    // `foobar.ts` as one file.
    let mut modules: BTreeSet<String> = RESERVED_MODULES.iter().map(|s| (*s).to_owned()).collect();
    let mut plans: Vec<OpPlan<'a>> = ir
        .operations
        .iter()
        .map(|op| {
            let mut plan = plan_op(naming, op, taken);
            plan.module = Dedupe::Underscore
                .first_free(&plan.module, |c| modules.contains(&c.to_lowercase()));
            modules.insert(plan.module.to_lowercase());
            plan
        })
        .collect();
    // Second pass: the stream functions, after every primary name is taken.
    for p in &mut plans {
        let Some(alt) = op_stream_alternative(p.op) else {
            continue;
        };
        let names = p
            .functions
            .iter()
            .map(|f| {
                MethodNames::new(&mut taken.values, Dedupe::Number).claim_stream(naming, &f.base)
            })
            .collect();
        let mut response = response_plan(
            documented_responses(p.op, Alternative::Stream),
            None,
            p.response.error_type.clone(),
        );
        response.stream_fn = Some("decodeStreamItem".to_owned());
        p.stream = Some(StreamAlternative {
            names,
            response,
            accept: alt.content_type,
        });
    }
    plans
}

fn plan_op<'a>(naming: &dyn Naming, op: &'a Operation, taken: &mut Taken) -> OpPlan<'a> {
    let type_name = |suffix: &str, taken: &mut Taken| {
        let mut name = op.name.clone();
        for w in suffix.split_whitespace() {
            name = name.with_suffix(w);
        }
        Dedupe::Number.claim(&mut taken.types, &naming.type_name(&name))
    };

    // Parameters: unique keys of `args`; `body` is the body's.
    let mut keys: BTreeSet<String> = BTreeSet::from(["body".to_owned()]);
    let params: Vec<ParamPlan<'a>> = op
        .params
        .iter()
        .map(|p| {
            let mut key = naming.param_name(&p.name);
            if key == "body" {
                key = "bodyParam".to_owned();
            }
            ParamPlan {
                param: p,
                key: Dedupe::Number.claim(&mut keys, &key),
            }
        })
        .collect();
    let any_param_required = params.iter().any(|p| p.param.presence.is_required());
    let body_required = op.body.as_ref().is_some_and(|b| b.presence.is_required());

    let named = MethodNames::new(&mut taken.values, Dedupe::Number).claim_op(naming, op);
    let mut functions = Vec::new();
    for (i, method) in named.into_iter().enumerate() {
        let content = method.content;
        let has_inputs = !params.is_empty() || content.is_some();
        let fn_suffix = if i == 0 {
            String::new()
        } else {
            content.map_or_else(String::new, content_suffix)
        };
        let args_type = has_inputs.then(|| type_name(&format!("{fn_suffix} args"), taken));
        let inline_body = content.and_then(|c| match &c.kind {
            BodyKind::Multipart { id: None, parts }
            | BodyKind::FormUrlEncoded { id: None, parts } => {
                let mut used = BTreeSet::new();
                let fields = parts
                    .iter()
                    .map(|p| InlinePart {
                        key: Dedupe::Number.claim(&mut used, &naming.field_name(&p.name)),
                    })
                    .collect();
                Some((type_name(&format!("{fn_suffix} body"), taken), fields))
            }
            _ => None,
        });
        functions.push(FnPlan {
            name: method.name,
            base: method.words,
            content,
            args_type,
            args_optional: !any_param_required && !(content.is_some() && body_required),
            inline_body,
        });
    }
    let module = functions
        .first()
        .map(|f| f.name.clone())
        .unwrap_or_default();
    let mut response = plan_responses(op, &mut |s| type_name(s, taken));
    // Local to the module: only the names of the other values matter.
    response.stream_fn = response.stream.as_ref().map(|_| {
        let mut scratch = taken.values.clone();
        Dedupe::Number.claim(&mut scratch, "decodeStreamItem")
    });
    OpPlan {
        op,
        module,
        functions,
        params,
        response,
        stream: None,
    }
}

fn content_suffix(c: &BodyContent) -> String {
    content_words(c).join(" ")
}

fn label(status: StatusCode) -> String {
    match status {
        StatusCode::Code { code } => code.to_string(),
        StatusCode::Range { first_digit: class } => format!("{class}xx"),
        StatusCode::Default => "Default".to_owned(),
    }
}

fn plan_responses(op: &Operation, type_name: &mut dyn FnMut(&str) -> String) -> ResponsePlan {
    let documented = documented_responses(op, Alternative::Primary);
    let result_type = documented.returns_struct().then(|| type_name("result"));
    let error_type = documented
        .errors
        .iter()
        .any(|e| e.payload != Payload::None)
        .then(|| type_name("error body"));
    response_plan(documented, result_type, error_type)
}

/// The plan of `documented`, exact codes first, then ranges, then
/// `default`.
fn response_plan(
    documented: Responses,
    result_type: Option<String>,
    error_type: Option<String>,
) -> ResponsePlan {
    let stream = documented.stream().cloned();
    let item = |d: Documented| ResponseItem {
        status: d.status,
        label: label(d.status),
        payload: d.payload,
    };
    let mut success: Vec<_> = documented.success.into_iter().map(item).collect();
    let mut errors: Vec<_> = documented.errors.into_iter().map(item).collect();
    success.sort_by_key(|i| status_rank(i.status));
    errors.sort_by_key(|i| status_rank(i.status));
    ResponsePlan {
        success,
        errors,
        result_type,
        error_type,
        stream,
        stream_fn: None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

    use super::*;
    use crate::naming::TsNaming;

    #[test]
    fn module_stems_avoid_reserved_and_case_folded_names() {
        let ir = geirs_testkit::normalize_fixture_by_name("reserved-words").unwrap();
        let mut taken = Taken::new(&ir, &TsNaming, &[]);
        let plans = plan_all(&ir, &TsNaming, &mut taken);
        let module = |op: &str| {
            plans
                .iter()
                .find(|p| p.functions[0].name == op)
                .map(|p| p.module.as_str())
                .unwrap()
        };
        assert_eq!(module("index"), "index_");
        assert_eq!(module("con"), "con_");
        assert_eq!(module("fooBar"), "fooBar");
        assert_eq!(module("foobar2"), "foobar2");
        let stems: BTreeSet<_> = plans.iter().map(|p| p.module.to_lowercase()).collect();
        assert_eq!(stems.len(), plans.len());
    }
}
