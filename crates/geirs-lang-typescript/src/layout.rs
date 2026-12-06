//! The model modules of a TypeScript target: the units of the shared split
//! plan ([`geirs_plugin::layout::partition`]), each one module
//! `src/models/<stem>.ts` named after its root type.

use std::collections::BTreeMap;

use geirs_core::{Ir, TypeId};
use geirs_plugin::layout::partition;
use geirs_plugin::{EmitCtx, Naming};

/// The model modules of a target: units with their file stems.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    /// `(module stem, type ids)` per unit, in order; the file is
    /// `src/models/<stem>.ts`.
    pub units: Vec<(String, Vec<TypeId>)>,
    module_of: BTreeMap<TypeId, String>,
}

impl Layout {
    /// Lays out `ids` (the emitted types). A unit's stem is the module
    /// name of its root type.
    pub fn new(ir: &Ir, ids: &[TypeId], naming: &dyn Naming) -> Self {
        let mut units = Vec::new();
        let mut module_of = BTreeMap::new();
        for unit in partition(ir, ids) {
            let stem = match ir.types.get(&unit.root) {
                Some(def) => naming.module_name(&def.name),
                None => naming.module_name(&geirs_core::Name::new(unit.root.as_str())),
            };
            for id in &unit.types {
                module_of.insert(id.clone(), format!("models/{stem}"));
            }
            units.push((stem, unit.types));
        }
        Self { units, module_of }
    }

    /// The `src`-relative module path (`models/page`) declaring `id`.
    pub fn module_of(&self, id: &TypeId) -> Option<String> {
        self.module_of.get(id).cloned()
    }
}

/// The emitted types and their layout (also used by the transport and the
/// test runners, so every component agrees on module paths).
pub fn layout(cx: &EmitCtx) -> Layout {
    let ids: Vec<TypeId> = cx
        .ir
        .types
        .keys()
        .filter(|id| cx.type_override(id).is_none())
        .cloned()
        .collect();
    Layout::new(cx.ir, &ids, cx.naming())
}
