//! The model modules of a Python target: `src/<package>/models/enums.py`
//! with every enum, the other types by the units of the shared split plan
//! ([`geirs_plugin::layout::partition`]), each one module
//! `src/<package>/models/<stem>.py` named after its root type, and the lazy
//! index `models/__init__.py` that makes every name reachable as
//! `<package>.models.X` (ADR `plugin-models-split-per-unit`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use geirs_core::{Ir, Name, TypeId, TypeKind, edges_of_type};
use geirs_plugin::layout::partition;
use geirs_plugin::{EmitCtx, Naming};
use serde::Serialize;

/// The module that holds every enum: `models/enums.py`.
pub(crate) const ENUMS_STEM: &str = "enums";

/// One model module.
#[derive(Debug, Clone)]
pub(crate) struct Unit {
    pub stem: String,
    pub ids: Vec<TypeId>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Layout {
    pub units: Vec<Unit>,
    stem_of: BTreeMap<TypeId, String>,
}

impl Layout {
    /// Lays out `ids` (the emitted types): every enum in [`ENUMS_STEM`], the
    /// other types by the shared split plan. Enums refer to no other type,
    /// so their module never takes part in an import cycle. Stems are
    /// unique ignoring case (case-insensitive file systems) and never
    /// `__init__`.
    pub fn new(ir: &Ir, ids: &[TypeId], naming: &dyn Naming) -> Self {
        let is_enum = |id: &TypeId| {
            ir.types
                .get(id)
                .is_some_and(|d| matches!(d.kind, TypeKind::Enum(_)))
        };
        let mut taken: BTreeSet<String> = BTreeSet::from(["__init__".to_owned()]);
        let mut units = Vec::new();
        let mut stem_of = BTreeMap::new();
        let enums: Vec<TypeId> = ids.iter().filter(|id| is_enum(id)).cloned().collect();
        if !enums.is_empty() {
            taken.insert(ENUMS_STEM.to_owned());
            for id in &enums {
                stem_of.insert(id.clone(), ENUMS_STEM.to_owned());
            }
            units.push(Unit {
                stem: ENUMS_STEM.to_owned(),
                ids: enums,
            });
        }
        for unit in partition(ir, ids) {
            let types: Vec<TypeId> = unit.types.into_iter().filter(|id| !is_enum(id)).collect();
            if types.is_empty() {
                continue;
            }
            let root = if is_enum(&unit.root) {
                &types[0]
            } else {
                &unit.root
            };
            let base = match ir.types.get(root) {
                Some(def) => naming.module_name(&def.name),
                None => naming.module_name(&Name::new(root.as_str())),
            };
            let mut stem = base.clone();
            let mut n = 2;
            while !taken.insert(stem.to_lowercase()) {
                stem = format!("{base}_{n}");
                n += 1;
            }
            for id in &types {
                stem_of.insert(id.clone(), stem.clone());
            }
            units.push(Unit { stem, ids: types });
        }
        Self { units, stem_of }
    }

    pub fn stem_of(&self, id: &TypeId) -> Option<&str> {
        self.stem_of.get(id).map(String::as_str)
    }
}

/// The emitted types (no type overrides) and their layout.
pub(crate) fn layout(cx: &EmitCtx) -> Layout {
    let ids: Vec<TypeId> = cx
        .ir
        .types
        .keys()
        .filter(|id| cx.type_override(id).is_none())
        .cloned()
        .collect();
    Layout::new(cx.ir, &ids, cx.naming())
}

/// `true` when `word` occurs in `text` as a whole identifier.
pub(crate) fn mentions(text: &str, word: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(i, _)| {
        !text[..i].chars().next_back().is_some_and(ident)
            && !text[i + word.len()..].chars().next().is_some_and(ident)
    })
}

/// The `from .<sibling> import …` lines a unit needs: for every type of
/// another unit that one of the unit's types refers to, the names
/// (`names_of`) the unit's code mentions.
pub(crate) fn sibling_imports(
    layout: &Layout,
    ir: &Ir,
    unit: &Unit,
    body: &str,
    names_of: &dyn Fn(&TypeId) -> Vec<String>,
) -> Vec<String> {
    let mut by_module: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for id in &unit.ids {
        let Some(def) = ir.types.get(id) else {
            continue;
        };
        for edge in edges_of_type(&def.kind) {
            let Some(stem) = layout.stem_of(&edge.target) else {
                continue;
            };
            if stem == unit.stem {
                continue;
            }
            for name in names_of(&edge.target) {
                if mentions(body, &name) {
                    by_module.entry(stem).or_default().insert(name);
                }
            }
        }
    }
    by_module
        .into_iter()
        .map(|(stem, names)| {
            let names: Vec<String> = names.into_iter().collect();
            format!("from .{stem} import {}", names.join(", "))
        })
        .collect()
}

#[derive(Serialize)]
struct IndexEntry {
    name: String,
    module: String,
}

#[derive(Serialize)]
pub(crate) struct IndexView {
    pragmas: Vec<String>,
    doc: Vec<String>,
    entries: Vec<IndexEntry>,
}

/// The view of the lazy index: `defined` is, per unit, the public names its
/// module defines.
pub(crate) fn index_view(
    doc: Vec<String>,
    defined: &[(String, Vec<String>)],
    deprecated: bool,
) -> IndexView {
    let pragmas = if deprecated {
        vec![
            "# The index imports deprecated schemas for type checkers, which is not a reason to warn."
                .to_owned(),
            "# pyright: reportDeprecated=false".to_owned(),
        ]
    } else {
        Vec::new()
    };
    let mut entries: Vec<IndexEntry> = defined
        .iter()
        .flat_map(|(stem, names)| {
            names.iter().map(|n| IndexEntry {
                name: n.clone(),
                module: stem.clone(),
            })
        })
        .collect();
    entries.sort_by(|a, b| all_order(&a.name, &b.name));
    IndexView {
        pragmas,
        doc,
        entries,
    }
}

/// The order ruff's `RUF022` wants in `__all__`: SCREAMING_CASE, then
/// CamelCase, then the rest; digit runs compare as numbers.
fn all_order(a: &str, b: &str) -> Ordering {
    let class = |s: &str| {
        let screaming = s.len() > 1
            && s.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if screaming {
            0
        } else if s.chars().next().is_some_and(char::is_uppercase) {
            1
        } else {
            2
        }
    };
    class(a).cmp(&class(b)).then_with(|| natural(a, b))
}

fn digit_run(it: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut n = String::new();
    while let Some(&c) = it.peek() {
        if !c.is_ascii_digit() {
            break;
        }
        n.push(c);
        it.next();
    }
    n.trim_start_matches('0').to_owned()
}

fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, y) = (digit_run(&mut a), digit_run(&mut b));
                let o = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if o.is_ne() {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_matches_whole_identifiers() {
        assert!(mentions("x: Pet | None", "Pet"));
        assert!(!mentions("x: PetList", "Pet"));
        assert!(!mentions("x: _Pet", "Pet"));
        assert!(mentions("Pet.model_rebuild()", "Pet"));
    }

    #[test]
    fn all_order_is_screaming_then_camel_then_rest() {
        let mut v = vec!["decode_a", "Pet10", "Pet2", "API", "Pet"];
        v.sort_by(|a, b| all_order(a, b));
        assert_eq!(v, ["API", "Pet", "Pet2", "Pet10", "decode_a"]);
    }
}
