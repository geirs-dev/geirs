//! The request plan: what the client of each operation looks like, decided
//! from the IR, the type mapper and the names the models declare. It is the
//! planning the Kotlin `okhttp`, Swift `urlsession`, Go `nethttp` and Java
//! `httpclient` transports share (ADR `plugin-shared-request-plan`); each supplies its words
//! through [`ClientSyntax`] and renders the plan.
//!
//! - one method per supported request content (`login`, `loginJson`): the
//!   first content keeps the operation's name, the others get a suffix from
//!   their media type;
//! - parameters in IR order (path first): every one an argument, optional
//!   ones with a "none" default, or the optional ones grouped as fields of
//!   `<Operation>Params` ([`OptionalParams`]); then the body, then the call
//!   options;
//! - an inline multipart/form schema becomes `<Method>Body` (one property per
//!   part); a named one is passed as the model;
//! - one success response without declared headers: its payload is the
//!   return value; several, or declared headers: `<Operation>Response`
//!   (with its body enum `<Operation>ResponseBody` where the language
//!   declares one).
//!
//! Every type name the client adds is checked against the names the models
//! declare and gets a number when taken: fixed names are then reported as
//! `I-NAME-COLLISION`, per-operation names silently.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use geirs_core::{
    BodyContent, FormPart, Ir, Name, Operation, Param, Presence, TypeId, TypeKind, TypeRef,
};

use super::body::{BodyDecl, BodyPlanner, PlannedBody, PlannedBodyKind, plan_body};
use super::deprecation::{body_uses_deprecated, signature_uses_deprecated, stream_uses_deprecated};
use super::encoding::{ParamEncoding, param_encoding};
use super::names::{
    Dedupe, FixedNames, MethodNames, body_is_optional, claim_type_names, method_words,
    unique_number, with_words,
};
use super::responses::{Alternative, ResponseTypes, ShapeKind, plan_responses_with};
use super::security::{Alternatives, SchemePlan, alternatives, plan_schemes};
use super::stream::{StreamKind, accept_header, op_stream_alternative, stream_method_name};
use super::types::{is_bytes_part, is_form_only_with_files, part_item as item_of};
use crate::{Code, EmitCtx, Naming, TypeExpr};

/// How a language passes the optional parameters of an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionalParams {
    /// Arguments defaulting to the none literal.
    Defaults,
    /// Fields of a generated `<Operation>Params` type, passed as one
    /// argument after the required ones.
    Grouped,
}

/// What a language contributes to the request plan: its tables, its type
/// words and how it names arguments. Everything else is shared.
pub trait ClientSyntax {
    /// `ident` without any escaping (backticks).
    fn unescape<'s>(&self, ident: &'s str) -> &'s str;

    /// The type names every client declares, reserved against the models.
    fn fixed_names(&self) -> Vec<&'static str>;

    /// Type names the models cannot use anyway (the language's shadowing
    /// types); they are reserved before the models' names.
    fn shadowing_types(&self) -> &'static [&'static str];

    /// Members of the client a method name must not take.
    fn client_members(&self) -> &'static [&'static str];

    /// Argument names (labels) the signature reserves.
    fn reserved_args(&self) -> &'static [&'static str];

    /// Records the name a model declares in `taken`; a language that also
    /// reserves derived names (a storage twin) adds them here.
    fn claim_model_type(&self, name: String, taken: &mut BTreeSet<String>) {
        taken.insert(name);
    }

    /// Reserves type names the models' definitions do not give (names read
    /// from the emitted model code), before the fixed names are claimed.
    fn reserve_types(&self, _taken: &mut BTreeSet<String>) {}

    /// How the optional parameters are passed.
    fn optional_params(&self) -> OptionalParams {
        OptionalParams::Defaults
    }

    /// The `<Operation>Params` field of the parameter `name`
    /// ([`OptionalParams::Grouped`]); `taken` holds the fields already
    /// named. By default the cased parameter name, with `_`s until free.
    fn params_field(&self, naming: &dyn Naming, name: &Name, taken: &BTreeSet<String>) -> String {
        let mut field = naming.param_name(name);
        while taken.contains(&field) {
            field.push('_');
        }
        field
    }

    /// Names a method reserves right after its own (helpers generated for
    /// it), in order; each takes a number when taken.
    fn companions(&self, _method: &str) -> Vec<String> {
        Vec::new()
    }

    /// The argument for a parameter whose cased name is `base`: its label and
    /// its local name inside the method (equal when the language has no
    /// separate label). `taken` holds the unescaped labels already used.
    fn argument(&self, base: String, taken: &BTreeSet<String>) -> (String, String);

    /// `ident` (any escaping removed) + `_`.
    fn underscored(&self, ident: &str) -> String {
        format!("{}_", self.unescape(ident))
    }

    /// The raw bytes type.
    fn bytes_ty(&self) -> &'static str;

    /// The type a raw bytes response is returned as.
    fn response_bytes_ty(&self) -> &'static str {
        self.bytes_ty()
    }

    /// The text type.
    fn string_ty(&self) -> &'static str {
        "String"
    }

    /// The type holding a file.
    fn upload_ty(&self) -> &'static str {
        "FileUpload"
    }

    /// `ty` when the none literal may stand for it.
    fn optional_ty(&self, ty: &Code) -> Code {
        Code::wrap("", ty, "?")
    }

    /// The declared type of an optional parameter whose IR type is `ir_ty`.
    fn optional_param_ty(&self, ty: &Code, _ir_ty: &TypeRef) -> Code {
        self.optional_ty(ty)
    }

    /// `ty` for an optional nullable model property: only a value is sent.
    fn nullable_ty(&self, ty: &Code) -> Code {
        Code::concat([&Code::generated("Nullable"), &Code::wrap("<", ty, ">")])
    }

    /// The declared type of an always present value of type `ty` (a
    /// primitive where the language has one).
    fn present_ty(&self, ty: &Code) -> Code {
        ty.clone()
    }

    /// The declared type of the body argument.
    fn body_decl(&self, body: BodyDecl<'_>, optional: bool) -> Code {
        let ty = match body {
            BodyDecl::Text => Code::new(self.string_ty()),
            BodyDecl::Bytes => Code::new(self.bytes_ty()),
            BodyDecl::Typed(ty) => ty.clone(),
        };
        if optional { self.optional_ty(&ty) } else { ty }
    }

    /// An optional nullable property of a form model is held as
    /// [`Holder::Nullable`] (else as [`Holder::Optional`]).
    fn nullable_part(&self, _form_only: bool) -> bool {
        true
    }

    /// An array part of an inline form body is always present (empty sends
    /// nothing), whether or not the part is required.
    fn inline_arrays_present(&self) -> bool {
        true
    }

    /// A response struct comes with a body type `<Operation>ResponseBody`.
    fn response_body_type(&self) -> bool {
        true
    }

    /// The array of `item`.
    fn array_ty(&self, item: &Code) -> Code;

    /// The literal an absent value takes (`null`, `nil`).
    fn none(&self) -> &'static str;

    /// The prefixes of a status case (`Status`, `Other` for `Status404` and
    /// the default status).
    fn status_words(&self) -> (&'static str, &'static str);

    /// The type an SSE stream of `item` is returned as; `stream` is what
    /// the client's `EventStream` type is called (`EventStream<T>`).
    fn event_stream_ty(&self, stream: &str, item: &str) -> String {
        format!("{stream}<{item}>")
    }

    /// The type a JSON-lines stream of `item` is returned as; `lines` is
    /// what the client's `JsonLines` type is called (`JsonLines<T>`).
    fn json_lines_ty(&self, lines: &str, item: &str) -> String {
        format!("{lines}<{item}>")
    }
}

/// The whole client.
#[derive(Debug, Clone)]
pub struct Plan<'a> {
    pub ops: Vec<OpPlan<'a>>,
    /// Security schemes some operation uses, in IR order.
    pub schemes: Vec<SchemePlan>,
    /// The type names of the client (the keys of the fixed names) and what
    /// they are called in this module: the same, or with a number when a
    /// model already declares the name.
    pub fixed: BTreeMap<&'static str, String>,
    /// The fixed names that took a number: `(name, actual)`.
    pub collisions: Vec<(&'static str, String)>,
    /// Imports of the type expressions in the plan.
    pub imports: BTreeSet<String>,
    /// The model types the type expressions in the plan name.
    pub models: BTreeSet<TypeId>,
    /// Some inline form body has a file part (the generated struct holds a
    /// `FileUpload`).
    pub inline_uploads: bool,
}

impl Plan<'_> {
    /// What the client's fixed name `name` is called in this module.
    pub fn name(&self, name: &str) -> String {
        self.fixed
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_owned())
    }

    pub fn has_kind(&self, f: impl Fn(&super::security::SchemeKind) -> bool) -> bool {
        self.schemes.iter().any(|s| f(&s.kind))
    }
}

/// One operation.
#[derive(Debug, Clone)]
pub struct OpPlan<'a> {
    pub op: &'a Operation,
    /// Every parameter, in IR order.
    pub params: Vec<ParamPlan<'a>>,
    /// `<Operation>Params`, holding the optional parameters
    /// ([`OptionalParams::Grouped`] with at least one).
    pub params_type: Option<String>,
    pub methods: Vec<MethodPlan<'a>>,
    pub response: ResponsePlan,
    /// The `Accept` header the request sends (streaming operations only).
    pub accept: Option<String>,
    /// The stream alternative (`<op> stream`), for an operation whose
    /// response offers JSON and a stream (`I-STREAM-ALTERNATIVE`). A
    /// transport that does not stream ignores it.
    pub stream: Option<StreamAlternative<'a>>,
    /// The signature (parameters, responses) names a deprecated model.
    pub uses_deprecated: bool,
    /// The credentials the operation accepts; `None` sends none.
    pub auth: Option<Alternatives>,
}

/// The `<op> stream` methods of an operation: one per request content, with
/// the same arguments and body as the primary method of the same index.
#[derive(Debug, Clone)]
pub struct StreamAlternative<'a> {
    /// The methods, parallel to [`OpPlan::methods`]; their names are unique
    /// among all methods (primary methods of every operation are named
    /// first).
    pub methods: Vec<MethodPlan<'a>>,
    /// The responses of the stream methods: the 2xx payload is the stream
    /// ([`Shape::Stream`]), errors as for the primary method.
    pub response: ResponsePlan,
    /// The `Accept` header the stream methods send.
    pub accept: String,
}

/// How a value is held by an argument or a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// `T`: always present.
    Value,
    /// `T?`: the none literal is absent.
    Optional,
    /// `Nullable<T>` (an optional nullable model property): only a value
    /// is sent.
    Nullable,
}

/// One parameter.
#[derive(Debug, Clone)]
pub struct ParamPlan<'a> {
    pub param: &'a Param,
    /// Required; with [`OptionalParams::Grouped`], an argument (else a field
    /// of `<Operation>Params`).
    pub required: bool,
    /// The argument label.
    pub label: String,
    /// The local name inside the method (equal to the label unless the
    /// language renames it, see [`ClientSyntax::argument`]).
    pub name: String,
    /// The value type `T`.
    pub value_ty: Code,
    /// The argument or field type (`T` or `T?`).
    pub decl_ty: Code,
    pub holder: Holder,
    pub encoding: ParamEncoding<'a>,
    none: &'static str,
}

impl ParamPlan<'_> {
    /// The argument as written in the signature (without the default).
    pub fn signature(&self) -> String {
        if self.label == self.name {
            format!("{}: {}", self.label, self.decl_ty)
        } else {
            format!("{} {}: {}", self.label, self.name, self.decl_ty)
        }
    }

    /// The default value of the argument, if it has one.
    pub fn default(&self) -> Option<&'static str> {
        (!self.required).then_some(self.none)
    }
}

/// One generated method (one request content).
#[derive(Debug, Clone)]
pub struct MethodPlan<'a> {
    pub name: String,
    /// The names reserved after the method's ([`ClientSyntax::companions`]).
    pub companions: Vec<String>,
    pub content: Option<&'a BodyContent>,
    pub body: Option<BodyPlan<'a>>,
    /// The signature, the body (a deprecated model or a deprecated property
    /// of a form model) or the stream of a stream method names a deprecated
    /// model.
    pub uses_deprecated: bool,
}

/// The body argument of a method (`T?` when the body may be left out).
pub type BodyPlan<'a> = PlannedBody<'a, PartPlan<'a>>;

pub type BodyPlanKind<'a> = PlannedBodyKind<'a, PartPlan<'a>>;

/// What one value of a part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartValue {
    /// A file held as `FileUpload`.
    Upload,
    /// Raw bytes (a bytes field of a model that also has a JSON codec).
    RawBytes,
    /// Anything else (the codec says text or JSON).
    Other,
}

/// One part of a form body and the property holding it.
#[derive(Debug, Clone)]
pub struct PartPlan<'a> {
    pub part: &'a FormPart,
    /// The property name.
    pub field: String,
    pub holder: Holder,
    /// The part repeats.
    pub array: bool,
    pub value: PartValue,
    /// The type of one value (one item of an array).
    pub item_ty: Code,
    /// The IR type of one value.
    pub item: &'a TypeRef,
    /// The property is deprecated in the form model.
    pub deprecated: bool,
    decl: Code,
}

impl PartPlan<'_> {
    /// The property's declared type.
    pub fn decl_ty(&self) -> Code {
        self.decl.clone()
    }
}

/// What a method returns on success.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Nothing.
    Nothing,
    /// `T`.
    Value(String),
    /// `<Operation>Response`, with its body enum `<Operation>ResponseBody`
    /// ([`ClientSyntax::response_body_type`]).
    Struct { name: String, body: Option<String> },
    /// The one success response is a stream; `value` is the wrapped type
    /// the method returns (`EventStream<T>`), `item` is `T`.
    Stream {
        value: String,
        item: String,
        kind: StreamKind,
    },
}

/// The responses of an operation (see [`super::ResponsePlan`]).
pub type ResponsePlan = super::ResponsePlan<Shape>;

struct Planner<'c, 'a, S> {
    cx: &'c EmitCtx<'a>,
    ir: &'a Ir,
    syntax: &'c S,
    imports: RefCell<BTreeSet<String>>,
    models: RefCell<BTreeSet<TypeId>>,
    /// What the client's `EventStream` and `JsonLines` are called.
    event_stream: String,
    json_lines: String,
}

impl<'a, S: ClientSyntax> BodyPlanner<'a> for Planner<'_, 'a, S> {
    type Part = PartPlan<'a>;

    fn ty(&self, ty: &TypeRef) -> Code {
        Planner::ty(self, ty)
    }

    fn decl(&self, body: BodyDecl<'_>, optional: bool) -> Code {
        self.syntax.body_decl(body, optional)
    }

    fn model_parts(&self, id: &'a TypeId, parts: &'a [FormPart]) -> Vec<PartPlan<'a>> {
        Planner::model_parts(self, id, parts)
    }

    fn inline_parts(&self, parts: &'a [FormPart]) -> Vec<PartPlan<'a>> {
        Planner::inline_parts(self, parts)
    }
}

impl<'a, S: ClientSyntax> Planner<'_, 'a, S> {
    fn ty(&self, t: &TypeRef) -> Code {
        let e = self.cx.type_expr(t);
        self.record(&e);
        e.code
    }

    fn param_ty(&self, p: &Param) -> Code {
        let e = self.cx.param_type_expr(p);
        self.record(&e);
        e.code
    }

    fn record(&self, e: &TypeExpr) {
        self.imports.borrow_mut().extend(e.imports.iter().cloned());
        self.models
            .borrow_mut()
            .extend(e.models().into_iter().map(|(id, _)| id.clone()));
    }

    /// The type of one value of a part (one item of an array part).
    fn part_item_ty(&self, part: &FormPart, value: PartValue) -> Code {
        match value {
            PartValue::Upload => Code::generated(self.syntax.upload_ty()),
            PartValue::RawBytes => Code::new(self.syntax.bytes_ty()),
            PartValue::Other => self.ty(item_of(part)),
        }
    }

    fn part(
        &self,
        part: &'a FormPart,
        field: String,
        holder: Holder,
        value: PartValue,
        deprecated: bool,
    ) -> PartPlan<'a> {
        let array = matches!(part.ty, TypeRef::Array { .. });
        let item_ty = self.part_item_ty(part, value);
        let base = if array {
            self.syntax.array_ty(&item_ty)
        } else {
            item_ty.clone()
        };
        let decl = match holder {
            Holder::Value => self.syntax.present_ty(&base),
            Holder::Optional => self.syntax.optional_ty(&base),
            Holder::Nullable => self.syntax.nullable_ty(&base),
        };
        PartPlan {
            part,
            field,
            holder,
            array,
            value,
            item_ty,
            item: item_of(part),
            deprecated,
            decl,
        }
    }

    /// Plans the responses of `op`; `struct_name` names the response struct.
    fn responses(
        &self,
        op: &Operation,
        alternative: Alternative,
        struct_name: &mut dyn FnMut() -> (String, Option<String>),
    ) -> ResponsePlan {
        let mut json = |t: &TypeRef| self.ty(t).to_string();
        plan_responses_with(
            op,
            ResponseTypes {
                text: self.syntax.string_ty(),
                bytes: self.syntax.response_bytes_ty(),
                json: &mut json,
                status_words: self.syntax.status_words(),
                event_stream: &|item| self.syntax.event_stream_ty(&self.event_stream, item),
                json_lines: &|item| self.syntax.json_lines_ty(&self.json_lines, item),
            },
            &mut |kind| match kind {
                ShapeKind::Nothing => Shape::Nothing,
                ShapeKind::Value(t) => Shape::Value(t),
                ShapeKind::Stream {
                    item_ty,
                    value_ty,
                    kind,
                } => Shape::Stream {
                    value: value_ty,
                    item: item_ty,
                    kind,
                },
                ShapeKind::Struct => {
                    let (name, body) = struct_name();
                    Shape::Struct { name, body }
                }
            },
            alternative,
        )
    }

    /// The parts of a form model, held as the model's properties are.
    fn model_parts(&self, id: &'a TypeId, parts: &'a [FormPart]) -> Vec<PartPlan<'a>> {
        let form_only = is_form_only_with_files(self.ir, id);
        let fields = match self.ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Struct(s)) => s.fields.as_slice(),
            _ => &[],
        };
        // The model backends make property names unique in declaration
        // order.
        let mut names = BTreeSet::new();
        let field_names: Vec<String> = fields
            .iter()
            .map(|f| unique_number(&mut names, &self.cx.naming().field_name(&f.name)))
            .collect();
        parts
            .iter()
            .map(|part| {
                let found = fields.iter().position(|f| f.wire_name == part.wire_name);
                let (presence, nullable) = found.map_or(
                    (
                        if part.presence.is_required() {
                            Presence::Required
                        } else {
                            Presence::Optional
                        },
                        part.nullable,
                    ),
                    |i| (fields[i].presence, fields[i].nullable),
                );
                let field = found.map_or_else(
                    || self.cx.naming().field_name(&part.name),
                    |i| field_names[i].clone(),
                );
                let holder = match (presence, nullable) {
                    (Presence::Required, false) => Holder::Value,
                    (Presence::Optional, true) if self.syntax.nullable_part(form_only) => {
                        Holder::Nullable
                    }
                    _ => Holder::Optional,
                };
                let value = match (is_bytes_part(part), form_only) {
                    (true, true) => PartValue::Upload,
                    (true, false) => PartValue::RawBytes,
                    (false, _) => PartValue::Other,
                };
                let deprecated = found.is_some_and(|i| fields[i].deprecated);
                self.part(part, field, holder, value, deprecated)
            })
            .collect()
    }

    /// The properties of a generated `<Method>Body` for an inline form
    /// schema.
    fn inline_parts(&self, parts: &'a [FormPart]) -> Vec<PartPlan<'a>> {
        let mut names = BTreeSet::new();
        parts
            .iter()
            .map(|part| {
                let array = matches!(part.ty, TypeRef::Array { .. });
                let present = array && self.syntax.inline_arrays_present();
                let holder = if present || (part.presence.is_required() && !part.nullable) {
                    Holder::Value
                } else {
                    Holder::Optional
                };
                let value = if is_bytes_part(part) {
                    PartValue::Upload
                } else {
                    PartValue::Other
                };
                let field = unique_number(&mut names, &self.cx.naming().field_name(&part.name));
                self.part(part, field, holder, value, false)
            })
            .collect()
    }
}

/// Plans the client.
pub fn plan_client<'a, S: ClientSyntax>(cx: &EmitCtx<'a>, syntax: &S) -> Plan<'a> {
    let ir: &'a Ir = cx.ir;
    let schemes = plan_schemes(ir);

    // The runtime's helper types are reserved for models anyway.
    let naming = cx.naming();
    let (mut types, _) = claim_type_names(cx, syntax.shadowing_types(), &[], |name, taken| {
        syntax.claim_model_type(name, taken);
    });
    syntax.reserve_types(&mut types);
    let FixedNames {
        names: fixed,
        collisions,
    } = FixedNames::claim(&mut types, &syntax.fixed_names());
    let fixed_name = |n: &str| fixed.get(n).cloned().unwrap_or_else(|| n.to_owned());
    let p = Planner {
        cx,
        ir,
        syntax,
        imports: RefCell::new(BTreeSet::new()),
        models: RefCell::new(BTreeSet::new()),
        event_stream: fixed_name("EventStream"),
        json_lines: fixed_name("JsonLines"),
    };

    let mut methods_used: BTreeSet<String> = syntax
        .client_members()
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let mut methods_used = MethodNames::new(&mut methods_used, Dedupe::Number);
    let mut ops = Vec::new();
    let mut method_names = Vec::new();
    for op in &ir.operations {
        let (plan, names) = plan_op(&p, op, &schemes, &mut types, &mut methods_used);
        ops.push(plan);
        method_names.push(names);
    }
    // The stream alternatives are named after every primary method, so a
    // real operation `chat_stream` keeps its name.
    for (plan, names) in ops.iter_mut().zip(&method_names) {
        let Some(payload) = op_stream_alternative(plan.op) else {
            continue;
        };
        let deprecated = stream_uses_deprecated(ir, &payload);
        let methods = plan
            .methods
            .iter()
            .zip(names)
            .map(|(m, n)| {
                let base = naming.operation_name(&stream_method_name(n));
                let name = claim_method(syntax, &mut methods_used, &base);
                MethodPlan {
                    companions: claim_companions(syntax, &mut methods_used, &name),
                    name,
                    uses_deprecated: m.uses_deprecated || deprecated,
                    ..m.clone()
                }
            })
            .collect();
        let op = plan.op;
        let response = p.responses(op, Alternative::Stream, &mut || {
            // Never called: a stream shape is not a struct.
            (String::new(), None)
        });
        plan.stream = Some(StreamAlternative {
            methods,
            response,
            accept: payload.content_type,
        });
    }
    let inline_uploads = ops.iter().any(|o| {
        o.methods.iter().any(|m| {
            matches!(&m.body, Some(BodyPlan { kind: BodyPlanKind::Inline { parts, .. }, .. })
                if parts.iter().any(|p| p.value == PartValue::Upload))
        })
    });
    Plan {
        ops,
        schemes,
        fixed,
        collisions,
        imports: p.imports.into_inner(),
        models: p.models.into_inner(),
        inline_uploads,
    }
}

fn claim_method<S: ClientSyntax>(syntax: &S, used: &mut MethodNames, base: &str) -> String {
    used.claim_as(base, syntax.unescape(base))
}

/// The companions of the method `name`, claimed in order.
fn claim_companions<S: ClientSyntax>(
    syntax: &S,
    used: &mut MethodNames,
    name: &str,
) -> Vec<String> {
    syntax
        .companions(name)
        .iter()
        .map(|base| claim_method(syntax, used, base))
        .collect()
}

fn plan_op<'a, S: ClientSyntax>(
    p: &Planner<'_, 'a, S>,
    op: &'a Operation,
    schemes: &[SchemePlan],
    types: &mut BTreeSet<String>,
    methods_used: &mut MethodNames,
) -> (OpPlan<'a>, Vec<Name>) {
    let naming = p.cx.naming();
    let syntax = p.syntax;
    let type_name = |words: &[&str]| {
        let w: Vec<String> = words.iter().map(|s| (*s).to_owned()).collect();
        naming.type_name(&with_words(&op.name, &w))
    };

    // Arguments: the cased names, made unique by the language (two
    // parameters of one name, a path and a query `id`, or a reserved name).
    // Fields of `<Operation>Params` are unique among themselves.
    let grouped = syntax.optional_params() == OptionalParams::Grouped;
    let mut labels: BTreeSet<String> = syntax
        .reserved_args()
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let mut fields: BTreeSet<String> = BTreeSet::new();
    let params: Vec<ParamPlan<'a>> = op
        .params
        .iter()
        .map(|param| {
            let value_ty = p.param_ty(param);
            let (label, name) = if grouped && !param.presence.is_required() {
                let field = syntax.params_field(naming, &param.name, &fields);
                fields.insert(field.clone());
                (field.clone(), field)
            } else {
                let (label, name) = syntax.argument(naming.param_name(&param.name), &labels);
                labels.insert(syntax.unescape(&label).to_owned());
                (label, name)
            };
            let optional = !param.presence.is_required() || param.nullable;
            ParamPlan {
                param,
                required: param.presence.is_required(),
                label,
                name,
                decl_ty: if optional {
                    syntax.optional_param_ty(&value_ty, &param.ty)
                } else {
                    syntax.present_ty(&value_ty)
                },
                value_ty,
                holder: if optional {
                    Holder::Optional
                } else {
                    Holder::Value
                },
                encoding: param_encoding(p.cx.ir, param),
                none: syntax.none(),
            }
        })
        .collect();
    let params_type = (grouped && params.iter().any(|pp| !pp.required))
        .then(|| unique_number(types, &type_name(&["params"])));

    // Methods: one per request content.
    let optional_body = body_is_optional(op);
    let mut methods = Vec::new();
    let mut method_names = Vec::new();
    for (content, method_name) in method_words(op) {
        let name = claim_method(syntax, methods_used, &naming.operation_name(&method_name));
        let companions = claim_companions(syntax, methods_used, &name);
        let body = content.map(|c| plan_body(p, p.cx, c, optional_body, &method_name, types));
        method_names.push(method_name);
        methods.push(MethodPlan {
            name,
            companions,
            content,
            body,
            uses_deprecated: false,
        });
    }

    let response = p.responses(op, Alternative::Primary, &mut || {
        let name = unique_number(types, &type_name(&["response"]));
        let body = syntax
            .response_body_type()
            .then(|| unique_number(types, &format!("{name}Body")));
        (name, body)
    });

    let deprecated =
        signature_uses_deprecated(p.ir, &op.params, &response.success, &response.errors);
    for m in &mut methods {
        m.uses_deprecated = deprecated
            || m.body
                .as_ref()
                .is_some_and(|b| body_uses_deprecated(p.ir, &b.kind, |pp| pp.part));
    }
    let plan = OpPlan {
        op,
        params,
        params_type,
        methods,
        response,
        accept: accept_header(op),
        stream: None,
        uses_deprecated: deprecated,
        auth: alternatives(op, schemes),
    };
    (plan, method_names)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Plain;

    impl ClientSyntax for Plain {
        fn unescape<'s>(&self, ident: &'s str) -> &'s str {
            ident.trim_matches('`')
        }
        fn fixed_names(&self) -> Vec<&'static str> {
            vec!["Client"]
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
        fn argument(&self, base: String, _: &BTreeSet<String>) -> (String, String) {
            (base.clone(), base)
        }
        fn bytes_ty(&self) -> &'static str {
            "Bytes"
        }
        fn array_ty(&self, item: &Code) -> Code {
            Code::wrap("[", item, "]")
        }
        fn none(&self) -> &'static str {
            "nil"
        }
        fn status_words(&self) -> (&'static str, &'static str) {
            ("s", "o")
        }
    }

    fn param(required: bool) -> Param {
        serde_json::from_value(serde_json::json!({
            "wire_name": "id", "name": {"original": "id", "words": ["id"]}, "location": "query",
            "presence": if required { "required" } else { "optional" },
            "style": "form", "explode": true,
            "ty": {"kind": "primitive", "type": "string"}, "source": "#/x"
        }))
        .expect("param")
    }

    fn empty_ir() -> &'static Ir {
        let spec = b"openapi: 3.1.0\ninfo: {title: t, version: '1'}\npaths: {}\n";
        let loaded = geirs_openapi::load_bytes(spec, Some(geirs_openapi::Format::Yaml));
        let doc = loaded.document.expect("spec loads");
        Box::leak(Box::new(
            geirs_normalize::normalize(&doc, &Default::default()).ir,
        ))
    }

    fn plan_of(p: &Param, label: &str, name: &str) -> ParamPlan<'static> {
        // The tests own the parameter for the whole run.
        let p: &'static Param = Box::leak(Box::new(p.clone()));
        ParamPlan {
            param: p,
            required: p.presence.is_required(),
            label: label.to_owned(),
            name: name.to_owned(),
            value_ty: "String".into(),
            decl_ty: "String?".into(),
            holder: Holder::Optional,
            encoding: param_encoding(empty_ir(), p),
            none: Plain.none(),
        }
    }

    #[test]
    fn underscores_drop_escaping() {
        assert_eq!(Plain.underscored("`default`"), "default_");
        assert_eq!(Plain.underscored("body"), "body_");
    }

    #[test]
    fn a_renamed_argument_is_written_label_then_name() {
        assert_eq!(
            plan_of(&param(false), "id", "id").signature(),
            "id: String?"
        );
        assert_eq!(
            plan_of(&param(false), "type", "type_").signature(),
            "type type_: String?"
        );
    }

    #[test]
    fn only_optional_arguments_default_to_none() {
        assert_eq!(plan_of(&param(false), "id", "id").default(), Some("nil"));
        assert_eq!(plan_of(&param(true), "id", "id").default(), None);
    }

    #[test]
    fn a_plan_names_fixed_types_as_declared() {
        let plan = Plan {
            ops: Vec::new(),
            schemes: Vec::new(),
            fixed: BTreeMap::from([("Client", "Client2".to_owned())]),
            collisions: Vec::new(),
            imports: BTreeSet::new(),
            models: BTreeSet::new(),
            inline_uploads: false,
        };
        assert_eq!(plan.name("Client"), "Client2");
        assert_eq!(plan.name("Other"), "Other");
    }
}
