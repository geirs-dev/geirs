//! The model files of a Rust target: the units of the shared split plan
//! ([`geirs_plugin::layout::partition`]), each one module
//! `src/models/<stem>.rs` named after its root type and re-exported from
//! `src/models.rs`.

use std::collections::BTreeSet;

use geirs_core::{Ir, Name, TypeId};
use geirs_plugin::layout::partition;
use geirs_plugin::{EmitCtx, Naming};

use crate::naming::unraw;

/// One model file.
#[derive(Debug, Clone)]
pub struct ModelUnit {
    /// The file name without `.rs`; unique case-insensitively.
    pub stem: String,
    /// The module name as written in `mod <ident>;` (`r#type` for a
    /// keyword).
    pub ident: String,
    /// The unit's types, in IR order.
    pub types: Vec<TypeId>,
}

/// The units of the emitted types (type overrides are not emitted).
///
/// A unit's stem is the module name of its root type. Stems are made unique
/// ignoring case with a numeric suffix (`_2`, `_3`, ...); `mod` becomes
/// `mod_` so `models/mod.rs` is never written.
pub fn units(cx: &EmitCtx) -> Vec<ModelUnit> {
    let ids: Vec<TypeId> = cx
        .ir
        .types
        .keys()
        .filter(|id| cx.type_override(id).is_none())
        .cloned()
        .collect();
    units_of(cx.ir, &ids, cx.naming())
}

fn units_of(ir: &Ir, ids: &[TypeId], naming: &dyn Naming) -> Vec<ModelUnit> {
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for unit in partition(ir, ids) {
        let module = match ir.types.get(&unit.root) {
            Some(def) => naming.module_name(&def.name),
            None => naming.module_name(&Name::new(unit.root.as_str())),
        };
        let mut stem = unraw(&module).to_owned();
        let mut ident = module.clone();
        if stem == "mod" {
            stem.push('_');
            ident.clone_from(&stem);
        }
        let base = stem.clone();
        let mut n = 2;
        while !taken.insert(stem.to_lowercase()) {
            stem = format!("{base}_{n}");
            ident.clone_from(&stem);
            n += 1;
        }
        out.push(ModelUnit {
            stem,
            ident,
            types: unit.types,
        });
    }
    out
}
