//! The body argument of a client method, planned the same way by every
//! transport that has one: what the argument is called, whether it may be
//! left out, and how a form body is split into parts.

use std::collections::BTreeSet;

use geirs_core::{BodyContent, BodyKind, FormPart, Name, TypeId, TypeRef};

use super::names::unique_number;
use crate::{Code, EmitCtx};

/// The body argument of a method; `P` is the language's part plan.
#[derive(Debug, Clone)]
pub struct PlannedBody<'a, P> {
    /// `body` or `form`.
    pub arg: &'static str,
    /// The argument type, as the language declares it.
    pub decl_ty: Code,
    /// The body may be left out.
    pub optional: bool,
    pub kind: PlannedBodyKind<'a, P>,
}

#[derive(Debug, Clone)]
pub enum PlannedBodyKind<'a, P> {
    /// JSON: `ty` is what the codec encodes (the nullable wrapper included
    /// for a required nullable body); `value_ty` its type.
    Json {
        ty: TypeRef,
        value_ty: Code,
    },
    Text,
    Bytes,
    /// A multipart or urlencoded body from the form model `id`.
    Form {
        id: &'a TypeId,
        multipart: bool,
        parts: Vec<P>,
    },
    /// A multipart or urlencoded body with an inline schema: the generated
    /// type `type_name`.
    Inline {
        type_name: String,
        multipart: bool,
        parts: Vec<P>,
    },
}

/// What a body argument holds, for [`BodyPlanner::decl`].
#[derive(Debug, Clone, Copy)]
pub enum BodyDecl<'t> {
    Text,
    Bytes,
    /// A JSON value, a form model or an inline type, spelled `ty`.
    Typed(&'t Code),
}

/// What a language supplies to [`plan_body`].
pub trait BodyPlanner<'a> {
    /// The language's plan of one form part.
    type Part;

    /// The language's spelling of `ty` (records the imports it needs).
    fn ty(&self, ty: &TypeRef) -> Code;

    /// The declared type of the body argument.
    fn decl(&self, body: BodyDecl<'_>, optional: bool) -> Code;

    fn model_parts(&self, id: &'a TypeId, parts: &'a [FormPart]) -> Vec<Self::Part>;

    fn inline_parts(&self, parts: &'a [FormPart]) -> Vec<Self::Part>;
}

/// Plans the body of `method_name` from `c`. An inline form type takes a
/// name from `types` (the names already taken, which it joins).
pub fn plan_body<'a, B: BodyPlanner<'a>>(
    planner: &B,
    cx: &EmitCtx,
    c: &'a BodyContent,
    optional: bool,
    method_name: &Name,
    types: &mut BTreeSet<String>,
) -> PlannedBody<'a, B::Part> {
    let multipart = matches!(c.kind, BodyKind::Multipart { .. });
    match &c.kind {
        BodyKind::Json { ty, nullable } => {
            // "No body" is the none literal, so a nullable optional body
            // cannot send an explicit JSON `null`.
            let full = if *nullable && !optional {
                TypeRef::nullable(ty.clone())
            } else {
                ty.clone()
            };
            let value_ty = planner.ty(&full);
            PlannedBody {
                arg: "body",
                decl_ty: planner.decl(BodyDecl::Typed(&value_ty), optional),
                optional,
                kind: PlannedBodyKind::Json { ty: full, value_ty },
            }
        }
        BodyKind::Text => PlannedBody {
            arg: "body",
            decl_ty: planner.decl(BodyDecl::Text, optional),
            optional,
            kind: PlannedBodyKind::Text,
        },
        BodyKind::Binary => PlannedBody {
            arg: "body",
            decl_ty: planner.decl(BodyDecl::Bytes, optional),
            optional,
            kind: PlannedBodyKind::Bytes,
        },
        BodyKind::Multipart {
            id: Some(id),
            parts,
        }
        | BodyKind::FormUrlEncoded {
            id: Some(id),
            parts,
        } => {
            let model = planner.ty(&TypeRef::Named { id: id.clone() });
            PlannedBody {
                arg: "form",
                decl_ty: planner.decl(BodyDecl::Typed(&model), optional),
                optional,
                kind: PlannedBodyKind::Form {
                    id,
                    multipart,
                    parts: planner.model_parts(id, parts),
                },
            }
        }
        BodyKind::Multipart { id: None, parts } | BodyKind::FormUrlEncoded { id: None, parts } => {
            let type_name = unique_number(
                types,
                &cx.naming().type_name(&method_name.with_suffix("body")),
            );
            PlannedBody {
                arg: "body",
                decl_ty: planner.decl(BodyDecl::Typed(&Code::generated(&type_name)), optional),
                optional,
                kind: PlannedBodyKind::Inline {
                    multipart,
                    parts: planner.inline_parts(parts),
                    type_name,
                },
            }
        }
    }
}
