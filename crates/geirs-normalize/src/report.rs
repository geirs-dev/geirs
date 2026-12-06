//! A side report of normalizer decisions, for tests and `geirs lint`.

use indexmap::IndexMap;
use serde::Serialize;

/// How a `oneOf`/`anyOf` node was classified (pass 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "class", rename_all = "snake_case")]
pub enum UnionClass {
    /// `oneOf: [{type: null}, X]`: folded into a nullable `X`, no union type.
    Nullable,
    /// Internally tagged, from an explicit `discriminator`.
    InternalExplicit { tag: String },
    /// Internally tagged, tag inferred from single-value enums.
    InternalInferred { tag: String },
    /// Internally tagged where some variant is an `allOf` composition
    /// (`allOf: [$ref, {tag}]`), possibly with a nested-union payload.
    InternalAllOf { tag: String },
    /// Internally tagged, from a `discriminator` without `oneOf`/`anyOf`:
    /// the variants are the component schemas that extend the base with
    /// `allOf` (plus mapping targets).
    InternalInherited { tag: String },
    /// Externally tagged (`{"Variant": payload}`).
    External,
    /// Adjacently tagged (`{tag, content}`).
    Adjacent { tag: String, content: String },
    /// Every variant is a single string constant: emitted as an enum.
    Enum,
    /// No tag found: untagged union (with a warning).
    Untagged,
}

/// Decisions recorded while normalizing.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    /// Pointer of each `oneOf`/`anyOf` schema → its classification, in the
    /// order they were classified.
    pub unions: IndexMap<String, UnionClass>,
}
