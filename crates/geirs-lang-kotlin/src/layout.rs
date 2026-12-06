//! The model files of a Kotlin target: the units of the shared split plan
//! ([`geirs_plugin::layout::partition`]), each one file
//! `<package dir>/<stem>.kt` named after its root type.

use std::collections::BTreeSet;

use geirs_core::{Ir, TypeId};
use geirs_plugin::layout::partition;
use geirs_plugin::{EmitCtx, Naming};

use crate::naming::unescape;

/// Basenames (lower case) of the other files of the package directory.
const RESERVED: &[&str] = &["modelruntime", "client", "transportruntime", "conformance"];

/// One model file: its stem and the types it declares, in IR order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub stem: String,
    pub types: Vec<TypeId>,
}

/// Lays out `ids` (the emitted types). A stem is the Kotlin name of the
/// unit's root type; it is made unique, ignoring case and the reserved
/// basenames, by appending the first free number from 2 on, in unit order.
pub fn layout_of(ir: &Ir, ids: &[TypeId], naming: &dyn Naming) -> Vec<Unit> {
    let mut taken: BTreeSet<String> = RESERVED.iter().map(|s| (*s).to_owned()).collect();
    partition(ir, ids)
        .into_iter()
        .map(|unit| {
            let name = match ir.types.get(&unit.root) {
                Some(def) => naming.type_name(&def.name),
                None => naming.type_name(&geirs_core::Name::new(unit.root.as_str())),
            };
            let stem = unique_stem(unescape(&name), &taken);
            taken.insert(stem.to_lowercase());
            Unit {
                stem,
                types: unit.types,
            }
        })
        .collect()
}

/// A stem no earlier unit took, compared case-insensitively (for
/// case-folding file systems): `base`, else `base` + a number.
fn unique_stem(base: &str, taken: &BTreeSet<String>) -> String {
    geirs_plugin::Dedupe::Number.first_free(base, |c| taken.contains(&c.to_lowercase()))
}

/// The emitted types (no type overrides) and their layout.
pub fn layout(cx: &EmitCtx) -> Vec<Unit> {
    let ids: Vec<TypeId> = cx
        .ir
        .types
        .keys()
        .filter(|id| cx.type_override(id).is_none())
        .cloned()
        .collect();
    layout_of(cx.ir, &ids, cx.naming())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_are_unique_ignoring_case_and_reserved() {
        let mut taken: BTreeSet<String> = RESERVED.iter().map(|s| (*s).to_owned()).collect();
        let mut out = Vec::new();
        for base in [
            "Client",
            "Pet",
            "PET",
            "Pet",
            "Pet2",
            "ModelRuntime",
            "TransportRuntime",
        ] {
            let s = unique_stem(base, &taken);
            taken.insert(s.to_lowercase());
            out.push(s);
        }
        assert_eq!(
            out,
            [
                "Client2",
                "Pet",
                "PET2",
                "Pet3",
                "Pet22",
                "ModelRuntime2",
                "TransportRuntime2"
            ]
        );
    }
}
