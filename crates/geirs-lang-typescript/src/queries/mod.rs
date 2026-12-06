//! Query, mutation and query-key helpers over the `fetch` operations, for
//! TanStack Query v5 (`react`, `vue`, `solid`) and Pinia Colada 1.x.
//!
//! One module per operation (`src/tanstack-query/<op>.ts`,
//! `src/pinia-colada/<op>.ts`) and a barrel, enabled by the
//! `tanstack-query` / `pinia-colada` extensions (a `[targets.extensions.<id>]` table
//! holds its options; `fetch` transport only).
//!
//! | Operation | TanStack | Pinia Colada |
//! |---|---|---|
//! | `GET`, `HEAD`, or listed in `query_operations` | `<fn>QueryKey`, `<fn>Options` | `<fn>QueryKey`, `<fn>Query` |
//! | any other method | `<fn>Mutation` | `<fn>Mutation` |
//! | streaming success | none | none |
//!
//! A query operation with a cursor, token, offset or page parameter also
//! gets infinite helpers (`<fn>InfiniteQueryKey`, `<fn>InfiniteOptions` /
//! `<fn>InfiniteQuery`), found by name (`pagination = "auto"`) or declared
//! in `[[paginate]]`; see [`pagination`].
//!
//! Keys are `[functionName, baseUrl, args]` with `args` copied into plain
//! JSON (`src/runtime/query.ts`), so invalidating `["listPets"]` matches
//! every key of that operation.

mod codegen;
pub mod pagination;

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use geirs_plugin::{EmitCtx, Extension, Output, PluginError, Result, Template};

pub use codegen::emit;

/// Options of `[targets.extensions.tanstack-query]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TanstackOptions {
    /// The framework package the helpers import from:
    /// `@tanstack/<framework>-query`. The helpers are the same for every
    /// framework.
    #[serde(default)]
    pub framework: Framework,
    /// Operation ids that get query helpers although their method is not
    /// `GET` or `HEAD` (a search with a body). Default: none.
    #[serde(default)]
    pub query_operations: Vec<String>,
    /// Infinite query helpers: `auto` (default) finds the page parameter
    /// of a query operation by name; `off` writes none except for the
    /// operations in `paginate`.
    #[serde(default)]
    pub pagination: PaginationMode,
    /// Operations whose paging is declared. Wins over `pagination` and
    /// applies even when it is `off`.
    #[serde(default)]
    pub paginate: Vec<PaginateEntry>,
}

/// Options of `[targets.extensions.pinia-colada]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PiniaOptions {
    /// Operation ids that get query helpers although their method is not
    /// `GET` or `HEAD` (a search with a body). Default: none.
    #[serde(default)]
    pub query_operations: Vec<String>,
    /// Infinite query helpers: `auto` (default) finds the page parameter
    /// of a query operation by name; `off` writes none except for the
    /// operations in `paginate`.
    #[serde(default)]
    pub pagination: PaginationMode,
    /// Operations whose paging is declared. Wins over `pagination` and
    /// applies even when it is `off`.
    #[serde(default)]
    pub paginate: Vec<PaginateEntry>,
}

/// How infinite query helpers are found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PaginationMode {
    /// By the names of the query parameters and of the response fields.
    #[default]
    Auto,
    /// Only the declared operations.
    Off,
}

/// The paging of one operation, declared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PaginateEntry {
    /// The operation id.
    pub operation: String,
    /// The name, in the spec, of the query parameter that holds the page.
    pub param: String,
    /// The dotted path, in the spec's property names, of the next page's
    /// value in the success body (`meta.next_cursor`). Without it the
    /// caller gives `getNextPageParam`.
    #[serde(default)]
    pub next: Option<String>,
}

/// A TanStack Query framework adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Framework {
    #[default]
    React,
    Vue,
    Solid,
}

impl Framework {
    fn package(self) -> &'static str {
        match self {
            Self::React => "@tanstack/react-query",
            Self::Vue => "@tanstack/vue-query",
            Self::Solid => "@tanstack/solid-query",
        }
    }
}

/// A query library the helpers are generated for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Library {
    Tanstack(Framework),
    Pinia,
}

impl Library {
    /// The npm package the helpers import from.
    pub fn package(&self) -> &'static str {
        match self {
            Self::Tanstack(framework) => framework.package(),
            Self::Pinia => "@pinia/colada",
        }
    }

    /// The directory under `src/` (and the subpath of the export).
    pub fn dir(&self) -> &'static str {
        match self {
            Self::Tanstack(_) => "tanstack-query",
            Self::Pinia => "pinia-colada",
        }
    }

    /// The `peerDependencies` range of [`Self::package`].
    pub fn peer_range(&self) -> &'static str {
        match self {
            // The first releases that export `mutationOptions` (TanStack)
            // and `defineInfiniteQueryOptions` (Pinia Colada).
            Self::Tanstack(Framework::React) => "^5.90.0",
            Self::Tanstack(Framework::Vue) => "^5.99.0",
            Self::Tanstack(Framework::Solid) => "^5.91.0",
            Self::Pinia => "^1.2.0",
        }
    }
}

/// One library turned on, with its options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryConfig {
    pub library: Library,
    /// Operation ids treated as queries besides `GET` and `HEAD`.
    pub query_operations: BTreeSet<String>,
    pub pagination: PaginationMode,
    pub paginate: Vec<PaginateEntry>,
}

impl TanstackOptions {
    pub(crate) fn config(&self) -> QueryConfig {
        QueryConfig {
            library: Library::Tanstack(self.framework),
            query_operations: self.query_operations.iter().cloned().collect(),
            pagination: self.pagination,
            paginate: self.paginate.clone(),
        }
    }
}

impl PiniaOptions {
    pub(crate) fn config(&self) -> QueryConfig {
        QueryConfig {
            library: Library::Pinia,
            query_operations: self.query_operations.iter().cloned().collect(),
            pagination: self.pagination,
            paginate: self.paginate.clone(),
        }
    }
}

const TANSTACK_ID: &str = "tanstack-query";
const PINIA_ID: &str = "pinia-colada";

/// The libraries the target's extensions turn on, in the order of
/// `extensions`.
pub fn libraries(cx: &EmitCtx) -> Result<Vec<Library>> {
    let mut out = Vec::new();
    for id in cx.target.extensions.keys() {
        match id.as_str() {
            TANSTACK_ID => {
                let o: TanstackOptions = cx.extension_options(TANSTACK_ID)?;
                out.push(o.config().library);
            }
            PINIA_ID => out.push(Library::Pinia),
            _ => {}
        }
    }
    Ok(out)
}

/// `<id>/module.ts.jinja`, `<id>/index.ts.jinja` and
/// `<id>/runtime/query.ts.jinja`: the same bodies under each extension's
/// own names.
macro_rules! templates {
    ($id:literal) => {
        &[
            Template {
                name: concat!($id, "/module.ts.jinja"),
                source: concat!(
                    "{# geirs:template ",
                    $id,
                    "/module.ts.jinja v1 #}\n",
                    include_str!("../../templates/queries/module.ts.jinja")
                ),
            },
            Template {
                name: concat!($id, "/index.ts.jinja"),
                source: concat!(
                    "{# geirs:template ",
                    $id,
                    "/index.ts.jinja v1 #}\n",
                    include_str!("../../templates/queries/index.ts.jinja")
                ),
            },
            Template {
                name: concat!($id, "/runtime/query.ts.jinja"),
                source: concat!(
                    "{# geirs:template ",
                    $id,
                    "/runtime/query.ts.jinja v1 #}\n",
                    include_str!("../../templates/queries/query.ts.jinja")
                ),
            },
        ]
    };
}

/// Writes the runtime file (once, whichever extension comes first) and the
/// helpers of `config`.
fn emit_library(cx: &EmitCtx, out: &mut Output, config: &QueryConfig) -> Result<()> {
    let id = config.library.dir();
    if cx.target.transport != "fetch" {
        return Err(PluginError::Options(format!(
            "extension `{id}` needs `transport = \"fetch\"` (this target uses `{}`)",
            if cx.target.transport.is_empty() {
                "none"
            } else {
                &cx.target.transport
            }
        )));
    }
    if !out.contains("src/runtime/query.ts") {
        out.add(
            "src/runtime/query.ts",
            cx.render(&format!("{id}/runtime/query.ts.jinja"), &())?,
        )?;
    }
    emit(cx, &crate::fetch::plans(cx), config, out)
}

/// TanStack Query helpers (`[targets.extensions.tanstack-query]`).
#[derive(Debug, Clone, Copy, Default)]
pub struct TanstackQuery;

/// The registered instance.
pub static TANSTACK_QUERY: TanstackQuery = TanstackQuery;

impl Extension for TanstackQuery {
    fn id(&self) -> &'static str {
        TANSTACK_ID
    }

    fn description(&self) -> &'static str {
        "TanStack Query v5 helpers for the fetch client: query and mutation options, query keys, infinite queries (react, vue, solid)"
    }

    fn languages(&self) -> &'static [&'static str] {
        &["typescript"]
    }

    fn options_schema(&self) -> Option<schemars::Schema> {
        Some(schemars::schema_for!(TanstackOptions))
    }

    fn templates(&self) -> &'static [Template] {
        templates!("tanstack-query")
    }

    fn extra_files(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let options: TanstackOptions = cx.extension_options(TANSTACK_ID)?;
        emit_library(cx, out, &options.config())
    }
}

/// Pinia Colada helpers (`[targets.extensions.pinia-colada]`).
#[derive(Debug, Clone, Copy, Default)]
pub struct PiniaColada;

/// The registered instance.
pub static PINIA_COLADA: PiniaColada = PiniaColada;

impl Extension for PiniaColada {
    fn id(&self) -> &'static str {
        PINIA_ID
    }

    fn description(&self) -> &'static str {
        "Pinia Colada 1.x helpers for the fetch client: query and mutation options, query keys, infinite queries"
    }

    fn languages(&self) -> &'static [&'static str] {
        &["typescript"]
    }

    fn options_schema(&self) -> Option<schemars::Schema> {
        Some(schemars::schema_for!(PiniaOptions))
    }

    fn templates(&self) -> &'static [Template] {
        templates!("pinia-colada")
    }

    fn extra_files(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let options: PiniaOptions = cx.extension_options(PINIA_ID)?;
        emit_library(cx, out, &options.config())
    }
}
