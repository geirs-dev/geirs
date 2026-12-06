//! The union hierarchy: which components extend which, which unions a
//! component belongs to, the tag value each gives it, and the tag-free copy
//! of a component that its unions share.
//!
//! [`Hierarchy`] reads the document and what lowering records; it never
//! touches the lowered types, so it can be tested without lowering.

use std::collections::{BTreeSet, HashMap, HashSet};

use geirs_core::diag::codes;
use geirs_core::{Diagnostics, Ir, TagStyle, TaggedUnionDef, TypeId, TypeKind, VariantPayload};
use geirs_openapi::{Discriminator, Document, pointer};
use indexmap::IndexMap;

use crate::allof::{self, SubtypeEdge};

/// One internally tagged union giving `component` the `values` of `tag`.
#[derive(Debug, Clone)]
struct TagUse {
    component: String,
    tag: String,
    values: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Hierarchy {
    /// Component → the components it extends with `allOf`.
    parents: IndexMap<String, Vec<SubtypeEdge>>,
    /// Polymorphic bases (`discriminator` without `oneOf`/`anyOf`).
    bases: HashSet<String>,
    /// Component names in `components/schemas` order.
    order: Vec<String>,
    uses: Vec<TagUse>,
    /// `(component pointer, tag property)` → the copy of that component
    /// without the tag, shared by every union that uses it as a variant.
    stripped: HashMap<(String, String), TypeId>,
}

impl Hierarchy {
    pub fn new(doc: &Document) -> Self {
        Self {
            parents: allof::subtype_edges(doc),
            bases: doc
                .components
                .schemas
                .iter()
                .filter(|(_, s)| allof::is_polymorphic_base(s))
                .map(|(n, _)| n.clone())
                .collect(),
            order: doc.components.schemas.keys().cloned().collect(),
            uses: Vec::new(),
            stripped: HashMap::new(),
        }
    }

    /// The `allOf` edges from `child` to the components it extends.
    pub fn parents_of(&self, child: &str) -> &[SubtypeEdge] {
        self.parents.get(child).map_or(&[], Vec::as_slice)
    }

    /// Is the component a polymorphic base (`discriminator` without
    /// `oneOf`/`anyOf`)?
    pub fn is_base(&self, name: &str) -> bool {
        self.bases.contains(name)
    }

    /// Does the component at `pointer` extend a polymorphic base directly?
    pub fn extends_base(&self, pointer: &str) -> bool {
        let Some(name) = Document::component_name(pointer) else {
            return false;
        };
        self.parents_of(&name)
            .iter()
            .any(|e| e.parent != name && self.is_base(&e.parent))
    }

    /// The edge by which `child` joins the union of `base`: the first that
    /// names `base` or one of `members`.
    pub fn edge_into(&self, child: &str, base: &str, members: &[String]) -> Option<&SubtypeEdge> {
        self.parents_of(child)
            .iter()
            .find(|e| e.parent == base || members.contains(&e.parent))
    }

    /// The first edge from `name` to another polymorphic base.
    pub fn edge_to_base(&self, name: &str) -> Option<&SubtypeEdge> {
        self.parents_of(name)
            .iter()
            .find(|e| e.parent != name && self.is_base(&e.parent))
    }

    /// Every component that extends `base`, directly or not, once each, in
    /// `components/schemas` order. `base` itself is never included.
    pub fn descendants(&self, base: &str) -> Vec<String> {
        let mut found: HashSet<&str> = HashSet::new();
        let mut queue = vec![base];
        while let Some(parent) = queue.pop() {
            for (child, edges) in &self.parents {
                if child != base
                    && edges.iter().any(|e| e.parent == parent)
                    && found.insert(child.as_str())
                {
                    queue.push(child.as_str());
                }
            }
        }
        self.order
            .iter()
            .filter(|c| found.contains(c.as_str()))
            .cloned()
            .collect()
    }

    /// The polymorphic bases `name` extends, directly or not, nearest
    /// first (breadth first, parents in `allOf` order).
    pub fn polymorphic_ancestors(&self, name: &str) -> Vec<String> {
        let mut seen: Vec<String> = vec![name.to_owned()];
        let mut out = Vec::new();
        let mut level = vec![name.to_owned()];
        while !level.is_empty() {
            let mut next = Vec::new();
            for child in &level {
                for e in self.parents_of(child) {
                    if seen.contains(&e.parent) {
                        continue;
                    }
                    seen.push(e.parent.clone());
                    if self.is_base(&e.parent) {
                        out.push(e.parent.clone());
                    }
                    next.push(e.parent.clone());
                }
            }
            level = next;
        }
        out
    }

    /// The tag mapping of the union of `base`: its `own` mapping first,
    /// then the entries of every other polymorphic base of the hierarchy
    /// that uses the same tag property, for `members` (component names)
    /// the mapping does not name yet. A value or target already present is
    /// not added again.
    pub fn effective_mapping(
        &self,
        doc: &Document,
        base: &str,
        own: &Discriminator,
        members: &[String],
    ) -> Vec<(String, Option<String>)> {
        let member_targets: Vec<String> = members
            .iter()
            .map(|c| pointer::child("#/components/schemas", c))
            .collect();
        let mut mapping: Vec<(String, Option<String>)> = own
            .mapping
            .iter()
            .map(|(value, target)| (value.clone(), mapping_target(target)))
            .collect();
        let others = self.polymorphic_ancestors(base).into_iter().chain(
            self.descendants(base)
                .into_iter()
                .filter(|c| self.is_base(c)),
        );
        for other in others {
            let Some(od) = doc
                .components
                .schemas
                .get(&other)
                .and_then(|s| s.discriminator.as_ref())
            else {
                continue;
            };
            if od.property_name != own.property_name {
                continue;
            }
            for (value, target) in &od.mapping {
                let Some(t) = mapping_target(target) else {
                    continue;
                };
                if member_targets.contains(&t)
                    && !mapping.iter().any(|(_, m)| m.as_ref() == Some(&t))
                    && !mapping.iter().any(|(v, _)| v == value)
                {
                    mapping.push((value.clone(), Some(t)));
                }
            }
        }
        mapping
    }

    /// Records that an internally tagged union gives `component` the
    /// `values` of `tag`. A use without a value, or with an empty one, says
    /// nothing about the component and is not recorded.
    pub fn record_use(&mut self, component: &str, tag: &str, values: &[String]) {
        if values.is_empty() || values.iter().any(String::is_empty) {
            return;
        }
        self.uses.push(TagUse {
            component: component.to_owned(),
            tag: tag.to_owned(),
            values: values.to_vec(),
        });
    }

    /// `(component, tag, value)` for every component and tag whose unions
    /// all give it the same single value, in first-use order. Consumes the
    /// recorded uses (ADR `normalize-fixed-tag-fields`).
    pub fn agreed_tags(&mut self) -> Vec<(String, String, String)> {
        let mut agreed: IndexMap<(String, String), Option<String>> = IndexMap::new();
        for u in std::mem::take(&mut self.uses) {
            let value = match u.values.as_slice() {
                [v] => Some(v.clone()),
                _ => None,
            };
            agreed
                .entry((u.component, u.tag))
                .and_modify(|cur| {
                    if *cur != value {
                        *cur = None;
                    }
                })
                .or_insert(value);
        }
        agreed
            .into_iter()
            .filter_map(|((c, t), v)| Some((c, t, v?)))
            .collect()
    }

    /// The tag-free copy of the schema at `ptr` made for `tag`, if any.
    pub fn shared_copy(&self, ptr: &str, tag: &str) -> Option<&TypeId> {
        self.stripped.get(&(ptr.to_owned(), tag.to_owned()))
    }

    pub fn remember_copy(&mut self, ptr: &str, tag: &str, id: TypeId) {
        self.stripped.insert((ptr.to_owned(), tag.to_owned()), id);
    }
}

/// The pointer a `mapping` target names: a `$ref` string, or a bare
/// component name. `None` for a relative file reference.
pub(crate) fn mapping_target(target: &str) -> Option<String> {
    if target.starts_with('#') {
        pointer::parse_ref(target).ok()
    } else if target.contains('/') || target.contains('.') {
        None
    } else {
        Some(pointer::child("#/components/schemas", target))
    }
}

/// Reports a nested union whose tag an enclosing union already reads
/// (`E-UNION-NESTED-INVALID`). Nested internal unions share one wire object,
/// so each tag on the way down must be new; otherwise a decoder reads the
/// outer value again. Each `(enclosing union, nested union)` pair is
/// reported once.
pub(crate) fn check_nested_tags(ir: &Ir, diags: &mut Diagnostics) {
    let mut walk = NestedWalk {
        ir,
        seen: HashSet::new(),
        reported: HashSet::new(),
        found: Vec::new(),
    };
    for id in ir.types.keys() {
        if internal_tag(ir, id).is_some() {
            walk.visit(id, &mut Vec::new());
        }
    }
    for clash in walk.found {
        let path: Vec<String> = clash.path.iter().map(|t| format!("`{t}`")).collect();
        diags.emit_hint(
            codes::E_UNION_NESTED_INVALID,
            &ir.types[clash.parent].source,
            format!(
                "the nested union `{}` uses the tag `{}`, which an enclosing union already reads ({}), so a decoder would read the outer tag again",
                clash.nested,
                clash.tag,
                path.join(" -> ")
            ),
            "give each nested union a tag of its own, or move the inner union into an object property",
        );
    }
}

/// The tag of an internally tagged union.
fn internal_tag<'a>(ir: &'a Ir, id: &TypeId) -> Option<&'a str> {
    match ir.types.get(id).map(|d| &d.kind) {
        Some(TypeKind::TaggedUnion(TaggedUnionDef {
            style: TagStyle::Internal { tag },
            ..
        })) => Some(tag),
        _ => None,
    }
}

struct Clash<'a> {
    parent: &'a TypeId,
    nested: &'a TypeId,
    tag: &'a str,
    path: Vec<&'a TypeId>,
}

struct NestedWalk<'a> {
    ir: &'a Ir,
    /// `(union, tags of the unions around it)` already walked.
    seen: HashSet<(&'a TypeId, BTreeSet<&'a str>)>,
    /// `(enclosing union, nested union)` pairs already reported.
    reported: HashSet<(&'a TypeId, &'a TypeId)>,
    found: Vec<Clash<'a>>,
}

impl<'a> NestedWalk<'a> {
    /// Walks the nested unions of `id`; `path` holds the unions around it,
    /// outermost first.
    fn visit(&mut self, id: &'a TypeId, path: &mut Vec<&'a TypeId>) {
        let Some(tag) = internal_tag(self.ir, id) else {
            return;
        };
        let around: BTreeSet<&str> = path
            .iter()
            .filter_map(|p| internal_tag(self.ir, p))
            .collect();
        if around.contains(tag) {
            if let Some(&parent) = path.last()
                && self.reported.insert((parent, id))
            {
                let mut full = path.clone();
                full.push(id);
                self.found.push(Clash {
                    parent,
                    nested: id,
                    tag,
                    path: full,
                });
            }
            return;
        }
        if !self.seen.insert((id, around)) {
            return;
        }
        let Some(TypeKind::TaggedUnion(u)) = self.ir.types.get(id).map(|d| &d.kind) else {
            return;
        };
        path.push(id);
        for v in &u.variants {
            if let VariantPayload::Union { id: nested } = &v.payload {
                self.visit(nested, path);
            }
        }
        path.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{run, schemas};

    fn doc(body: &str) -> Document {
        let loaded = geirs_openapi::load_bytes(schemas(body).as_bytes(), None);
        loaded
            .document
            .unwrap_or_else(|| panic!("{:?}", loaded.diagnostics))
    }

    fn values(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    /// `Pet` extends `Animal` (same tag) and `Tagged` (another tag).
    const PETS: &str = "    Animal:
      type: object
      properties: {kind: {type: string}}
      discriminator:
        propertyName: kind
        mapping: {a-cat: Cat, dog: Dog, cat: Fish}
    Tagged:
      type: object
      properties: {t: {type: string}}
      discriminator:
        propertyName: t
        mapping: {fish: Fish}
    Pet:
      allOf: [{$ref: '#/components/schemas/Animal'}, {$ref: '#/components/schemas/Tagged'}]
      discriminator:
        propertyName: kind
        mapping: {cat: Cat}
    Cat: {allOf: [{$ref: '#/components/schemas/Pet'}]}
    Dog: {allOf: [{$ref: '#/components/schemas/Pet'}]}
    Fish: {allOf: [{$ref: '#/components/schemas/Pet'}]}
";

    #[test]
    fn walks_follow_the_subtype_edges() {
        let d = doc(PETS);
        let h = Hierarchy::new(&d);
        assert_eq!(h.descendants("Pet"), ["Cat", "Dog", "Fish"]);
        assert_eq!(h.descendants("Animal"), ["Pet", "Cat", "Dog", "Fish"]);
        assert_eq!(h.polymorphic_ancestors("Cat"), ["Pet", "Animal", "Tagged"]);
        assert!(h.is_base("Pet") && !h.is_base("Cat"));
        assert!(h.extends_base("#/components/schemas/Cat"));
        assert!(!h.extends_base("#/components/schemas/Animal"));
    }

    #[test]
    fn the_own_mapping_wins_and_a_base_with_the_same_tag_fills_the_gaps() {
        let d = doc(PETS);
        let h = Hierarchy::new(&d);
        let own = d.components.schemas["Pet"].discriminator.clone().unwrap();
        let mapping = h.effective_mapping(&d, "Pet", &own, &values(&["Cat", "Dog", "Fish"]));
        // `a-cat` names a target already mapped, `cat: Fish` a value already
        // used, and `Tagged` uses another property: none of them is added.
        assert_eq!(
            mapping,
            [
                (
                    "cat".to_owned(),
                    Some("#/components/schemas/Cat".to_owned())
                ),
                (
                    "dog".to_owned(),
                    Some("#/components/schemas/Dog".to_owned())
                ),
            ]
        );
    }

    #[test]
    fn a_base_maps_only_the_members_of_the_union() {
        let d = doc(PETS);
        let h = Hierarchy::new(&d);
        let own = d.components.schemas["Pet"].discriminator.clone().unwrap();
        let mapping = h.effective_mapping(&d, "Pet", &own, &values(&["Cat"]));
        assert_eq!(mapping.len(), 1);
    }

    #[test]
    fn unions_agree_on_one_value() {
        let mut h = Hierarchy::default();
        h.record_use("One", "t", &values(&["a"]));
        h.record_use("Same", "t", &values(&["a"]));
        h.record_use("Same", "t", &values(&["a"]));
        h.record_use("Differ", "t", &values(&["a"]));
        h.record_use("Differ", "t", &values(&["b"]));
        h.record_use("Several", "t", &values(&["a", "b"]));
        h.record_use("Empty", "t", &values(&[""]));
        h.record_use("Other", "u", &values(&["c"]));
        assert_eq!(
            h.agreed_tags(),
            [
                ("One".to_owned(), "t".to_owned(), "a".to_owned()),
                ("Same".to_owned(), "t".to_owned(), "a".to_owned()),
                ("Other".to_owned(), "u".to_owned(), "c".to_owned()),
            ]
        );
        assert!(h.agreed_tags().is_empty(), "the uses are consumed");
    }

    #[test]
    fn a_copy_is_shared_per_pointer_and_tag() {
        let mut h = Hierarchy::default();
        assert!(h.shared_copy("#/p", "t").is_none());
        h.remember_copy("#/p", "t", TypeId::new("PPayload"));
        assert_eq!(
            h.shared_copy("#/p", "t").map(TypeId::as_str),
            Some("PPayload")
        );
        assert!(h.shared_copy("#/p", "u").is_none());
    }
    /// A union with tag `tag`: two leaf variants, then one variant per
    /// `nested` union that adds only the tag.
    fn nesting(name: &str, tag: &str, nested: &[&str]) -> String {
        let mut out = format!(
            "    {name}:\n      oneOf:\n        - {{type: object, required: [{tag}, p], properties: {{{tag}: {{const: leaf}}, p: {{type: integer}}}}}}\n        - {{type: object, required: [{tag}, q], properties: {{{tag}: {{const: other}}, q: {{type: integer}}}}}}\n"
        );
        for n in nested {
            out.push_str(&format!(
                "        - allOf: [{{$ref: '#/components/schemas/{n}'}}, {{type: object, required: [{tag}], properties: {{{tag}: {{const: to-{n}}}}}}}]\n"
            ));
        }
        out
    }

    /// `(reported at, message)` of every nested-tag clash.
    fn clashes(spec: &str) -> Vec<(String, String)> {
        let out = run(&schemas(spec));
        out.diagnostics
            .iter()
            .filter(|d| d.code == "E-UNION-NESTED-INVALID")
            .map(|d| (d.location.clone().unwrap_or_default(), d.message.clone()))
            .collect()
    }

    fn at(name: &str) -> String {
        format!("#/components/schemas/{name}")
    }

    #[test]
    fn nested_unions_with_new_tags_are_valid() {
        let spec = [
            nesting("A", "x", &["B"]),
            nesting("B", "y", &["C"]),
            nesting("C", "z", &[]),
        ]
        .concat();
        assert!(clashes(&spec).is_empty());
    }

    #[test]
    fn a_union_nested_in_itself_reuses_its_tag() {
        let found = clashes(&nesting("A", "x", &["A"]));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, at("A"));
        assert!(found[0].1.contains("`A` -> `A`"), "{found:?}");
    }

    #[test]
    fn unions_that_nest_each_other_read_a_tag_twice() {
        let found = clashes(&[nesting("A", "x", &["B"]), nesting("B", "y", &["A"])].concat());
        assert_eq!(
            found.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
            [at("B"), at("A")],
            "{found:?}"
        );
        assert!(found[0].1.contains("`A` -> `B` -> `A`"), "{found:?}");
    }

    #[test]
    fn a_ring_of_three_reads_a_tag_twice() {
        let spec = [
            nesting("A", "x", &["B"]),
            nesting("B", "y", &["C"]),
            nesting("C", "z", &["A"]),
        ]
        .concat();
        let found = clashes(&spec);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].1.contains("`A` -> `B` -> `C` -> `A`"), "{found:?}");
    }

    #[test]
    fn a_clash_two_levels_down_is_found() {
        let spec = [
            nesting("A", "x", &["B"]),
            nesting("B", "y", &["C"]),
            nesting("C", "x", &[]),
        ]
        .concat();
        let found = clashes(&spec);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, at("B"));
        assert!(found[0].1.contains("`A` -> `B` -> `C`"), "{found:?}");
    }

    #[test]
    fn only_the_path_that_reuses_the_tag_clashes() {
        // `C` is fine under `D` (tag `w`) and clashes under `A` -> `B`.
        let spec = [
            nesting("A", "x", &["B"]),
            nesting("B", "y", &["C"]),
            nesting("C", "x", &[]),
            nesting("D", "w", &["C"]),
        ]
        .concat();
        let found = clashes(&spec);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, at("B"));
    }
}
