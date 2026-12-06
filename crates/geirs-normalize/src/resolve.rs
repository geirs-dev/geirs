//! Pass 1: `$ref` resolution and cycle detection.
//!
//! Schema `$ref`s stay references in the IR (`TypeRef::Named`) when they
//! point to a component schema; refs to any other location are lowered in
//! place (and hoisted if they define a type). This module:
//!
//! - resolves a schema's `$ref` to a canonical pointer and parsed schema,
//!   reporting `E-REF-OUTSIDE-SPEC`, `E-REF-NOT-FOUND`, `E-REF-INVALID`;
//! - follows chains of pure `$ref`s, reporting loops as `E-REF-CYCLE`;
//! - after the IR is built, marks recursive types ([`mark_recursion`]): a
//!   type is recursive when it sits in a strongly connected component of the
//!   type graph that has a cycle; its `recursive_via` lists its edges into
//!   that component.

use std::collections::{HashMap, HashSet};

use geirs_core::diag::codes;
use geirs_core::{Ir, TypeEdge, TypeId, edges_of_type};
use geirs_openapi::{Document, Schema};

use crate::context::Ctx;

/// A resolved `$ref`.
pub(crate) struct Resolved {
    pub pointer: String,
    /// The component name when the target is `#/components/schemas/<name>`.
    pub component: Option<String>,
    pub schema: Schema,
}

/// Resolves `s.reference`. Reports problems at `s.pointer`.
pub(crate) fn resolve(ctx: &mut Ctx<'_>, s: &Schema) -> Option<Resolved> {
    let r = s.reference.as_deref()?;
    if ctx.doc.is_reported_ref(&s.pointer) {
        return None; // the loader already reported this `$ref`
    }
    let pointer = match ctx.doc.resolve_schema_ref(r) {
        Ok(p) => p,
        Err(mut d) => {
            d.location = Some(s.pointer.clone());
            ctx.diags.push(d);
            return None;
        }
    };
    let component = Document::component_name(&pointer);
    let Some(schema) = ctx.schema_at(&pointer) else {
        ctx.diags.emit(
            codes::E_REF_INVALID,
            &s.pointer,
            format!("`$ref` `{r}` does not point to a schema"),
        );
        return None;
    };
    Some(Resolved {
        pointer,
        component,
        schema,
    })
}

/// A schema made only of `$ref` plus annotations.
pub(crate) fn is_pure_ref(s: &Schema) -> bool {
    s.reference.is_some() && !s.has_structure_besides_ref()
}

/// Follows pure `$ref`s until a schema with structure is reached.
pub(crate) fn deref_chain(ctx: &mut Ctx<'_>, s: &Schema) -> Option<Schema> {
    let mut cur = s.clone();
    let mut seen = HashSet::new();
    while is_pure_ref(&cur) {
        if !seen.insert(cur.pointer.clone()) {
            ctx.diags.emit(
                codes::E_REF_CYCLE,
                &s.pointer,
                "this `$ref` chain loops without reaching a definition",
            );
            return None;
        }
        cur = resolve(ctx, &cur)?.schema;
    }
    Some(cur)
}

/// Reports component schemas that are pure `$ref` loops (`A: {$ref: B}`,
/// `B: {$ref: A}`).
pub(crate) fn check_ref_cycles(ctx: &mut Ctx<'_>) {
    let doc = ctx.doc;
    for schema in doc.components.schemas.values() {
        if is_pure_ref(schema) {
            let _ = deref_chain(ctx, schema);
        }
    }
}

/// Computes `recursive_via` for every type (Tarjan's SCC algorithm,
/// iterative, deterministic: types in `ir.types` order).
pub fn mark_recursion(ir: &mut Ir) {
    let ids: Vec<TypeId> = ir.types.keys().cloned().collect();
    let index_of: HashMap<&TypeId, usize> = ids.iter().enumerate().map(|(i, id)| (id, i)).collect();
    let edges: Vec<Vec<(usize, geirs_core::TypeEdge)>> = ids
        .iter()
        .map(|id| {
            edges_of_type(&ir.types[id].kind)
                .into_iter()
                .filter_map(|e| index_of.get(&e.target).map(|&j| (j, e)))
                .collect()
        })
        .collect();
    let scc = tarjan(ids.len(), &edges);
    for (i, id) in ids.iter().enumerate() {
        let mut via = Vec::new();
        for (j, e) in &edges[i] {
            if scc[*j] == scc[i] {
                let edge = TypeEdge {
                    slot: e.slot.clone(),
                    target: e.target.clone(),
                    through_collection: e.through_collection,
                };
                if !via.contains(&edge) {
                    via.push(edge);
                }
            }
        }
        if let Some(def) = ir.types.get_mut(id) {
            def.recursive_via = via;
        }
    }
}

/// Returns the SCC index of every node.
fn tarjan(n: usize, edges: &[Vec<(usize, geirs_core::TypeEdge)>]) -> Vec<usize> {
    const UNSET: usize = usize::MAX;
    let mut index = vec![UNSET; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut stack = Vec::new();
    let mut comp = vec![UNSET; n];
    let mut next_index = 0;
    let mut next_comp = 0;
    for root in 0..n {
        if index[root] != UNSET {
            continue;
        }
        // (node, next edge position)
        let mut call: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = next_index;
        low[root] = next_index;
        next_index += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(&mut (v, ref mut pos)) = call.last_mut() {
            if *pos < edges[v].len() {
                let w = edges[v][*pos].0;
                *pos += 1;
                if index[w] == UNSET {
                    index[w] = next_index;
                    low[w] = next_index;
                    next_index += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    call.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                call.pop();
                if let Some(&(parent, _)) = call.last() {
                    low[parent] = low[parent].min(low[v]);
                }
                if low[v] == index[v] {
                    while let Some(w) = stack.pop() {
                        on_stack[w] = false;
                        comp[w] = next_comp;
                        if w == v {
                            break;
                        }
                    }
                    next_comp += 1;
                }
            }
        }
    }
    // A single node is only recursive if it has a self edge; give
    // non-recursive singletons a unique component so the check
    // `scc[j] == scc[i]` only holds for real cycles. Self edges keep the
    // same component, which is what we want.
    comp
}

#[cfg(test)]
mod tests {
    use super::*;
    use geirs_core::*;

    fn ty(name: &str, fields: &[(&str, TypeRef)]) -> (TypeId, TypeDef) {
        (
            TypeId::new(name),
            TypeDef {
                name: Name::new(name),
                doc: Doc::default(),
                deprecated: false,
                origin: TypeOrigin::Component,
                source: format!("#/components/schemas/{name}"),
                recursive_via: vec![],
                usage: Usage::default(),
                constraints: Constraints::default(),
                kind: TypeKind::Struct(StructDef {
                    fields: fields
                        .iter()
                        .map(|(w, t)| Field {
                            wire_name: (*w).into(),
                            name: Name::new(*w),
                            ty: t.clone(),
                            presence: Presence::Optional,
                            nullable: false,
                            default: None,
                            fixed: None,
                            doc: Doc::default(),
                            deprecated: false,
                            read_only: false,
                            write_only: false,
                            constraints: Constraints::default(),
                            source: String::new(),
                        })
                        .collect(),
                    additional: None,
                }),
            },
        )
    }

    #[test]
    fn marks_direct_mutual_and_collection_cycles() {
        let mut ir = Ir {
            ir_version: IR_VERSION,
            info: ApiInfo {
                title: String::new(),
                version: String::new(),
                summary: None,
                description: None,
                openapi_version: "3.1.0".into(),
                servers: vec![],
                tags: vec![],
            },
            types: [
                ty("Node", &[("next", TypeRef::named("Node"))]),
                ty(
                    "A",
                    &[("b", TypeRef::named("B")), ("leaf", TypeRef::named("Leaf"))],
                ),
                ty("B", &[("a", TypeRef::array(TypeRef::named("A")))]),
                ty("Leaf", &[("x", TypeRef::string())]),
            ]
            .into_iter()
            .collect(),
            operations: vec![],
            unreached_components: vec![],
            security_schemes: vec![],
        };
        mark_recursion(&mut ir);
        let via = |n: &str| ir.types[&TypeId::new(n)].recursive_via.clone();
        assert_eq!(via("Node").len(), 1);
        assert_eq!(via("A").len(), 1);
        assert!(!via("A")[0].through_collection);
        assert_eq!(via("B")[0].target.0, "A");
        assert!(via("B")[0].through_collection);
        assert!(via("Leaf").is_empty());
    }
}
