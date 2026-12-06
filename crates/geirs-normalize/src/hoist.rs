//! Pass 5: hoisting and naming.
//!
//! Every type in the IR has a name. Component schemas keep theirs; inline
//! object, enum and union schemas are hoisted into [`Ir::types`] under a
//! deterministic name built from where they appear:
//!
//! | Where | Name |
//! |---|---|
//! | property `f` of type `P` | `<P><F>` |
//! | array items of property `f` | `<P><F>Item` |
//! | map values of property `f` | `<P><F>Value` |
//! | variant with tag value `v` of union `U` | `<U><V>` |
//! | request body of operation `op` | `<Op>Request` |
//! | response `s` of operation `op` | `<Op><S>Response` (`2XX` → `2xx`, `default`) |
//! | parameter `p` of operation `op` | `<Op><P>` |
//!
//! Names are unique by [`Name::key`] (words joined without a separator, so
//! `a_1_b` and `A1B`, both `A1B` once cased, collide) and ids by string.
//! A collision appends a numeric word (`2`, `3`, …) to the later name and
//! emits `I-NAME-COLLISION`. Component names are reserved before anything is
//! hoisted, so they never receive a suffix because of a hoisted type.
//!
//! [`Ir::types`]: geirs_core::Ir::types

use std::collections::{HashMap, HashSet};

use geirs_core::diag::codes;
use geirs_core::{Diagnostics, Name, TypeId};

#[derive(Debug, Default)]
pub(crate) struct Names {
    keys: HashMap<String, TypeId>,
    ids: HashSet<String>,
}

impl Names {
    /// Reserves a component schema name. The id is the component key
    /// verbatim.
    pub fn reserve_component(
        &mut self,
        component: &str,
        pointer: &str,
        diags: &mut Diagnostics,
    ) -> (TypeId, Name) {
        let id = TypeId::new(component);
        let base = Name::for_value(component);
        let name = self.unique(base, pointer, diags);
        self.keys.insert(name.key(), id.clone());
        self.ids.insert(id.0.clone());
        (id, name)
    }

    /// Reserves a name for a hoisted or derived type built from `words`.
    pub fn hoist(
        &mut self,
        words: &[String],
        pointer: &str,
        diags: &mut Diagnostics,
    ) -> (TypeId, Name) {
        self.hoist_preferring(words, None, pointer, diags)
    }

    /// Like [`Names::hoist`], but on a collision tries `words + suffix`
    /// before falling back to numbers (`TrackerMessageShipmentScanVariant`
    /// rather than `TrackerMessageShipmentScan2`).
    pub fn hoist_preferring(
        &mut self,
        words: &[String],
        suffix: Option<&str>,
        pointer: &str,
        diags: &mut Diagnostics,
    ) -> (TypeId, Name) {
        let mut words = words.to_vec();
        if words.is_empty() {
            words.push("anonymous".to_owned());
        }
        let mut base = Name::from_words(String::new(), words);
        if let Some(suffix) = suffix {
            let preferred = base.with_suffix(suffix);
            if self.taken(&base) && !self.taken(&preferred) {
                diags.emit(
                    codes::I_NAME_COLLISION,
                    pointer,
                    format!(
                        "name `{}` is already taken by `{}`; using `{}`",
                        base.pascal(),
                        self.keys[&base.key()],
                        preferred.pascal()
                    ),
                );
                base = preferred;
            }
        }
        let mut name = self.unique(base, pointer, diags);
        let mut id = name.pascal();
        // Ids are PascalCase of unique keys, so they can only clash with a
        // component spelled exactly like it; suffix until free.
        let mut n = 2;
        while self.ids.contains(&id) {
            name = name.with_suffix(&n.to_string());
            id = name.pascal();
            n += 1;
        }
        name.original = id.clone();
        self.keys.insert(name.key(), TypeId::new(id.clone()));
        self.ids.insert(id.clone());
        (TypeId::new(id), name)
    }

    fn taken(&self, name: &Name) -> bool {
        self.keys.contains_key(&name.key()) || self.ids.contains(&name.pascal())
    }

    fn unique(&self, base: Name, pointer: &str, diags: &mut Diagnostics) -> Name {
        if !self.keys.contains_key(&base.key()) {
            return base;
        }
        let mut n = 2;
        loop {
            let candidate = base.with_suffix(&n.to_string());
            if !self.keys.contains_key(&candidate.key()) {
                diags.emit(
                    codes::I_NAME_COLLISION,
                    pointer,
                    format!(
                        "name `{}` is already taken by `{}`; using `{}`",
                        base.pascal(),
                        self.keys[&base.key()],
                        candidate.pascal()
                    ),
                );
                return candidate;
            }
            n += 1;
        }
    }
}

/// Makes names unique inside one scope (fields of a struct, variants of a
/// union or enum, parameters of an operation).
#[derive(Debug, Default)]
pub(crate) struct ScopeNames {
    keys: HashSet<String>,
}

impl ScopeNames {
    pub fn unique(
        &mut self,
        base: Name,
        pointer: &str,
        what: &str,
        diags: &mut Diagnostics,
    ) -> Name {
        let mut name = base.clone();
        let mut n = 2;
        while self.keys.contains(&name.key()) {
            name = base.with_suffix(&n.to_string());
            n += 1;
        }
        if name != base {
            diags.emit(
                codes::I_NAME_COLLISION,
                pointer,
                format!(
                    "{what} name `{}` collides with another in the same scope; using `{}`",
                    base.snake(),
                    name.snake()
                ),
            );
        }
        self.keys.insert(name.key());
        name
    }
}

/// Words for a hoisted name: `parent` words followed by `extra` words.
pub(crate) fn join(parent: &[String], extra: &[String]) -> Vec<String> {
    parent.iter().chain(extra).cloned().collect()
}

/// Words of a string, never empty.
pub(crate) fn words(s: &str) -> Vec<String> {
    Name::for_value(s).words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_keep_ids_and_collisions_get_suffixes() {
        let mut names = Names::default();
        let mut d = Diagnostics::default();
        let (id, name) = names.reserve_component("FooBar", "#/a", &mut d);
        assert_eq!(id.0, "FooBar");
        assert_eq!(name.words, ["foo", "bar"]);
        let (id2, name2) = names.reserve_component("foo_bar", "#/b", &mut d);
        assert_eq!(id2.0, "foo_bar");
        assert_eq!(name2.words, ["foo", "bar", "2"]);
        assert_eq!(d.0[0].code, "I-NAME-COLLISION");
    }

    #[test]
    fn hoisted_names_are_pascal_ids() {
        let mut names = Names::default();
        let mut d = Diagnostics::default();
        names.reserve_component("BatchOpMove", "#/a", &mut d);
        let (id, name) = names.hoist(&words("batch_op_move"), "#/b", &mut d);
        assert_eq!(id.0, "BatchOpMove2");
        assert_eq!(name.original, "BatchOpMove2");
        let (id, _) = names.hoist(&join(&words("Doc"), &words("item")), "#/c", &mut d);
        assert_eq!(id.0, "DocItem");
    }

    #[test]
    fn variant_payloads_prefer_a_variant_suffix() {
        let mut names = Names::default();
        let mut d = Diagnostics::default();
        names.reserve_component("EventMove", "#/a", &mut d);
        let (id, _) = names.hoist_preferring(&words("event_move"), Some("variant"), "#/b", &mut d);
        assert_eq!(id.0, "EventMoveVariant");
        let (id, _) = names.hoist_preferring(&words("event_move"), Some("variant"), "#/c", &mut d);
        assert_eq!(id.0, "EventMove2");
        let (id, _) = names.hoist_preferring(&words("event_stop"), Some("variant"), "#/d", &mut d);
        assert_eq!(id.0, "EventStop");
    }

    #[test]
    fn scope_names() {
        let mut s = ScopeNames::default();
        let mut d = Diagnostics::default();
        assert_eq!(
            s.unique(Name::new("fooBar"), "#", "field", &mut d).words,
            ["foo", "bar"]
        );
        assert_eq!(
            s.unique(Name::new("foo_bar"), "#", "field", &mut d).words,
            ["foo", "bar", "2"]
        );
        assert_eq!(d.len(), 1);
    }

    /// Distinct word lists that are one identifier once cased (`A1B`).
    #[test]
    fn names_equal_after_casing_collide() {
        let mut names = Names::default();
        let mut d = Diagnostics::default();
        names.reserve_component("a_1_b", "#/a", &mut d);
        let (id, name) = names.reserve_component("A1B", "#/b", &mut d);
        assert_eq!(id.0, "A1B");
        assert_eq!(name.words, ["a1", "b", "2"]);
        let (id, _) = names.hoist(&words("a1_b"), "#/c", &mut d);
        assert_eq!(id.0, "A1B3");
        let mut s = ScopeNames::default();
        s.unique(Name::new("a_1_b"), "#", "field", &mut d);
        assert_eq!(
            s.unique(Name::new("a1B"), "#", "field", &mut d).words,
            ["a1", "b", "2"]
        );
        // Ordinary distinct names are not merged.
        assert_eq!(
            s.unique(Name::new("a_c"), "#", "field", &mut d).words,
            ["a", "c"]
        );
        assert_eq!(d.len(), 3);
        assert!(d.0.iter().all(|d| d.code == "I-NAME-COLLISION"));
    }
}
