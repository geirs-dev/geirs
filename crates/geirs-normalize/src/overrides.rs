//! Pass 7: target-neutral overrides.
//!
//! Renames change [`Name`]s only; ids (`TypeId`, operation ids, wire names)
//! never change, so references stay valid. Applied in this order (later
//! wins):
//!
//! 1. `x-geirs-name: "<new name>"` in the spec, on a component or inline
//!    schema (type), a property schema (field), an operation or a
//!    parameter. (On a `oneOf` member it names the variant; that is applied
//!    by pass 4.)
//! 2. Top-level `[names]` in `geirs.toml` (`type:`, `operation:`,
//!    `field:`, `variant:`, `param:` keys).
//!
//! Renaming a parent does not rename the types hoisted from it.
//! `x-geirs-ignore` and `x-geirs-open` are applied while lowering
//! (passes 2–5) so ignored items never enter the IR.

use geirs_config::NameKey;
use geirs_core::diag::codes;
use geirs_core::{Diagnostic, Diagnostics, EnumValue, Ir, Name, TypeKind, TypeOrigin};
use geirs_openapi::Document;
use indexmap::IndexMap;

/// Splits a new name into words. `pointer` is the `x-geirs-name` it came
/// from, or `None` for a `[names]` value.
fn new_name(value: &str, pointer: Option<&str>, diags: &mut Diagnostics) -> Option<Name> {
    let name = Name::new(value);
    if name.words.is_empty() {
        let code = if pointer.is_some() {
            codes::E_VENDOR_EXTENSION_INVALID
        } else {
            codes::E_RENAME_INVALID
        };
        diags.push(Diagnostic::new(
            code,
            pointer,
            format!("`{value}` has no letters or digits and cannot be used as a name"),
        ));
        return None;
    }
    Some(name)
}

fn spec_name(doc: &Document, pointer: &str, diags: &mut Diagnostics) -> Option<Name> {
    let v = doc.raw_at(pointer)?.get("x-geirs-name")?;
    match v.as_str() {
        Some(s) => new_name(s, Some(pointer), diags),
        None => {
            diags.emit(
                codes::E_VENDOR_EXTENSION_INVALID,
                pointer,
                "`x-geirs-name` must be a string",
            );
            None
        }
    }
}

/// Applies `x-geirs-name` and `[names]`.
pub fn apply(
    ir: &mut Ir,
    doc: &Document,
    names: &IndexMap<String, String>,
    diags: &mut Diagnostics,
) {
    for def in ir.types.values_mut() {
        if def.origin != TypeOrigin::Derived
            && let Some(n) = spec_name(doc, &def.source, diags)
        {
            def.name = n;
        }
        match &mut def.kind {
            TypeKind::Struct(s) => {
                for f in &mut s.fields {
                    if let Some(n) = spec_name(doc, &f.source, diags) {
                        f.name = n;
                    }
                }
            }
            TypeKind::Tuple(t) => {
                for item in &mut t.items {
                    if let Some(n) = spec_name(doc, &item.source, diags) {
                        item.name = n;
                    }
                }
            }
            _ => {}
        }
    }
    for op in &mut ir.operations {
        if let Some(n) = spec_name(doc, &op.source, diags) {
            op.name = n;
        }
        for p in &mut op.params {
            if let Some(n) = spec_name(doc, &p.source, diags) {
                p.name = n;
            }
        }
    }
    apply_names(ir, names, diags);
}

/// Applies a target's `[targets.names]` to its copy of the IR (through
/// [`crate::retarget`]), then checks
/// every name scope for collisions the renames created
/// (`E-NAME-COLLISION`). Unknown keys are `E-RENAME-UNKNOWN`.
pub(crate) fn rename(ir: &mut Ir, names: &IndexMap<String, String>, diags: &mut Diagnostics) {
    apply_names(ir, names, diags);
    crate::validate::check_names(ir, diags);
}

fn apply_names(ir: &mut Ir, names: &IndexMap<String, String>, diags: &mut Diagnostics) {
    for (key, value) in names {
        let parsed = match NameKey::parse(key) {
            Ok(k) => k,
            Err(e) => {
                diags.push(Diagnostic::new(codes::E_RENAME_INVALID, None, e));
                continue;
            }
        };
        let Some(name) = new_name(value, None, diags) else {
            continue;
        };
        let found = match &parsed {
            NameKey::Type(id) => ir
                .types
                .get_mut(id.as_str())
                .map(|d| d.name = name)
                .is_some(),
            NameKey::Operation(id) => ir
                .operations
                .iter_mut()
                .find(|o| &o.id == id)
                .map(|o| o.name = name)
                .is_some(),
            NameKey::Param {
                operation,
                wire_name,
            } => ir
                .operations
                .iter_mut()
                .find(|o| &o.id == operation)
                .and_then(|o| o.params.iter_mut().find(|p| &p.wire_name == wire_name))
                .map(|p| p.name = name)
                .is_some(),
            NameKey::Field { type_id, wire_name } => {
                match ir.types.get_mut(type_id.as_str()).map(|d| &mut d.kind) {
                    Some(TypeKind::Struct(s)) => s
                        .fields
                        .iter_mut()
                        .find(|f| &f.wire_name == wire_name)
                        .map(|f| f.name = name)
                        .is_some(),
                    Some(TypeKind::Tuple(t)) => wire_name
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| t.items.get_mut(i))
                        .map(|item| item.name = name)
                        .is_some(),
                    _ => false,
                }
            }
            NameKey::Variant { type_id, value } => {
                match ir.types.get_mut(type_id.as_str()).map(|d| &mut d.kind) {
                    Some(TypeKind::TaggedUnion(u)) => u
                        .variants
                        .iter_mut()
                        .find(|v| &v.tag_value == value)
                        .map(|v| v.name = name)
                        .is_some(),
                    Some(TypeKind::Enum(e)) => e
                        .variants
                        .iter_mut()
                        .find(|v| match &v.value {
                            EnumValue::String(s) => s == value,
                            EnumValue::Integer(i) => &i.to_string() == value,
                        })
                        .map(|v| v.name = name)
                        .is_some(),
                    Some(TypeKind::UntaggedUnion(u)) => u
                        .variants
                        .iter_mut()
                        .find(|v| v.name.words == Name::new(value.as_str()).words)
                        .map(|v| v.name = name)
                        .is_some(),
                    _ => false,
                }
            }
        };
        if !found {
            diags.push(Diagnostic::new(
                codes::E_RENAME_UNKNOWN,
                None,
                format!("`[names]` key `{key}` matches nothing in the IR"),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Options;
    use crate::test_util::{codes, run_with, schemas};
    use geirs_core::TypeKind;

    #[test]
    fn tuple_positions_are_renamed_by_spec_and_config() {
        let mut options = Options::default();
        options.names.insert("field:A.1".into(), "second".into());
        let out = run_with(
            &schemas(
                "    P: {type: array, prefixItems: [{type: number}], items: false, minItems: 1}\n    A:\n      type: array\n      prefixItems:\n        - {type: string, x-geirs-name: first}\n        - {type: string}\n        - {$ref: '#/components/schemas/P', x-geirs-name: third}\n      items: false\n      minItems: 3\n",
            ),
            &options,
        );
        assert!(codes(&out).is_empty(), "{:?}", out.diagnostics);
        let TypeKind::Tuple(t) = &out.ir.types["A"].kind else {
            panic!()
        };
        assert_eq!(t.items[0].name.words, ["first"]);
        assert_eq!(t.items[1].name.words, ["second"]);
        assert_eq!(t.items[2].name.words, ["third"]);
    }

    #[test]
    fn unknown_tuple_index_is_unknown_override() {
        let mut options = Options::default();
        options.names.insert("field:A.5".into(), "x".into());
        let out = run_with(
            &schemas(
                "    A: {type: array, prefixItems: [{type: string}], items: false, minItems: 1}\n",
            ),
            &options,
        );
        assert_eq!(codes(&out), ["E-RENAME-UNKNOWN"]);
    }

    #[test]
    fn config_and_spec_renames() {
        let mut options = Options::default();
        options.names.insert("type:A".into(), "Renamed".into());
        options.names.insert("field:B.x".into(), "why".into());
        let out = run_with(
            &schemas(
                "    A: {type: string}\n    B:\n      x-geirs-name: Bee\n      type: object\n      properties:\n        x: {type: string}\n        y: {type: string, x-geirs-name: zed}\n",
            ),
            &options,
        );
        assert!(codes(&out).is_empty(), "{:?}", out.diagnostics);
        assert_eq!(out.ir.types["A"].name.words, ["renamed"]);
        assert_eq!(out.ir.types["B"].name.words, ["bee"]);
        let TypeKind::Struct(s) = &out.ir.types["B"].kind else {
            panic!()
        };
        assert_eq!(s.fields[0].name.words, ["why"]);
        assert_eq!(s.fields[1].name.words, ["zed"]);
    }

    #[test]
    fn unknown_targets_are_errors() {
        let mut options = Options::default();
        options.names.insert("type:Nope".into(), "X".into());
        let out = run_with(&schemas("    A: {type: string}\n"), &options);
        assert_eq!(codes(&out), ["E-RENAME-UNKNOWN"]);
    }
}
