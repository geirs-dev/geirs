//! The Python literal of a variant's object shapes, for `_model_runtime` best fit.

use geirs_core::{KnownKeys, ObjectShape};

/// The container of the shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Container {
    /// `((required, known),)`: pydantic hashes the members of a union, so a
    /// member only holds hashable values.
    Tuple,
    /// `[(required, known)]`.
    List,
}

/// `shapes` as `(frozenset(required), frozenset(known) | None)` pairs;
/// `lit` spells a string literal.
pub(crate) fn shapes_literal(
    shapes: &[ObjectShape],
    container: Container,
    lit: &dyn Fn(&str) -> String,
) -> String {
    let set = |names: Vec<&String>| {
        if names.is_empty() {
            return "frozenset()".to_owned();
        }
        let names: Vec<_> = names.into_iter().map(|n| lit(n)).collect();
        format!("frozenset({{{}}})", names.join(", "))
    };
    let shapes = shapes.iter().map(|shape| {
        let known = match &shape.known {
            KnownKeys::All => "None".to_owned(),
            KnownKeys::Only(names) => set(names.iter().collect()),
        };
        format!("({}, {known})", set(shape.required.iter().collect()))
    });
    match container {
        Container::Tuple => format!(
            "({})",
            shapes
                .map(|s| format!("{s},"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        Container::List => format!("[{}]", shapes.collect::<Vec<_>>().join(", ")),
    }
}
