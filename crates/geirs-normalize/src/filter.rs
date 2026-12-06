//! Pass 6: filters and pruning.
//!
//! 1. *Standalone* component schemas are found first, against **all**
//!    operations: component schemas no operation reaches.
//! 2. Deprecated operations are dropped (`I-OPERATION-DEPRECATED-DROPPED`) unless
//!    `deprecated_operations = "keep"` or `include_operations` names them.
//!    Operations are then filtered by `[filter]`: `include_tags`, `exclude_tags`,
//!    `include_operations`, `exclude_operations`, `include_paths` (globs:
//!    `*` within a segment, `**` across segments). Empty lists don't
//!    constrain.
//! 3. Types are pruned to what the kept operations reach, plus the kept
//!    standalone schemas (`standalone = "keep" | "drop" | [names]`), plus
//!    `keep_types`, plus everything those reference.
//! 4. `Ir::standalone` is recomputed on the result: component schemas in
//!    `types` that no kept operation reaches.
//!
//! Filter entries that match nothing are reported as `W-FILTER-UNKNOWN`.
//! Earlier warnings and infos located under a dropped operation, a path item
//! with no kept operation or a pruned type are discarded: they describe code
//! that is not generated. [`Dropped`] does the same for the loader's. Errors
//! stay, and so does anything located elsewhere (a shared
//! `components/parameters` entry, say).

use std::collections::{HashSet, VecDeque};

use geirs_config::{DeprecatedOperations, Filter, Standalone, StandaloneMode};
use geirs_core::diag::codes;
use geirs_core::{
    Diagnostic, Diagnostics, Ir, Operation, OperationId, TypeId, TypeOrigin, edges_of_type,
    ids_of_operation,
};
use geirs_openapi::Document;

/// Types reachable from `roots` (inclusive).
pub fn closure(ir: &Ir, roots: impl IntoIterator<Item = TypeId>) -> HashSet<TypeId> {
    let mut seen = HashSet::new();
    let mut queue: VecDeque<TypeId> = roots.into_iter().collect();
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id.clone()) {
            continue;
        }
        if let Some(def) = ir.types.get(&id) {
            for e in edges_of_type(&def.kind) {
                if !seen.contains(&e.target) {
                    queue.push_back(e.target);
                }
            }
        }
    }
    seen
}

/// Types reachable from the given operations.
pub(crate) fn reachable_from_ops<'a>(
    ir: &Ir,
    ops: impl IntoIterator<Item = &'a Operation>,
) -> HashSet<TypeId> {
    let roots: Vec<TypeId> = ops.into_iter().flat_map(ids_of_operation).collect();
    closure(ir, roots)
}

/// Component types no operation in `ir.operations` reaches, in type order.
pub fn standalone_types(ir: &Ir) -> Vec<TypeId> {
    let reached = reachable_from_ops(ir, &ir.operations);
    ir.types
        .iter()
        .filter(|(id, def)| def.origin == TypeOrigin::Component && !reached.contains(*id))
        .map(|(id, _)| id.clone())
        .collect()
}

/// Whether a `[filter]` list names the operation.
fn listed(list: &[String], id: &OperationId) -> bool {
    list.iter().any(|o| o == id.as_str())
}

fn warn(diags: &mut Diagnostics, msg: String) {
    diags.push(Diagnostic::new(codes::W_FILTER_UNKNOWN, None, msg));
}

/// Applies `[filter]` to the IR and returns what it dropped.
pub fn apply(ir: &mut Ir, filter: &Filter, diags: &mut Diagnostics) -> Dropped {
    let earlier = std::mem::take(diags);
    let before = Sources::of(ir);
    let standalone_all = standalone_types(ir);

    // Unknown filter entries.
    let all_tags: HashSet<&str> = ir
        .operations
        .iter()
        .flat_map(|o| o.tags.iter().map(String::as_str))
        .collect();
    for t in filter.include_tags.iter().chain(&filter.exclude_tags) {
        if !all_tags.contains(t.as_str()) {
            warn(
                diags,
                format!("filter tag `{t}` is not used by any operation"),
            );
        }
    }
    for o in filter
        .include_operations
        .iter()
        .chain(&filter.exclude_operations)
    {
        if !ir.operations.iter().any(|op| &op.id == o) {
            warn(diags, format!("filter operation `{o}` does not exist"));
        }
    }
    for p in &filter.include_paths {
        if !ir
            .operations
            .iter()
            .any(|op| glob_match(p, &op.path.template))
        {
            warn(diags, format!("filter path `{p}` matches no operation"));
        }
    }
    for t in &filter.keep_types {
        if !ir.types.contains_key(t.as_str()) {
            warn(diags, format!("`keep_types` entry `{t}` is not a type"));
        }
    }

    if filter.deprecated_operations == DeprecatedOperations::Drop {
        for op in &ir.operations {
            if op.deprecated && !listed(&filter.include_operations, &op.id) {
                diags.push(
                    Diagnostic::new(
                        codes::I_OPERATION_DEPRECATED_DROPPED,
                        Some(&op.source),
                        format!("deprecated operation `{}` is left out", op.id),
                    )
                    .with_hint(
                        "set `deprecated_operations = \"keep\"` in `[filter]` (or list it in `include_operations`) to generate it",
                    ),
                );
            }
        }
        ir.operations
            .retain(|op| !op.deprecated || listed(&filter.include_operations, &op.id));
    }
    ir.operations.retain(|op| keep_operation(op, filter));

    let mut roots: Vec<TypeId> = reachable_from_ops(ir, &ir.operations).into_iter().collect();
    match &filter.standalone {
        Standalone::Mode(StandaloneMode::Keep) => roots.extend(standalone_all.iter().cloned()),
        Standalone::Mode(StandaloneMode::Drop) => {}
        Standalone::Names(names) => {
            for n in names {
                let id = TypeId::new(n.as_str());
                if standalone_all.contains(&id) {
                    roots.push(id);
                } else {
                    warn(
                        diags,
                        format!("`standalone` entry `{n}` is not a standalone schema"),
                    );
                }
            }
        }
    }
    roots.extend(filter.keep_types.iter().map(|t| TypeId::new(t.as_str())));
    let keep = closure(ir, roots);
    ir.types.retain(|id, _| keep.contains(id));
    ir.unreached_components = standalone_types(ir);

    let dropped = before.dropped_from(ir);
    let own = std::mem::replace(
        diags,
        Diagnostics(
            earlier
                .0
                .into_iter()
                .filter(|d| {
                    d.is_error() || !dropped.covers(d.location.as_deref(), &|p| p.to_owned())
                })
                .collect(),
        ),
    );
    diags.extend(own);
    dropped
}

/// Spec pointers of the IR's operations, their path items and its types.
struct Sources {
    operations: HashSet<String>,
    path_items: HashSet<String>,
    types: HashSet<String>,
}

impl Sources {
    fn of(ir: &Ir) -> Self {
        Self {
            operations: ir.operations.iter().map(|o| o.source.clone()).collect(),
            path_items: ir
                .operations
                .iter()
                .filter_map(|o| o.source.rsplit_once('/').map(|(p, _)| p.to_owned()))
                .collect(),
            types: ir.types.values().map(|t| t.source.clone()).collect(),
        }
    }

    /// What `self` has and `ir` no longer has.
    fn dropped_from(self, ir: &Ir) -> Dropped {
        let kept = Self::of(ir);
        let gone = |all: HashSet<String>, kept: &HashSet<String>| -> Vec<String> {
            all.into_iter().filter(|p| !kept.contains(p)).collect()
        };
        Dropped {
            roots: [
                gone(self.operations, &kept.operations),
                gone(self.path_items, &kept.path_items),
                gone(self.types, &kept.types),
            ]
            .concat(),
            kept: kept.operations.into_iter().chain(kept.types).collect(),
        }
    }
}

/// The spec nodes `[filter]` dropped: operations, path items left with no
/// operation, and pruned types.
#[derive(Debug, Clone)]
pub struct Dropped {
    roots: Vec<String>,
    kept: Vec<String>,
}

impl Dropped {
    /// The loader's `diags` without the warnings and infos about a dropped
    /// node. Their pointers are already located in `doc`'s files.
    pub fn prune_loaded(&self, doc: &Document, diags: Diagnostics) -> Diagnostics {
        Diagnostics(
            diags
                .0
                .into_iter()
                .filter(|d| d.is_error() || !self.covers(d.location.as_deref(), &|p| doc.locate(p)))
                .collect(),
        )
    }

    /// Whether `location` is under a dropped node and under no kept one: a
    /// kept type can be hoisted from inside a dropped operation. `locate`
    /// maps a bundled pointer to the form `location` is in.
    fn covers(&self, location: Option<&str>, locate: &dyn Fn(&str) -> String) -> bool {
        let Some(location) = location else {
            return false;
        };
        let under = |root: &String| {
            let root = locate(root);
            location
                .strip_prefix(root.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        self.roots.iter().any(under) && !self.kept.iter().any(under)
    }
}

fn keep_operation(op: &Operation, f: &Filter) -> bool {
    let has_tag = |list: &[String]| op.tags.iter().any(|t| list.contains(t));
    (f.include_tags.is_empty() || has_tag(&f.include_tags))
        && !has_tag(&f.exclude_tags)
        && (f.include_operations.is_empty() || listed(&f.include_operations, &op.id))
        && !listed(&f.exclude_operations, &op.id)
        && (f.include_paths.is_empty()
            || f.include_paths
                .iter()
                .any(|p| glob_match(p, &op.path.template)))
}

/// Path glob: `*` matches within one segment, `**` matches any number of
/// segments (including none).
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pat: Vec<&str> = pattern.trim_matches('/').split('/').collect();
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    match_segments(&pat, &segs)
}

fn match_segments(pat: &[&str], segs: &[&str]) -> bool {
    match pat.split_first() {
        None => segs.is_empty(),
        Some((&"**", rest)) => (0..=segs.len()).any(|i| match_segments(rest, &segs[i..])),
        Some((p, rest)) => match segs.split_first() {
            Some((s, srest)) => {
                match_segment(p.as_bytes(), s.as_bytes()) && match_segments(rest, srest)
            }
            None => false,
        },
    }
}

fn match_segment(p: &[u8], s: &[u8]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some((b'*', rest)) => (0..=s.len()).any(|i| match_segment(rest, &s[i..])),
        Some((c, rest)) => s
            .split_first()
            .is_some_and(|(d, srest)| c == d && match_segment(rest, srest)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::Options;
    use crate::test_util::{codes, run_with};

    const SPEC: &str = "openapi: 3.1.0\ninfo: {title: t, version: '1'}\npaths:\n  /a:\n    get:\n      operationId: a\n      tags: [pub]\n      responses: {'200': {description: ok, content: {application/json: {schema: {$ref: '#/components/schemas/A'}}}}}\n  /b:\n    get:\n      operationId: b\n      tags: [priv]\n      responses: {'200': {description: ok, content: {application/json: {schema: {$ref: '#/components/schemas/B'}}}}}\ncomponents:\n  schemas:\n    A: {type: string}\n    B: {type: string}\n    S: {type: object, properties: {a: {$ref: '#/components/schemas/A'}}}\n";

    #[test]
    fn deprecated_operations_are_dropped_by_default() {
        let spec = SPEC.replace(
            "      operationId: b\n",
            "      operationId: b\n      deprecated: true\n",
        );
        let ids = |o: &crate::Output| o.ir.types.keys().map(|k| k.0.clone()).collect::<Vec<_>>();
        let out = run_with(&spec, &Options::default());
        assert_eq!(out.ir.operations.len(), 1);
        // B was only used by the dropped operation; it is not standalone.
        assert_eq!(ids(&out), ["A", "S"]);
        assert_eq!(codes(&out), ["I-OPERATION-DEPRECATED-DROPPED"]);

        let mut options = Options::default();
        options.filter.deprecated_operations = DeprecatedOperations::Keep;
        let out = run_with(&spec, &options);
        assert_eq!(out.ir.operations.len(), 2);
        assert!(codes(&out).is_empty());

        let mut options = Options::default();
        options.filter.include_operations = vec!["b".into()];
        let out = run_with(&spec, &options);
        assert_eq!(out.ir.operations.len(), 1);
        assert_eq!(out.ir.operations[0].id, "b");
    }

    #[test]
    fn tags_prune_types_and_standalone_modes() {
        let ids = |o: &crate::Output| o.ir.types.keys().map(|k| k.0.clone()).collect::<Vec<_>>();
        let out = run_with(SPEC, &Options::default());
        assert_eq!(ids(&out), ["A", "B", "S"]);
        assert_eq!(out.ir.unreached_components, [TypeId::new("S")]);

        let mut options = Options::default();
        options.filter.include_tags = vec!["pub".into()];
        let out = run_with(SPEC, &options);
        assert_eq!(out.ir.operations.len(), 1);
        assert_eq!(ids(&out), ["A", "S"]);

        options.filter.standalone = Standalone::Mode(StandaloneMode::Drop);
        let out = run_with(SPEC, &options);
        assert_eq!(ids(&out), ["A"]);
        assert!(out.ir.unreached_components.is_empty());

        options.filter.keep_types = vec!["B".into(), "Nope".into()];
        let out = run_with(SPEC, &options);
        assert_eq!(ids(&out), ["A", "B"]);
        assert_eq!(out.ir.unreached_components, [TypeId::new("B")]);
        assert_eq!(codes(&out), ["W-FILTER-UNKNOWN"]);
    }

    #[test]
    fn globs() {
        assert!(glob_match("/documents/**", "/documents"));
        assert!(glob_match("/documents/**", "/documents/{id}/export"));
        assert!(glob_match("/documents/*", "/documents/{id}"));
        assert!(!glob_match("/documents/*", "/documents/{id}/export"));
        assert!(glob_match("/doc*", "/documents"));
        assert!(glob_match("/**/export", "/documents/{id}/export"));
        assert!(!glob_match("/tags", "/documents"));
    }
}
