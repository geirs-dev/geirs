//! Renders `src/<library>/<operation>.ts` and its barrel.

use std::collections::BTreeSet;

use geirs_core::HttpMethod as Method;
use geirs_plugin::{Dedupe, EmitCtx, Output, Result};
use serde::Serialize;

use super::pagination::{self, NextStep, Paging};
use super::{Library, QueryConfig};
use crate::fetch::plan::{FnPlan, OpPlan};
use crate::fmt::{self, Expr};
use crate::imports::Imports;
use crate::imports::prelude;
use crate::naming::quote;

const HTTP: &str = "runtime/http";
const QUERY: &str = "runtime/query";

#[derive(Serialize)]
struct FileView {
    prelude: String,
    body: String,
}

#[derive(Serialize)]
struct IndexView {
    library: &'static str,
    dir: &'static str,
    modules: Vec<String>,
}

/// Writes the helper modules of one library and the barrel.
pub fn emit(cx: &EmitCtx, plans: &[OpPlan], config: &QueryConfig, out: &mut Output) -> Result<()> {
    let layout = crate::layout::layout(cx);
    let module_of = |id: &geirs_core::TypeId| layout.module_of(id);
    pagination::check_declared(cx, plans, config)?;
    let dir = config.library.dir();
    let mut used = BTreeSet::new();
    let mut modules = Vec::new();
    for plan in plans {
        let path = format!("src/{dir}/{}.ts", plan.module);
        let mut imp = Imports::new();
        let Some((body, deprecated)) = module(cx, plan, config, &mut used, &mut imp)? else {
            continue;
        };
        let view = FileView {
            prelude: prelude(deprecated, &imp.render(&path, &module_of)),
            body: body.trim_end_matches('\n').to_owned(),
        };
        out.add(path, cx.render(&format!("{dir}/module.ts.jinja"), &view)?)?;
        modules.push(format!("./{}.js", plan.module));
    }
    out.add(
        format!("src/{dir}/index.ts"),
        cx.render(
            &format!("{dir}/index.ts.jinja"),
            &IndexView {
                library: match config.library {
                    Library::Tanstack(_) => "TanStack Query",
                    Library::Pinia => "Pinia Colada",
                },
                dir,
                modules,
            },
        )?,
    )?;
    Ok(())
}

pub(super) fn is_query(plan: &OpPlan, config: &QueryConfig) -> bool {
    matches!(plan.op.method, Method::Get | Method::Head)
        || config.query_operations.iter().any(|o| plan.op.id == *o)
}

/// The names a module's own code uses, so imports from the library and
/// the runtime can take an alias when an operation is named like them.
struct Locals(BTreeSet<String>);

impl Locals {
    /// Imports `name` from `specifier`; returns the local name.
    fn bind(&mut self, imp: &mut Imports, name: &str, specifier: &str, ty: bool) -> String {
        let local = Dedupe::Number.claim(&mut self.0, name);
        let spelled = if local == name {
            local.clone()
        } else {
            format!("{name} as {local}")
        };
        if ty {
            imp.ty(&spelled, specifier);
        } else {
            imp.value(&spelled, specifier);
        }
        local
    }
}

/// The module of one operation and whether it uses a deprecated item;
/// `None` when the operation has no helper.
fn module(
    cx: &EmitCtx,
    plan: &OpPlan,
    config: &QueryConfig,
    used: &mut BTreeSet<String>,
    imp: &mut Imports,
) -> Result<Option<(String, bool)>> {
    if plan.response.stream.is_some() {
        return Ok(None);
    }
    let query = is_query(plan, config);
    let paging = if query {
        pagination::paging(cx, plan, config)?
    } else {
        None
    };
    let library = config.library;
    let package = library.package();
    let op_module = format!("@src:operations/{}", plan.module);
    let mut locals = Locals(BTreeSet::new());
    for f in &plan.functions {
        locals.0.insert(f.name.clone());
        locals.0.extend(f.args_type.clone());
    }
    locals.0.extend(plan.response.error_type.clone());
    let names: Vec<Names> = plan
        .functions
        .iter()
        .map(|f| Names::new(f, query, paging.is_some(), library, used, &mut locals))
        .collect();
    let client_ty = locals.bind(imp, "Client", &format!("@src:{HTTP}"), true);
    let error = locals.bind(imp, "QueryError", &format!("@src:{QUERY}"), true);
    let key_call = query.then(|| locals.bind(imp, "queryKey", &format!("@src:{QUERY}"), false));
    let entry = match (query, library) {
        (true, Library::Tanstack(_)) => locals.bind(imp, "queryOptions", package, false),
        (true, Library::Pinia) => locals.bind(imp, "defineQueryOptions", package, false),
        (false, Library::Tanstack(_)) => locals.bind(imp, "mutationOptions", package, false),
        (false, Library::Pinia) => locals.bind(imp, "UseMutationOptions", package, true),
    };
    let infinite = paging.as_ref().map(|_| Infinite {
        key: locals.bind(imp, "infiniteQueryKey", &format!("@src:{QUERY}"), false),
        omit: locals.bind(imp, "omit", &format!("@src:{QUERY}"), false),
        pages: locals.bind(
            imp,
            if paging.as_ref().is_some_and(|p| p.next.is_some()) {
                "PageOptions"
            } else {
                "RequiredPageOptions"
            },
            &format!("@src:{QUERY}"),
            true,
        ),
        entry: locals.bind(
            imp,
            match library {
                Library::Tanstack(_) => "infiniteQueryOptions",
                Library::Pinia => "defineInfiniteQueryOptions",
            },
            package,
            false,
        ),
        data: match library {
            Library::Tanstack(_) => Some(locals.bind(imp, "InfiniteData", package, true)),
            Library::Pinia => None,
        },
    });
    let mut doc = Vec::new();
    if plan.op.deprecated {
        doc.push("@deprecated The API description marks this operation as deprecated.".to_owned());
    }
    let mut out = String::new();
    for (f, n) in plan.functions.iter().zip(&names) {
        imp.value(&f.name, &op_module);
        let err = match &plan.response.error_type {
            Some(e) => {
                imp.ty(e, &op_module);
                format!("{error}<{e}>")
            }
            None => error.clone(),
        };
        let data = format!("Awaited<ReturnType<typeof {}>>", f.name);
        let mut params = vec![format!("client: {client_ty}")];
        if let Some(args) = &f.args_type {
            imp.ty(args, &op_module);
            params.push(if f.args_optional {
                format!("args: {args} = {{}}")
            } else {
                format!("args: {args}")
            });
        }
        let mut with_args = vec![Expr::atom("client")];
        if f.args_type.is_some() {
            with_args.push(Expr::atom("args"));
        }
        let call = Expr::call(&f.name, with_args.clone());
        if let (Some(key_fn), Some(key_call)) = (&n.key, &key_call) {
            let id = Expr::atom(if f.args_type.is_some() { "args" } else { "{}" });
            out.push_str(&doc_for(
                &doc,
                &format!("The key of `{}` for `args`.", f.name),
            ));
            out.push_str(&fmt::signature(
                0,
                &format!("export function {key_fn}"),
                &params,
                " {",
            ));
            out.push_str(&fmt::statement(
                1,
                "return ",
                &Expr::call(
                    key_call,
                    vec![Expr::atom("client"), Expr::atom(quote(&f.name)), id],
                ),
                ";",
            ));
            out.push_str("}\n\n");
            let mut fetch_args = with_args;
            fetch_args.push(Expr::atom("{ signal }"));
            let fetcher = Expr::call(&f.name, fetch_args);
            let (key_field, fn_field) = match library {
                Library::Tanstack(_) => ("queryKey", "queryFn"),
                Library::Pinia => ("key", "query"),
            };
            out.push_str(&doc_for(&doc, &format!("Query options of `{}`.", f.name)));
            out.push_str(&fmt::signature(
                0,
                &format!("export function {}", n.helper),
                &params,
                " {",
            ));
            out.push_str(&open_call(
                1,
                "return ",
                &entry,
                &[data.clone(), err.clone()],
            ));
            out.push_str(&fmt::statement(
                2,
                &format!("{key_field}: "),
                &Expr::call(key_fn, call_args(f)),
                ",",
            ));
            out.push_str(&arrow_entry(2, fn_field, "({ signal })", &fetcher));
            out.push_str("  });\n}\n\n");
            if let (Some(paging), Some(inf)) = (&paging, &infinite) {
                out.push_str(&infinite_helpers(
                    f, n, paging, inf, library, &doc, &client_ty, &data, &err,
                ));
            }
        } else {
            let vars = f.args_type.clone();
            let params = &params[..1];
            let key = Expr::atom(format!("[{}, client.baseUrl]", quote(&f.name)));
            let arrow_params = if f.args_type.is_some() {
                "(args)"
            } else {
                "()"
            };
            out.push_str(&doc_for(
                &doc,
                &format!("Mutation options of `{}`.", f.name),
            ));
            match library {
                Library::Tanstack(_) => {
                    out.push_str(&fmt::signature(
                        0,
                        &format!("export function {}", n.helper),
                        params,
                        " {",
                    ));
                    let mut type_args = vec![data, err];
                    type_args.extend(vars);
                    out.push_str(&open_call(1, "return ", &entry, &type_args));
                    out.push_str(&fmt::statement(2, "mutationKey: ", &key, ","));
                    out.push_str(&arrow_entry(2, "mutationFn", arrow_params, &call));
                    out.push_str("  });\n}\n\n");
                }
                Library::Pinia => {
                    out.push_str(&signature_returning(
                        &format!("export function {}", n.helper),
                        params,
                        &entry,
                        &[data, vars.unwrap_or_else(|| "void".to_owned()), err],
                    ));
                    out.push_str("  return {\n");
                    out.push_str(&fmt::statement(2, "key: ", &key, ","));
                    out.push_str(&arrow_entry(2, "mutation", arrow_params, &call));
                    out.push_str("  };\n}\n\n");
                }
            }
        }
    }
    if out.is_empty() {
        return Ok(None);
    }
    Ok(Some((out, plan.op.deprecated)))
}

/// The local names of the imports the infinite helpers use.
struct Infinite {
    key: String,
    omit: String,
    pages: String,
    entry: String,
    /// `InfiniteData`, imported for TanStack only.
    data: Option<String>,
}

/// `<fn>InfiniteQueryKey` and `<fn>InfiniteOptions` / `<fn>InfiniteQuery`.
#[allow(clippy::too_many_arguments)]
fn infinite_helpers(
    f: &FnPlan,
    n: &Names,
    paging: &Paging,
    inf: &Infinite,
    library: Library,
    doc: &[String],
    client_ty: &str,
    data: &str,
    err: &str,
) -> String {
    let (Some(args_ty), Some(key_name), Some(helper_name)) =
        (&f.args_type, &n.infinite_key, &n.infinite)
    else {
        return String::new();
    };
    let page_key = quote(&paging.param.key);
    let page_ty = format!("{args_ty}[{page_key}]");
    let mut params = vec![format!("client: {client_ty}")];
    params.push(if f.args_optional {
        format!("args: {args_ty} = {{}}")
    } else {
        format!("args: {args_ty}")
    });
    let mut out = String::new();
    out.push_str(&doc_for(
        doc,
        &format!(
            "The key of the infinite query of `{}`: its key without `{}`, then `\"infinite\"`.",
            f.name, paging.param.key
        ),
    ));
    out.push_str(&fmt::signature(
        0,
        &format!("export function {key_name}"),
        &params,
        " {",
    ));
    let omitted = Expr::call(
        &inf.omit,
        vec![Expr::atom("args"), Expr::atom(page_key.clone())],
    );
    out.push_str(&fmt::statement(
        1,
        "return ",
        &Expr::call(
            &inf.key,
            vec![Expr::atom("client"), Expr::atom(quote(&f.name)), omitted],
        ),
        ";",
    ));
    out.push_str("}\n\n");

    let pages_ty = pages_param(&inf.pages, data, &page_ty, paging.next.is_some());
    params.push(pages_ty);
    out.push_str(&doc_for(
        doc,
        &format!("Infinite query options of `{}`.", f.name),
    ));
    out.push_str(&fmt::signature(
        0,
        &format!("export function {helper_name}"),
        &params,
        " {",
    ));
    let (key_field, fn_field) = match library {
        Library::Tanstack(_) => ("queryKey", "queryFn"),
        Library::Pinia => ("key", "query"),
    };
    let type_args = match &inf.data {
        Some(infinite_data) => vec![
            data.to_owned(),
            err.to_owned(),
            infinite_data_arg(infinite_data, data, &page_ty),
            format!("ReturnType<typeof {key_name}>"),
            page_ty.clone(),
        ],
        None => vec![data.to_owned(), err.to_owned(), page_ty.clone()],
    };
    out.push_str(&open_call(1, "return ", &inf.entry, &type_args));
    out.push_str(&fmt::statement(
        2,
        &format!("{key_field}: "),
        &Expr::call(key_name, vec![Expr::atom("client"), Expr::atom("args")]),
        ",",
    ));
    out.push_str(&format!(
        "    initialPageParam: args.{},\n",
        paging.param.key
    ));
    let fetcher = Expr::call(
        &f.name,
        vec![
            Expr::atom("client"),
            Expr::atom(format!("{{ ...args, {0}: pageParam }}", paging.param.key)),
            Expr::atom("{ signal }"),
        ],
    );
    out.push_str(&arrow_entry(
        2,
        fn_field,
        "({ pageParam, signal })",
        &fetcher,
    ));
    let next = match &paging.next {
        Some(steps) => format!("pages.getNextPageParam ?? ((last) => {})", next_expr(steps)),
        None => "pages.getNextPageParam".to_owned(),
    };
    out.push_str(&fmt::statement(
        2,
        "getNextPageParam: ",
        &Expr::atom(next),
        ",",
    ));
    out.push_str("  });\n}\n\n");
    out
}

/// `InfiniteData<Data, Page>` as the middle one of five type arguments
/// (written at two levels of indentation, with a comma after it), broken
/// when it does not fit.
fn infinite_data_arg(name: &str, data: &str, page_ty: &str) -> String {
    let flat = format!("{name}<{data}, {page_ty}>");
    if fmt::width(&flat) + fmt::pad(2).len() < fmt::WIDTH {
        return flat;
    }
    format!("{name}<\n      {data},\n      {page_ty}\n    >")
}

/// `last.next`, `last.meta?.next`: `?.` after a step that may be absent.
fn next_expr(steps: &[NextStep]) -> String {
    let mut out = "last".to_owned();
    let mut optional = false;
    for step in steps {
        out.push_str(if optional { "?." } else { "." });
        out.push_str(&step.field);
        optional = step.optional;
    }
    out
}

/// `pages: PageOptions<Data, Page> = {}`, the type arguments one per line
/// when it does not fit.
fn pages_param(ty: &str, data: &str, page_ty: &str, known: bool) -> String {
    let tail = if known { " = {}" } else { "" };
    let flat = format!("pages: {ty}<{data}, {page_ty}>{tail}");
    if fmt::width(&flat) + 3 <= fmt::WIDTH {
        return flat;
    }
    format!("pages: {ty}<\n    {data},\n    {page_ty}\n  >{tail}")
}

/// `client` and, when the function takes input, `args`.
fn call_args(f: &FnPlan) -> Vec<Expr> {
    let mut a = vec![Expr::atom("client")];
    if f.args_type.is_some() {
        a.push(Expr::atom("args"));
    }
    a
}

/// The helper names of one function.
struct Names {
    key: Option<String>,
    helper: String,
    infinite_key: Option<String>,
    infinite: Option<String>,
}

impl Names {
    fn new(
        f: &FnPlan,
        query: bool,
        paged: bool,
        library: Library,
        used: &mut BTreeSet<String>,
        locals: &mut Locals,
    ) -> Self {
        let mut take = |suffix: &str| {
            let name = Dedupe::Number.claim(used, &format!("{}{suffix}", f.name));
            locals.0.insert(name.clone());
            name
        };
        if query {
            let key = take("QueryKey");
            let helper = take(match library {
                Library::Tanstack(_) => "Options",
                Library::Pinia => "Query",
            });
            let (infinite_key, infinite) = if paged {
                (
                    Some(take("InfiniteQueryKey")),
                    Some(take(match library {
                        Library::Tanstack(_) => "InfiniteOptions",
                        Library::Pinia => "InfiniteQuery",
                    })),
                )
            } else {
                (None, None)
            };
            Self {
                key: Some(key),
                helper,
                infinite_key,
                infinite,
            }
        } else {
            Self {
                key: None,
                helper: take("Mutation"),
                infinite_key: None,
                infinite: None,
            }
        }
    }
}

/// A JSDoc block: the summary, then the extra lines (a deprecation tag).
fn doc_for(extra: &[String], summary: &str) -> String {
    let mut lines = vec![summary.to_owned()];
    if !extra.is_empty() {
        lines.push(String::new());
        lines.extend(extra.iter().cloned());
    }
    fmt::doc_block(0, &lines)
}

/// `<prefix><callee><<type args>>({`, the type arguments one per line when
/// the line is too long.
fn open_call(indent: usize, prefix: &str, callee: &str, type_args: &[String]) -> String {
    let flat = format!(
        "{}{prefix}{callee}<{}>({{",
        fmt::pad(indent),
        type_args.join(", ")
    );
    if fmt::width(&flat) <= fmt::WIDTH {
        return format!("{flat}\n");
    }
    let mut out = format!("{}{prefix}{callee}<\n", fmt::pad(indent));
    out.push_str(&type_arg_lines(indent + 1, type_args));
    out.push_str(&format!("{}>({{\n", fmt::pad(indent)));
    out
}

/// Type arguments one per line (a trailing comma is a syntax error there).
fn type_arg_lines(indent: usize, type_args: &[String]) -> String {
    let lines: Vec<String> = type_args
        .iter()
        .map(|a| format!("{}{a}", fmt::pad(indent)))
        .collect();
    format!("{}\n", lines.join(",\n"))
}

/// `export function name(params): Ret<type args> {`, with the parameters
/// and then the type arguments broken when the line is too long.
fn signature_returning(head: &str, params: &[String], ret: &str, type_args: &[String]) -> String {
    let tail = format!(": {ret}<{}> {{", type_args.join(", "));
    let flat = fmt::signature(0, head, params, &tail);
    if flat.lines().count() == 1
        || fmt::width(flat.lines().last().unwrap_or_default()) <= fmt::WIDTH
    {
        return flat;
    }
    let mut out = format!("{head}(\n");
    for p in params {
        out.push_str(&format!("  {p},\n"));
    }
    out.push_str(&format!("): {ret}<\n"));
    out.push_str(&type_arg_lines(1, type_args));
    out.push_str("> {\n");
    out
}

/// `key: (params) => call,`, the call moved to the next line when it does
/// not fit.
fn arrow_entry(indent: usize, key: &str, params: &str, call: &Expr) -> String {
    let flat = format!("{}{key}: {params} => {},", fmt::pad(indent), call.flat());
    if fmt::width(&flat) <= fmt::WIDTH {
        return format!("{flat}\n");
    }
    format!(
        "{}{key}: {params} =>\n{}",
        fmt::pad(indent),
        fmt::statement(indent + 1, "", call, ",")
    )
}
