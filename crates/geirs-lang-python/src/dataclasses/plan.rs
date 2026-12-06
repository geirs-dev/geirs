//! What only `dataclasses` plans over the whole IR: the `decode_*` functions
//! of aliases and unions, on top of the [`crate::model_plan`] that both
//! backends share.

use std::collections::{BTreeMap, BTreeSet};

use geirs_core::{EnumRepr, Ir, Name, StructDef, TypeId, TypeKind};
use geirs_plugin::{EmitCtx, Naming};

use crate::model_plan::{Plan, SharedVariant, UnionPlan};

/// Method names of every model class: a field must not shadow them.
pub const METHODS: &[&str] = &["from_json_value", "to_json_value", "validate"];

/// How a named type is decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NamedDecoder {
    /// `Class.from_json_value`.
    Class(String),
    /// `_model_runtime.str_enum(Class)`.
    StrEnum(String),
    /// `_model_runtime.int_enum(Class)`.
    IntEnum(String),
    /// A `decode_*` function of its unit's module (aliases and unions).
    Function(String),
    /// No JSON form (a form-only type with a file): the raw value.
    Raw,
}

#[derive(Debug, Clone)]
pub(crate) struct DcPlan {
    base: Plan,
    decoders: BTreeMap<TypeId, NamedDecoder>,
}

/// `true` for a struct that travels only in form bodies and has a file: a
/// plain dataclass without JSON codec.
pub(crate) fn is_form_only(def: &geirs_core::TypeDef) -> bool {
    match &def.kind {
        TypeKind::Struct(s) => {
            def.usage.form
                && !def.usage.json
                && s.fields.iter().any(|f| geirs_core::contains_binary(&f.ty))
        }
        _ => false,
    }
}

impl DcPlan {
    pub fn new(cx: &EmitCtx) -> Self {
        Self::from_ir(cx.ir, cx.naming(), &|id| cx.type_override(id).is_some())
    }

    /// The plan for `ir`; `overridden` tells which types `[targets.types]`
    /// replaces.
    pub fn from_ir(ir: &Ir, naming: &dyn Naming, overridden: &dyn Fn(&TypeId) -> bool) -> Self {
        let base = Plan::from_ir(ir, naming, overridden, METHODS);
        let mut taken: BTreeSet<String> = BTreeSet::new();
        let mut decoders = BTreeMap::new();
        for (id, def) in &ir.types {
            let class = base.name_of(id);
            let d = match &def.kind {
                TypeKind::Struct(_) if is_form_only(def) => NamedDecoder::Raw,
                TypeKind::Struct(_) => NamedDecoder::Class(class),
                TypeKind::Enum(e) => match e.repr {
                    EnumRepr::String => NamedDecoder::StrEnum(class),
                    EnumRepr::Integer { .. } => NamedDecoder::IntEnum(class),
                },
                TypeKind::Alias(_)
                | TypeKind::Tuple(_)
                | TypeKind::TaggedUnion(_)
                | TypeKind::UntaggedUnion(_) => {
                    let base_name = format!("decode_{}", Name::new(&class).snake());
                    let mut name = base_name.clone();
                    let mut n = 2;
                    while !taken.insert(name.clone()) {
                        name = format!("{base_name}_{n}");
                        n += 1;
                    }
                    NamedDecoder::Function(name)
                }
            };
            decoders.insert(id.clone(), d);
        }
        Self { base, decoders }
    }

    pub fn name_of(&self, id: &TypeId) -> String {
        self.base.name_of(id)
    }

    pub fn union(&self, id: &TypeId) -> Option<&UnionPlan> {
        self.base.union(id)
    }

    pub fn shared_variants(&self, id: &TypeId) -> &[SharedVariant] {
        self.base.shared_variants(id)
    }

    pub fn decoder(&self, id: &TypeId) -> NamedDecoder {
        self.decoders.get(id).cloned().unwrap_or(NamedDecoder::Raw)
    }

    /// The `decode_*` function of an alias or union.
    pub fn function(&self, id: &TypeId) -> Option<String> {
        match self.decoders.get(id) {
            Some(NamedDecoder::Function(f)) => Some(f.clone()),
            _ => None,
        }
    }
}

/// The Python names of a struct's fields; a name must not shadow a method
/// of the model classes ([`METHODS`]).
pub(crate) fn field_names(naming: &dyn Naming, s: &StructDef) -> Vec<String> {
    crate::model_plan::field_names(naming, s, METHODS)
}
