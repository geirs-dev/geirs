//! Deprecation attributes shared by every Rust backend (models and
//! transports), so models and client methods follow one rule:
//!
//! - an item the spec marks `deprecated` gets `#[deprecated]`: a type, a
//!   field, and an **operation kept** with `[filter] deprecated_operations =
//!   "keep"` (its client method). Users calling it get a compiler warning.
//!   By default deprecated operations are not generated at all, so calls to
//!   them fail to compile;
//! - generated code that *uses* a deprecated item gets
//!   `#[allow(deprecated)]` on the enclosing item or impl, so the generated
//!   crate itself compiles warning-free. This is the only `allow` permitted
//!   in generated code (`docs/writing-a-plugin.md` §6.2).

use geirs_core::{Ir, Operation, ids_of_operation};

/// `#[allow(deprecated)]`.
pub const ALLOW_DEPRECATED: &str = "#[allow(deprecated)]";

/// `#[deprecated]` when `deprecated`.
pub fn deprecated(deprecated: bool) -> Option<String> {
    deprecated.then(|| "#[deprecated]".to_owned())
}

/// The attribute on an operation's client method: `#[deprecated]` with a
/// note when the operation is deprecated (only possible when the config
/// keeps deprecated operations).
pub fn operation_deprecated(op: &Operation) -> Option<String> {
    op.deprecated.then(|| {
        "#[deprecated(note = \"this operation is deprecated in the API description\")]".to_owned()
    })
}

/// `true` when an operation's method uses a deprecated type (in a
/// parameter, body or response), so the method needs
/// [`ALLOW_DEPRECATED`]. A deprecated operation's own method does not:
/// only its callers are warned.
pub fn operation_uses_deprecated(ir: &Ir, op: &Operation) -> bool {
    ids_of_operation(op)
        .iter()
        .any(|id| ir.types.get(id).is_some_and(|d| d.deprecated))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn deprecated_operations_and_their_types() {
        let spec = r##"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /old:
    get:
      operationId: old_op
      deprecated: true
      responses: {"200": {description: ok}}
  /new:
    get:
      operationId: new_op
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema: {$ref: "#/components/schemas/Old"}
components:
  schemas:
    Old: {deprecated: true, type: object, properties: {x: {type: string}}}
"##;
        let doc = geirs_openapi::load_bytes(spec.as_bytes(), None)
            .document
            .unwrap();
        let mut options = geirs_normalize::Options::default();
        options.filter.deprecated_operations = geirs_config::DeprecatedOperations::Keep;
        let ir = geirs_normalize::normalize(&doc, &options).ir;
        let old = ir.operations.iter().find(|o| o.id == "old_op").unwrap();
        let new = ir.operations.iter().find(|o| o.id == "new_op").unwrap();
        assert_eq!(
            operation_deprecated(old).as_deref(),
            Some("#[deprecated(note = \"this operation is deprecated in the API description\")]")
        );
        assert_eq!(operation_deprecated(new), None);
        assert!(!operation_uses_deprecated(&ir, old));
        assert!(operation_uses_deprecated(&ir, new));
        assert_eq!(deprecated(true).as_deref(), Some("#[deprecated]"));
    }
}
