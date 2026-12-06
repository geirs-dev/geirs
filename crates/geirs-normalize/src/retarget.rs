//! Per-target edits of a normalized IR.
//!
//! The normalizer builds one IR for the spec. A target can change it: its
//! `[targets.names]` rename items, and its transport can leave out operations
//! it cannot stream. [`retarget`] applies those edits and then restores every
//! invariant `docs/ir.md` states, so a plugin can trust the IR it receives:
//!
//! - types that only the dropped operations reached are dropped, as
//!   `[filter]` drops them;
//! - `standalone` and each type's `usage` are recomputed.
//!
//! Recursion marks need no update: a strongly connected component of the
//! type graph is kept or dropped as a whole. No edit adds an edge to the type
//! graph, so a target cannot create a cycle the normalizer did not check
//! (`E-REF-CYCLE`, `E-UNION-CYCLE`).

use std::collections::HashSet;

use geirs_core::{Diagnostics, Ir, OperationId, TypeId};
use indexmap::IndexMap;

use crate::filter::{closure, reachable_from_ops, standalone_types};

/// What one target changes in the IR.
#[derive(Debug, Clone, Copy, Default)]
pub struct TargetEdits<'a> {
    /// `[targets.names]`, with the same keys as the top-level `[names]`.
    pub names: Option<&'a IndexMap<String, String>>,
    /// Ids of the operations the target leaves out.
    pub drop_operations: &'a [OperationId],
}

/// Returns a copy of `ir` with `edits` applied and every invariant restored.
///
/// Renames report `E-RENAME-UNKNOWN`, `E-RENAME-INVALID` and
/// `E-NAME-COLLISION` into `diags`, as the top-level `[names]` do.
///
/// A type the normalizer kept although no operation reached it (a standalone
/// schema, a `keep_types` entry) stays. A `keep_types` entry that only a
/// dropped operation reached is dropped with it, because the target does not
/// see `[filter]`.
pub fn retarget(ir: &Ir, edits: &TargetEdits<'_>, diags: &mut Diagnostics) -> Ir {
    let mut ir = ir.clone();
    if let Some(names) = edits.names.filter(|n| !n.is_empty()) {
        crate::overrides::rename(&mut ir, names, diags);
    }
    if edits.drop_operations.is_empty() {
        return ir;
    }
    let reached_before = reachable_from_ops(&ir, &ir.operations);
    let kept_without_operation: Vec<TypeId> = ir
        .types
        .keys()
        .filter(|id| !reached_before.contains(*id))
        .cloned()
        .collect();
    let dropped: HashSet<&str> = edits
        .drop_operations
        .iter()
        .map(OperationId::as_str)
        .collect();
    ir.operations.retain(|op| !dropped.contains(op.id.as_str()));
    let mut roots: Vec<TypeId> = reachable_from_ops(&ir, &ir.operations)
        .into_iter()
        .collect();
    roots.extend(kept_without_operation);
    let keep = closure(&ir, roots);
    ir.types.retain(|id, _| keep.contains(id));
    ir.unreached_components = standalone_types(&ir);
    // The usage pass also warns about raw bytes in JSON; the normalizer has
    // reported those already.
    crate::usage::apply(&mut ir, &mut Diagnostics::default());
    ir
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::run;

    const SPEC: &str = r##"
openapi: 3.1.0
info: {title: t, version: '1'}
paths:
  /a:
    get:
      operationId: a
      responses:
        "200": {description: ok, content: {application/json: {schema: {$ref: "#/components/schemas/A"}}}}
  /b:
    get:
      operationId: b
      responses:
        "200": {description: ok, content: {application/json: {schema: {$ref: "#/components/schemas/B"}}}}
components:
  schemas:
    A: {type: object, properties: {s: {$ref: "#/components/schemas/Shared"}}}
    B: {type: object, properties: {s: {$ref: "#/components/schemas/Shared"}, only: {$ref: "#/components/schemas/OnlyB"}}}
    Shared: {type: object, properties: {x: {type: string}}}
    OnlyB: {type: object, properties: {y: {type: string}}}
    Loose: {type: object, properties: {z: {type: string}}}
"##;

    #[test]
    fn dropping_an_operation_drops_the_types_only_it_reached() {
        let ir = run(SPEC).ir;
        assert_eq!(ir.unreached_components, [TypeId::new("Loose")]);
        let drop = [OperationId::new("b")];
        let edits = TargetEdits {
            names: None,
            drop_operations: &drop,
        };
        let out = retarget(&ir, &edits, &mut Diagnostics::default());
        let ids: Vec<&str> = out.types.keys().map(TypeId::as_str).collect();
        assert_eq!(ids, ["A", "Shared", "Loose"]);
        assert_eq!(out.unreached_components, [TypeId::new("Loose")]);
        assert_eq!(out.operations.len(), 1);
    }

    #[test]
    fn renames_report_like_the_top_level_names() {
        let ir = run(SPEC).ir;
        let names: IndexMap<String, String> = [
            ("type:A".to_owned(), "Alpha".to_owned()),
            ("type:Nope".to_owned(), "X".to_owned()),
        ]
        .into_iter()
        .collect();
        let edits = TargetEdits {
            names: Some(&names),
            drop_operations: &[],
        };
        let mut diags = Diagnostics::default();
        let out = retarget(&ir, &edits, &mut diags);
        assert_eq!(out.types["A"].name.words, ["alpha"]);
        let codes: Vec<&str> = diags.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["E-RENAME-UNKNOWN"]);
    }

    #[test]
    fn no_edits_change_nothing() {
        let ir = run(SPEC).ir;
        let out = retarget(&ir, &TargetEdits::default(), &mut Diagnostics::default());
        assert_eq!(out, ir);
    }
}
