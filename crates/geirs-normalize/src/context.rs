//! Shared state of the lowering passes (1–5).

use std::collections::{HashMap, HashSet};

use geirs_core::{Diagnostics, Doc, Name, TypeDef, TypeId, TypeKind, TypeOrigin};
use geirs_openapi::{Document, Schema};
use indexmap::IndexMap;

use crate::hierarchy::Hierarchy;
use crate::hoist::Names;
use crate::report::Report;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Pending,
    InProgress,
    Done,
}

#[derive(Debug)]
pub(crate) struct Component {
    pub id: TypeId,
    pub name: Name,
    pub state: State,
}

pub(crate) struct Ctx<'d> {
    pub doc: &'d Document,
    /// `[normalize] unsigned_from_minimum`.
    pub unsigned_from_minimum: bool,
    pub diags: Diagnostics,
    pub names: Names,
    /// Types in creation order; reordered by [`Ctx::into_types`].
    pub types: IndexMap<TypeId, TypeDef>,
    /// Component schema name → its id and lowering state, in spec order.
    pub components: IndexMap<String, Component>,
    /// Pointer of a hoisted inline schema → its id (memo; never iterated).
    pub hoisted: HashMap<String, TypeId>,
    /// Non-component `$ref` targets being lowered (cycle guard).
    pub ref_stack: HashSet<String>,
    /// Parsed schemas at non-component pointers.
    pub schema_cache: HashMap<String, Option<Schema>>,
    /// Pointer → is the schema nullable (memo for `$ref` targets).
    pub nullable_cache: HashMap<String, bool>,
    pub report: Report,
    /// Component schemas left out with `x-geirs-ignore`.
    pub ignored_types: HashSet<TypeId>,
    pub hierarchy: Hierarchy,
}

impl<'d> Ctx<'d> {
    pub fn new(doc: &'d Document) -> Self {
        let mut ctx = Self {
            doc,
            unsigned_from_minimum: true,
            diags: Diagnostics::default(),
            names: Names::default(),
            types: IndexMap::new(),
            components: IndexMap::new(),
            hoisted: HashMap::new(),
            ref_stack: HashSet::new(),
            schema_cache: HashMap::new(),
            nullable_cache: HashMap::new(),
            report: Report::default(),
            ignored_types: HashSet::new(),
            hierarchy: Hierarchy::new(doc),
        };
        for (name, schema) in &doc.components.schemas {
            let (id, n) = ctx
                .names
                .reserve_component(name, &schema.pointer, &mut ctx.diags);
            ctx.components.insert(
                name.clone(),
                Component {
                    id,
                    name: n,
                    state: State::Pending,
                },
            );
        }
        ctx
    }

    /// The parsed schema at a canonical pointer.
    pub fn schema_at(&mut self, pointer: &str) -> Option<Schema> {
        if let Some(name) = Document::component_name(pointer) {
            return self.doc.components.schemas.get(&name).cloned();
        }
        if let Some(s) = self.schema_cache.get(pointer) {
            return s.clone();
        }
        let s = self.doc.schema_at(pointer, &mut self.diags);
        self.schema_cache.insert(pointer.to_owned(), s.clone());
        s
    }

    /// Adds a type under a freshly hoisted name and returns its id.
    pub fn add_hoisted(
        &mut self,
        words: &[String],
        source: &str,
        doc: Doc,
        deprecated: bool,
        origin: TypeOrigin,
        def: TypeKind,
    ) -> TypeId {
        let (id, name) = self.names.hoist(words, source, &mut self.diags);
        self.insert_type(id, name, source, doc, deprecated, origin, def)
    }

    /// Adds a union variant payload type. On a name collision it prefers a
    /// `Variant` suffix over a number (`TrackerMessageShipmentScanVariant`).
    pub fn add_variant_payload(
        &mut self,
        words: &[String],
        source: &str,
        doc: Doc,
        deprecated: bool,
        origin: TypeOrigin,
        def: TypeKind,
    ) -> TypeId {
        let (id, name) =
            self.names
                .hoist_preferring(words, Some("variant"), source, &mut self.diags);
        self.insert_type(id, name, source, doc, deprecated, origin, def)
    }

    /// The copy of the component at `source` without the union's tag
    /// property: named after the component, `<Component>Payload` while the
    /// component holds that name.
    pub fn add_stripped_payload(
        &mut self,
        words: &[String],
        source: &str,
        doc: Doc,
        def: TypeKind,
    ) -> TypeId {
        let (id, name) =
            self.names
                .hoist_preferring(words, Some("payload"), source, &mut self.diags);
        self.insert_type(id, name, source, doc, false, TypeOrigin::Derived, def)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_type(
        &mut self,
        id: TypeId,
        name: Name,
        source: &str,
        doc: Doc,
        deprecated: bool,
        origin: TypeOrigin,
        def: TypeKind,
    ) -> TypeId {
        self.types.insert(
            id.clone(),
            TypeDef {
                name,
                doc,
                deprecated,
                origin,
                source: source.to_owned(),
                recursive_via: Vec::new(),
                usage: Default::default(),
                constraints: Default::default(),
                kind: def,
            },
        );
        id
    }

    /// The definition of a type, lowering its component first if needed.
    /// Returns `None` while the type is still being built (recursion).
    pub fn kind_of(&mut self, id: &TypeId) -> Option<TypeKind> {
        // Component ids are the component names.
        if self.components.contains_key(id.as_str()) {
            crate::lower::ensure_component(self, id.as_str());
        }
        self.types.get(id).map(|d| d.kind.clone())
    }

    /// Component id for a component name.
    pub fn component_id(&self, name: &str) -> Option<TypeId> {
        self.components.get(name).map(|c| c.id.clone())
    }

    /// Final type order: components in spec order, then everything else in
    /// creation order.
    pub fn into_types(self) -> (IndexMap<TypeId, TypeDef>, Diagnostics, Report) {
        let mut types = self.types;
        let mut out = IndexMap::with_capacity(types.len());
        for c in self.components.values() {
            if let Some(def) = types.shift_remove(&c.id) {
                out.insert(c.id.clone(), def);
            }
        }
        out.extend(types);
        (out, self.diags, self.report)
    }
}
