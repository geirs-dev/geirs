//! The split plan: which model types share
//! a unit (a module, a file).
//!
//! [`partition`] is language-neutral: type ids in, groups of type ids out;
//! each language decides what a unit becomes (TypeScript: one module per
//! unit). The rules:
//!
//! 1. each strongly connected component of the type graph is one unit, so
//!    units never import each other in a cycle;
//! 2. a unit made only of hoisted or derived types (inline schemas the
//!    normalizer named) that exactly one other unit references, and no
//!    operation references, joins that unit (repeated, so a chain of
//!    private children collapses into its root);
//! 3. every other type is a unit of its own.
//!
//! Units come out in IR order of their first type; a unit lists its types
//! in IR order.

use std::collections::{BTreeMap, BTreeSet};

use geirs_core::{Ir, TypeId, TypeOrigin, edges_of_type, ids_of_operation};

/// One unit of the split plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The type the unit is named after: the first type (IR order) of the
    /// component it started from; merged children never rename it.
    pub root: TypeId,
    /// Every type of the unit, in IR order.
    pub types: Vec<TypeId>,
}

/// Groups `ids` (a subset of `ir.types`, e.g. the types a backend emits)
/// into units.
pub fn partition(ir: &Ir, ids: &[TypeId]) -> Vec<Unit> {
    let index: BTreeMap<&TypeId, usize> = ids.iter().enumerate().map(|(i, id)| (id, i)).collect();
    let n = ids.len();
    // Edges between emitted types only.
    let mut succ: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    for (i, id) in ids.iter().enumerate() {
        if let Some(def) = ir.types.get(id) {
            for e in edges_of_type(&def.kind) {
                if let Some(&j) = index.get(&e.target) {
                    succ[i].insert(j);
                }
            }
        }
    }
    let comp = scc(&succ);
    // Units as components, numbered by their first member (IR order).
    let mut unit_of_comp: BTreeMap<usize, usize> = BTreeMap::new();
    let mut units: Vec<Vec<usize>> = Vec::new();
    for (i, &c) in comp.iter().enumerate() {
        let u = *unit_of_comp.entry(c).or_insert_with(|| {
            units.push(Vec::new());
            units.len() - 1
        });
        units[u].push(i);
    }
    // The first member of each component names its unit.
    let roots: Vec<usize> = units.iter().map(|u| u[0]).collect();
    let mut unit: Vec<usize> = comp.iter().map(|c| unit_of_comp[c]).collect();

    // Types that operations reference directly stay where they are.
    let used_by_ops: BTreeSet<usize> = ir
        .operations
        .iter()
        .flat_map(ids_of_operation)
        .filter_map(|id| index.get(&id).copied())
        .collect();
    let private = |members: &[usize]| {
        members.iter().all(|&i| {
            !used_by_ops.contains(&i)
                && ir
                    .types
                    .get(&ids[i])
                    .is_some_and(|d| d.origin != TypeOrigin::Component)
        })
    };

    // Merge private units into their only referencing unit, to a fixpoint.
    loop {
        let mut changed = false;
        for u in 0..units.len() {
            if units[u].is_empty() || !private(&units[u]) {
                continue;
            }
            let mut referrers: BTreeSet<usize> = BTreeSet::new();
            for (i, s) in succ.iter().enumerate() {
                if unit[i] != u && s.iter().any(|j| unit[*j] == u) {
                    referrers.insert(unit[i]);
                }
            }
            if referrers.len() == 1 {
                let Some(&target) = referrers.iter().next() else {
                    continue;
                };
                let moved = std::mem::take(&mut units[u]);
                for &i in &moved {
                    unit[i] = target;
                }
                units[target].extend(moved);
                units[target].sort_unstable();
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut out: Vec<(usize, Vec<usize>)> = roots
        .into_iter()
        .zip(units)
        .filter(|(_, u)| !u.is_empty())
        .collect();
    out.sort_by_key(|(_, u)| u.first().copied().unwrap_or(usize::MAX));
    out.into_iter()
        .map(|(root, u)| Unit {
            root: ids[root].clone(),
            types: u.into_iter().map(|i| ids[i].clone()).collect(),
        })
        .collect()
}

/// Strongly connected components (Tarjan, iterative); returns a component
/// number per node. Deterministic for a given graph.
fn scc(succ: &[BTreeSet<usize>]) -> Vec<usize> {
    let n = succ.len();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut comp = vec![usize::MAX; n];
    let mut next_index = 0usize;
    let mut next_comp = 0usize;
    let adj: Vec<Vec<usize>> = succ.iter().map(|s| s.iter().copied().collect()).collect();
    for root in 0..n {
        if index[root] != usize::MAX {
            continue;
        }
        // (node, next child position)
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = next_index;
        low[root] = next_index;
        next_index += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(&mut (v, ref mut pos)) = work.last_mut() {
            if *pos < adj[v].len() {
                let w = adj[v][*pos];
                *pos += 1;
                if index[w] == usize::MAX {
                    index[w] = next_index;
                    low[w] = next_index;
                    next_index += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    work.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                work.pop();
                if let Some(&(parent, _)) = work.last() {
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
    comp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components() {
        // 0 -> 1 -> 2 -> 1, 3 alone
        let succ = vec![
            BTreeSet::from([1]),
            BTreeSet::from([2]),
            BTreeSet::from([1]),
            BTreeSet::new(),
        ];
        let c = scc(&succ);
        assert_eq!(c[1], c[2]);
        assert_ne!(c[0], c[1]);
        assert_ne!(c[3], c[0]);
    }
}
