//! Which query operations page, and how: the query parameter that holds
//! the page and the field of the response that holds the next one.
//!
//! With `pagination = "auto"` the page parameter is the first of
//! [`PAGE_PARAMS`] that a string, integer or number query parameter matches
//! (name words joined and lowercased), and the next value is the first of
//! [`NEXT_FIELDS`] that a property of the one JSON object success response
//! matches. The first five keywords are always detected; the others (`after`,
//! `offset`, `page`, `start`) are ordinary words, so they count only when the
//! body has a next field or the operation also takes a page size
//! ([`SIZE_PARAMS`]). `[[paginate]]` entries are used as written.

use geirs_core::{Ir, Primitive, TypeKind, TypeRef};
use geirs_plugin::client::Payload;
use geirs_plugin::{EmitCtx, PluginError, Result};

use super::{PaginateEntry, PaginationMode, QueryConfig};
use crate::fetch::plan::{OpPlan, ParamPlan};

/// Keywords in order, and whether each is detected on its own.
const PAGE_PARAMS: &[(&str, bool)] = &[
    ("cursor", true),
    ("pagecursor", true),
    ("pagetoken", true),
    ("after", false),
    ("startingafter", true),
    ("continuationtoken", true),
    ("offset", false),
    ("page", false),
    ("start", false),
];

/// Query parameters that set the size of a page.
const SIZE_PARAMS: &[&str] = &[
    "limit",
    "pagesize",
    "perpage",
    "size",
    "count",
    "maxresults",
    "first",
];

const NEXT_FIELDS: &[&str] = &["nextcursor", "nextpagetoken", "nextpage", "nextoffset"];

/// One step of the path to the next page's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextStep {
    /// The TypeScript property.
    pub field: String,
    /// The property may be missing or `null`: the next step needs `?.`.
    pub optional: bool,
}

/// The paging of one operation.
#[derive(Debug, Clone)]
pub struct Paging<'a> {
    /// The query parameter that holds the page.
    pub param: &'a ParamPlan<'a>,
    /// The path to the next page's value in the success body; `None` when
    /// the caller gives `getNextPageParam`.
    pub next: Option<Vec<NextStep>>,
}

/// The paging of `plan`, or `None` when it has none.
pub fn paging<'a>(
    cx: &EmitCtx,
    plan: &'a OpPlan<'a>,
    config: &QueryConfig,
) -> Result<Option<Paging<'a>>> {
    if let Some(entry) = config.paginate.iter().find(|e| plan.op.id == e.operation) {
        return declared(cx, plan, entry).map(Some);
    }
    if config.pagination == PaginationMode::Off {
        return Ok(None);
    }
    Ok(detect(cx, plan))
}

/// Checks that every `[[paginate]]` entry names a query operation, one of
/// its query parameters and, for `next`, a property path of its body.
pub fn check_declared(cx: &EmitCtx, plans: &[OpPlan], config: &QueryConfig) -> Result<()> {
    for (i, entry) in config.paginate.iter().enumerate() {
        if config.paginate[..i]
            .iter()
            .any(|e| e.operation == entry.operation)
        {
            return Err(fail(entry, "the operation has more than one entry"));
        }
        let Some(plan) = plans.iter().find(|p| p.op.id == entry.operation) else {
            return Err(fail(entry, "no operation has this id"));
        };
        if plan.response.stream.is_some() {
            return Err(fail(
                entry,
                "the operation streams its response and gets no query helper",
            ));
        }
        if !super::codegen::is_query(plan, config) {
            return Err(fail(
                entry,
                "the operation is not a query (add it to `query_operations`)",
            ));
        }
        declared(cx, plan, entry)?;
    }
    Ok(())
}

fn fail(entry: &PaginateEntry, what: &str) -> PluginError {
    PluginError::Options(format!(
        "paginate: operation `{}`, param `{}`: {what}",
        entry.operation, entry.param
    ))
}

fn declared<'a>(cx: &EmitCtx, plan: &'a OpPlan<'a>, entry: &PaginateEntry) -> Result<Paging<'a>> {
    let Some(param) = query_params(plan).find(|p| p.param.wire_name == entry.param) else {
        return Err(fail(
            entry,
            "the operation has no query parameter of this name",
        ));
    };
    let next = match &entry.next {
        None => None,
        Some(path) => Some(walk(cx, plan, path).ok_or_else(|| {
            fail(
                entry,
                &format!("`next = \"{path}\"` is not a property path of the success body"),
            )
        })?),
    };
    Ok(Paging { param, next })
}

fn query_params<'a>(plan: &'a OpPlan<'a>) -> impl Iterator<Item = &'a ParamPlan<'a>> {
    plan.params
        .iter()
        .filter(|p| p.param.location == geirs_core::ParamLocation::Query)
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Text,
    Numeric,
}

/// The scalar kind of a type, aliases followed.
fn kind(ir: &Ir, ty: &TypeRef) -> Option<Kind> {
    match ty {
        TypeRef::Primitive(Primitive::String { .. }) => Some(Kind::Text),
        TypeRef::Primitive(Primitive::Integer { .. } | Primitive::Float { .. }) => {
            Some(Kind::Numeric)
        }
        TypeRef::Nullable { inner } => kind(ir, inner),
        TypeRef::Named { id } => match ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Alias(a)) => kind(ir, &a.target),
            _ => None,
        },
        _ => None,
    }
}

/// The struct a type is, aliases and nullability followed.
fn struct_of<'a>(ir: &'a Ir, ty: &'a TypeRef) -> Option<&'a geirs_core::StructDef> {
    match ty {
        TypeRef::Nullable { inner } => struct_of(ir, inner),
        TypeRef::Named { id } => match ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Struct(s)) => Some(s),
            Some(TypeKind::Alias(a)) => struct_of(ir, &a.target),
            _ => None,
        },
        _ => None,
    }
}

/// The type of the one JSON success response.
fn body_type<'a>(plan: &'a OpPlan<'a>) -> Option<&'a TypeRef> {
    if plan.response.result_type.is_some() {
        return None;
    }
    match plan.response.success.as_slice() {
        [item] => match &item.payload {
            Payload::Json {
                ty,
                nullable: false,
            } => Some(ty),
            _ => None,
        },
        _ => None,
    }
}

/// The steps of the dotted property path `path` (spec names) in the body.
fn walk(cx: &EmitCtx, plan: &OpPlan, path: &str) -> Option<Vec<NextStep>> {
    let mut ty = body_type(plan)?;
    let mut steps = Vec::new();
    for name in path.split('.') {
        let field = struct_of(cx.ir, ty)?
            .fields
            .iter()
            .find(|f| f.wire_name == name)?;
        steps.push(NextStep {
            field: cx.naming().field_name(&field.name),
            optional: field.presence != geirs_core::Presence::Required || field.nullable,
        });
        ty = &field.ty;
    }
    Some(steps)
}

fn detect<'a>(cx: &EmitCtx, plan: &'a OpPlan<'a>) -> Option<Paging<'a>> {
    let candidates: Vec<(&ParamPlan, String)> = query_params(plan)
        .filter(|p| kind(cx.ir, &p.param.ty).is_some())
        .map(|p| (p, p.param.name.key().to_lowercase()))
        .collect();
    let sized = query_params(plan)
        .any(|p| SIZE_PARAMS.contains(&p.param.name.key().to_lowercase().as_str()));
    PAGE_PARAMS.iter().find_map(|(keyword, alone)| {
        let (param, _) = candidates.iter().find(|(_, name)| name == keyword)?;
        let next = next_of(cx, plan, param);
        (*alone || sized || next.is_some()).then_some(Paging { param, next })
    })
}

/// The path to the next page's value: the first of [`NEXT_FIELDS`] among the
/// properties of the success body, when its kind is the page parameter's.
fn next_of(cx: &EmitCtx, plan: &OpPlan, param: &ParamPlan) -> Option<Vec<NextStep>> {
    let body = struct_of(cx.ir, body_type(plan)?)?;
    NEXT_FIELDS
        .iter()
        .find_map(|k| {
            body.fields
                .iter()
                .find(|f| f.name.key().to_lowercase() == *k)
        })
        .filter(|f| kind(cx.ir, &f.ty) == kind(cx.ir, &param.param.ty))
        .map(|f| {
            vec![NextStep {
                field: cx.naming().field_name(&f.name),
                optional: f.presence != geirs_core::Presence::Required || f.nullable,
            }]
        })
}

#[cfg(test)]
mod tests {
    use geirs_testkit::generate::target;

    use super::*;
    use crate::fetch::plans;

    fn config(options: &str) -> QueryConfig {
        toml::from_str::<crate::queries::TanstackOptions>(options)
            .unwrap()
            .config()
    }

    /// Calls `f` with the plans of the `query-helpers` fixture.
    fn with_plans<R>(f: impl FnOnce(&EmitCtx, &[OpPlan]) -> R) -> R {
        let ir = geirs_testkit::normalize_fixture_by_name("query-helpers").unwrap();
        let t = target("typescript", "plain", "fetch", "package = \"x\"");
        geirs_plugin::with_emit_ctx(&crate::TYPESCRIPT, &ir, &t, |cx| f(cx, &plans(cx)))
    }

    fn of(
        cx: &EmitCtx,
        plans: &[OpPlan],
        id: &str,
        config: &QueryConfig,
    ) -> Result<Option<(String, Option<Vec<String>>)>> {
        let plan = plans.iter().find(|p| p.op.id == id).unwrap();
        Ok(paging(cx, plan, config)?.map(|p| {
            (
                p.param.key.clone(),
                p.next
                    .map(|n| n.into_iter().map(|s| s.field).collect::<Vec<_>>()),
            )
        }))
    }

    #[test]
    fn auto_finds_the_page_parameter_and_the_next_field() {
        with_plans(|cx, plans| {
            let c = config("");
            assert_eq!(
                of(cx, plans, "listPets", &c).unwrap(),
                Some(("cursor".into(), Some(vec!["nextCursor".into()])))
            );
            assert_eq!(
                of(cx, plans, "listOrders", &c).unwrap(),
                Some(("page".into(), None))
            );
            assert_eq!(of(cx, plans, "getPet", &c).unwrap(), None);
        });
    }

    #[test]
    fn weak_keywords_need_a_next_field_or_a_page_size() {
        with_plans(|cx, plans| {
            let c = config("");
            // `start` alone, no size and no next field in the body.
            assert_eq!(of(cx, plans, "listLogs", &c).unwrap(), None);
            // `after`, with `nextCursor` in the body.
            assert_eq!(
                of(cx, plans, "listFeed", &c).unwrap(),
                Some(("after".into(), Some(vec!["nextCursor".into()])))
            );
            // `page`, with a `limit` beside it (listOrders, above); a
            // declared entry needs neither.
            let declared = config("[[paginate]]\noperation = \"listLogs\"\nparam = \"start\"");
            assert_eq!(
                of(cx, plans, "listLogs", &declared).unwrap(),
                Some(("start".into(), None))
            );
        });
    }

    #[test]
    fn off_turns_auto_off() {
        with_plans(|cx, plans| {
            let c = config("pagination = \"off\"");
            assert_eq!(of(cx, plans, "listPets", &c).unwrap(), None);
        });
    }

    #[test]
    fn declared_entries_walk_nested_objects_and_win_over_off() {
        with_plans(|cx, plans| {
            let c = config(
                "pagination = \"off\"\nquery_operations = [\"searchPets\"]\n[[paginate]]\noperation = \"searchPets\"\nparam = \"cursor\"\nnext = \"meta.next\"",
            );
            assert_eq!(
                of(cx, plans, "searchPets", &c).unwrap(),
                Some(("cursor".into(), Some(vec!["meta".into(), "next".into()])))
            );
            check_declared(cx, plans, &c).unwrap();
        });
    }

    #[test]
    fn bad_declared_entries_are_errors_naming_paginate() {
        with_plans(|cx, plans| {
            let bad = |options: &str| -> String {
                let c = config(options);
                check_declared(cx, plans, &c).unwrap_err().to_string()
            };
            let entry = |op: &str, param: &str, next: &str| {
                format!(
                    "query_operations = [\"searchPets\"]\n[[paginate]]\noperation = \"{op}\"\nparam = \"{param}\"\n{next}"
                )
            };
            let e = bad(&entry("searchPets", "nope", ""));
            assert!(
                e.contains("paginate") && e.contains("no query parameter"),
                "{e}"
            );
            let e = bad(&entry("searchPets", "cursor", "next = \"meta.missing\""));
            assert!(e.contains("paginate") && e.contains("meta.missing"), "{e}");
            let e = bad(&entry("missing", "cursor", ""));
            assert!(e.contains("paginate") && e.contains("no operation"), "{e}");
            let e = bad("[[paginate]]\noperation = \"createPet\"\nparam = \"x\"");
            assert!(e.contains("paginate") && e.contains("not a query"), "{e}");
        });
    }
}
