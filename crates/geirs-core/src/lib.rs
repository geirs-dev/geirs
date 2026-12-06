//! The intermediate representation (IR) between OpenAPI and the plugins.
//!
//! The IR is a language-neutral, fully resolved description of an API:
//! every `$ref` is resolved, every type is named, nullability is folded into
//! explicit flags, unions are classified into tag styles, and everything is
//! deterministic. Plugins never see raw OpenAPI.
//!
//! The human-oriented reference is `docs/ir.md`. The rules that are part of
//! the contract are repeated on each type below, marked **Invariant**: the
//! normalizer guarantees them and plugins may rely on them.
//!
//! Serialization: every type derives `Serialize`, `Deserialize` and
//! `JsonSchema`. [`ir_json_schema`] returns the schema `geirs ir schema`
//! prints. Maps are [`IndexMap`]s in spec order; nothing iterates a
//! `HashMap` into output.

#![forbid(unsafe_code)]

pub mod diag;
mod features;
mod info;
mod keys;
pub mod name;
mod operations;
mod param_shape;
mod security;
mod types;
mod visit;

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use diag::{Diagnostic, Diagnostics, Severity};
pub use features::{Feature, FeatureSet, FeatureUse};
pub use info::*;
pub use keys::{
    KnownKeys, ObjectShape, ShapeKeys, WireKeys, needed_keys, object_shapes, object_shapes_in,
    object_shapes_with, struct_behind, variant_shapes,
};
pub use name::Name;
pub use operations::*;
pub use param_shape::{ParamShape, param_shape, param_shape_and_hops};
pub use security::*;
pub use types::*;
pub use visit::{
    contains_binary, edges_of_type, ids_of_operation, is_json_shaped, type_refs_of_operation,
    type_refs_of_type, walk_type_ref,
};

/// Version of the IR's serialized shape. Any change to that shape bumps it,
/// and every plugin is updated in the same change. 2: streaming responses
/// ([`ResponseKind::EventStream`], [`ResponseKind::JsonLines`]). 3: tuples
/// ([`TypeKind::Tuple`], [`Slot::TupleItem`]). 4: fixed tag fields
/// ([`Field::fixed`]). 5: response headers carry `nullable`, `constraints`
/// and `source` ([`ResponseHeader`]), the stored `features` field is gone
/// ([`Ir::features`] computes them), and each idea has one name.
pub const IR_VERSION: u32 = 6;

/// A JSON pointer into the source document, in URI-fragment form
/// (`#/components/schemas/Foo/properties/bar`). Segments are escaped with
/// `~0`/`~1` but not percent-encoded.
pub type Pointer = String;

/// The root of the IR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ir {
    /// Always [`IR_VERSION`].
    pub ir_version: u32,
    pub info: ApiInfo,
    /// Every type, keyed by [`TypeId`]. Order: component schemas in spec
    /// order, then hoisted and derived types in creation order (which follows
    /// spec order).
    ///
    /// **Invariant:** every [`TypeRef::Named`] anywhere in the IR points to a
    /// key of this map, and type names ([`TypeDef::name`]) are unique by
    /// [`Name::key`].
    pub types: IndexMap<TypeId, TypeDef>,
    /// Operations in spec order (paths in spec order, then methods in spec
    /// order inside each path item).
    pub operations: Vec<Operation>,
    /// Component schemas present in `types` that no operation reaches,
    /// directly or transitively, in spec order. These are the
    /// WebSocket/event/shared wire types a spec registers without using them
    /// in an operation. Plugins must emit them like any other type.
    /// `[filter] standalone` decides which of them the normalizer keeps.
    pub unreached_components: Vec<TypeId>,
    /// Security schemes declared in `components.securitySchemes`, in spec
    /// order.
    pub security_schemes: Vec<SecurityScheme>,
}

impl Ir {
    pub fn type_def(&self, id: &TypeId) -> Option<&TypeDef> {
        self.types.get(id)
    }

    /// The features this IR uses, computed from its current content. The
    /// capability check compares them with what the chosen plugins support.
    /// The IR stores no copy, so the set is never stale after an edit.
    pub fn features(&self) -> FeatureSet {
        FeatureSet::compute(self)
    }
}

/// Reads an optional JSON value whose key is present as `Some`, even when
/// the value is `null`. An absent key stays `None` (`#[serde(default)]`).
/// Without it, `"default": null` would read back as "no default".
fn present_value<'de, D>(d: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    serde_json::Value::deserialize(d).map(Some)
}

/// The JSON Schema of the IR (what `geirs ir schema` prints).
pub fn ir_json_schema() -> schemars::Schema {
    schemars::schema_for!(Ir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_ref_json_shape() {
        let t = TypeRef::array(TypeRef::nullable(TypeRef::Primitive(Primitive::String {
            format: Some(StringFormat::DateTime),
        })));
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"array","items":{"kind":"nullable","inner":{"kind":"primitive","type":"string","format":"date-time"}}}"#
        );
        let back: TypeRef = serde_json::from_str(&json).unwrap();
        assert_eq!(back, t);
    }

    #[test]
    fn unknown_format_round_trips() {
        let f = StringFormat::parse("ulid");
        assert_eq!(serde_json::to_string(&f).unwrap(), "\"ulid\"");
    }

    #[test]
    fn schema_generates() {
        let schema = serde_json::to_value(ir_json_schema()).unwrap();
        assert!(schema.get("$defs").is_some());
    }

    #[test]
    fn every_code_has_a_valid_prefix() {
        for c in diag::CODES {
            assert!(
                c.code.starts_with("E-") || c.code.starts_with("W-") || c.code.starts_with("I-"),
                "{}",
                c.code
            );
        }
        let mut seen = std::collections::BTreeSet::new();
        for c in diag::CODES {
            assert!(seen.insert(c.code), "duplicate code {}", c.code);
        }
    }
}
