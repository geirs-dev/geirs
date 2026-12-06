//! The normalizer: an OpenAPI [`Document`] (+ config) → [`Ir`].
//!
//! Passes, in order (each in its own module):
//!
//! 1. [`resolve`]: `$ref` resolution and cycle detection (recursion marking
//!    runs at the end, on the final type graph)
//! 2. [`nullable`]: nullability folding
//! 3. [`allof`]: `allOf` unwrapping, flattening and distribution
//! 4. [`unions`]: union classification
//! 5. [`hoist`]: hoisting with deterministic names
//! 6. [`filter`]: filters and pruning, standalone schemas; then [`usage`]
//!    marks where each type travels (JSON, form, parameter)
//! 7. [`overrides`]: `[names]`, `x-geirs-name`
//! 8. [`validate`]: final checks
//!
//! Passes 2–5 run per schema as the document is walked (`lower`,
//! `operations`); passes 6–8 run on the assembled IR. Unsupported
//! constructs are always reported as diagnostics, never dropped silently.

#![forbid(unsafe_code)]

mod allof;
mod context;
pub mod filter;
mod hierarchy;
mod hoist;
mod keywords;
mod lower;
mod nullable;
mod operations;
pub mod overrides;
pub mod report;
pub mod resolve;
mod retarget;
mod stream;
mod tuple;
mod unions;
pub mod usage;
pub mod validate;

use std::path::Path;

use geirs_config::{Config, Filter};
use geirs_core::{ApiInfo, Diagnostics, IR_VERSION, Ir, OperationTag};
use geirs_openapi::Document;
use indexmap::IndexMap;

pub use report::{Report, UnionClass};
pub use retarget::{TargetEdits, retarget};

/// The target-neutral inputs of normalization.
#[derive(Debug, Clone)]
pub struct Options {
    pub filter: Filter,
    /// Top-level `[names]`.
    pub names: IndexMap<String, String>,
    /// `[normalize] unsigned_from_minimum`: an integer with `minimum >= 0`
    /// is unsigned (default `true`).
    pub unsigned_from_minimum: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            filter: Filter::default(),
            names: IndexMap::new(),
            unsigned_from_minimum: true,
        }
    }
}

impl Options {
    pub fn from_config(config: &Config) -> Self {
        Self {
            filter: config.filter.clone(),
            names: config.names.clone(),
            unsigned_from_minimum: config.normalize.unsigned_from_minimum,
        }
    }
}

/// The result of normalization. The IR is always produced (best effort);
/// it must not be used when `diagnostics.has_errors()`.
#[derive(Debug, Clone)]
pub struct Output {
    pub ir: Ir,
    pub diagnostics: Diagnostics,
    pub report: Report,
    dropped: filter::Dropped,
}

/// Runs every pass on a loaded document.
pub fn normalize(doc: &Document, options: &Options) -> Output {
    let mut ctx = context::Ctx::new(doc);
    ctx.unsigned_from_minimum = options.unsigned_from_minimum;
    resolve::check_ref_cycles(&mut ctx);
    lower::lower_components(&mut ctx);
    let operations = operations::lower_operations(&mut ctx);
    let security_schemes = operations::lower_security_schemes(&mut ctx);
    unions::apply_fixed(&mut ctx);
    let ignored = std::mem::take(&mut ctx.ignored_types);
    let (types, mut diagnostics, report) = ctx.into_types();

    let mut ir = Ir {
        ir_version: IR_VERSION,
        info: ApiInfo {
            title: doc.info.title.clone(),
            version: doc.info.version.clone(),
            summary: doc.info.summary.clone(),
            description: doc.info.description.clone(),
            openapi_version: doc.openapi.clone(),
            servers: operations::lower_servers(&doc.servers),
            tags: doc
                .tags
                .iter()
                .map(|t| OperationTag {
                    name: t.name.clone(),
                    description: t.description.clone(),
                })
                .collect(),
        },
        types,
        operations,
        unreached_components: Vec::new(),
        security_schemes,
    };
    let dropped = filter::apply(&mut ir, &options.filter, &mut diagnostics);
    usage::apply(&mut ir, &mut diagnostics);
    overrides::apply(&mut ir, doc, &options.names, &mut diagnostics);
    resolve::mark_recursion(&mut ir);
    validate::validate(&ir, &ignored, &mut diagnostics);
    Output {
        ir,
        diagnostics,
        report,
        dropped,
    }
}

/// Normalizes a loaded document. The output's diagnostics are the loader's
/// (`loaded`) then the normalizer's, all located in the files they came
/// from, without the warnings and infos about what `[filter]` dropped.
pub fn normalize_loaded(doc: &Document, loaded: Diagnostics, options: &Options) -> Output {
    let mut out = normalize(doc, options);
    let mut diags = out.dropped.prune_loaded(doc, loaded);
    diags.extend(doc.locate_diagnostics(std::mem::take(&mut out.diagnostics)));
    out.diagnostics = diags;
    out
}

/// Loads a spec file and normalizes it. Returns `None` for the output when
/// the document could not be loaded at all; diagnostics from loading come
/// first in the returned list.
pub fn normalize_path(path: &Path, options: &Options) -> (Option<Output>, Diagnostics) {
    let loaded = geirs_openapi::load_path(path);
    match loaded.document {
        Some(doc) => {
            let out = normalize_loaded(&doc, loaded.diagnostics, options);
            let diags = out.diagnostics.clone();
            (Some(out), diags)
        }
        None => (None, loaded.diagnostics),
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::*;

    /// Normalizes an inline spec (JSON or YAML) with default options.
    pub fn run(spec: &str) -> Output {
        run_with(spec, &Options::default())
    }

    pub fn run_with(spec: &str, options: &Options) -> Output {
        let loaded = geirs_openapi::load_bytes(spec.as_bytes(), None);
        let doc = loaded
            .document
            .unwrap_or_else(|| panic!("{:?}", loaded.diagnostics));
        normalize(&doc, options)
    }

    /// A 3.1 spec with the given `components.schemas` (YAML, indented by 4).
    pub fn schemas(body: &str) -> String {
        format!(
            "openapi: 3.1.0\ninfo: {{title: t, version: '1'}}\npaths: {{}}\ncomponents:\n  schemas:\n{body}"
        )
    }

    pub fn codes(out: &Output) -> Vec<&str> {
        out.diagnostics.iter().map(|d| d.code.as_str()).collect()
    }
}
