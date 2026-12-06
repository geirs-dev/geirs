//! `validation = "on"`: the spec's constraints as `_model_runtime.Rules` checked
//! by a generated `validate(path="$")` method on every struct.
//!
//! | Constraint | Checked on |
//! |---|---|
//! | `minimum`, `maximum`, `exclusive_minimum`, `exclusive_maximum`, `multiple_of` | numbers |
//! | `min_length`, `max_length`, `pattern` (Python's `re`, `search`; a pattern `re` cannot compile is not enforced) | strings |
//! | `min_items`, `max_items`, `unique_items` | lists |
//! | `min_properties`, `max_properties` | dicts |
//! | `items`, `values` | each item / value |
//! | the constraints of an alias | where the alias is used (`also`) |
//!
//! `validate` checks every field and walks into nested models, lists and
//! dicts (`_model_runtime.validate`); it raises `_model_runtime.ValidationError` (a
//! `ValueError`) naming the path. Decoding does not validate: the codec's
//! `validate` snippet (`_model_runtime.validate(value)`) is what a transport calls
//! before sending.

use std::collections::BTreeSet;

use geirs_core::{Constraints, Ir, TypeId, TypeKind, TypeRef};
use geirs_plugin::Naming;

use super::Gen;

/// The `_model_runtime.Rules(...)` expression for a value of `ty` with the
/// constraints `c` (and those of the aliases it goes through), or `None`.
pub(crate) fn rules(ir: &Ir, naming: &dyn Naming, ty: &TypeRef, c: &Constraints) -> Option<String> {
    let mut seen = BTreeSet::new();
    rules_inner(ir, naming, ty, c, &mut seen)
}

fn rules_inner(
    ir: &Ir,
    naming: &dyn Naming,
    ty: &TypeRef,
    c: &Constraints,
    seen: &mut BTreeSet<TypeId>,
) -> Option<String> {
    let ty = match ty {
        TypeRef::Nullable { inner } => inner.as_ref(),
        other => other,
    };
    let mut args: Vec<String> = Vec::new();
    let mut num = |key: &str, v: &Option<serde_json::Number>| {
        if let Some(v) = v {
            args.push(format!("{key}={v}"));
        }
    };
    num("minimum", &c.minimum);
    num("maximum", &c.maximum);
    num("exclusive_minimum", &c.exclusive_minimum);
    num("exclusive_maximum", &c.exclusive_maximum);
    num("multiple_of", &c.multiple_of);
    let mut int = |key: &str, v: Option<u64>| {
        if let Some(v) = v {
            args.push(format!("{key}={v}"));
        }
    };
    int("min_length", c.min_length);
    int("max_length", c.max_length);
    int("min_items", c.min_items);
    int("max_items", c.max_items);
    int("min_properties", c.min_properties);
    int("max_properties", c.max_properties);
    if let Some(p) = &c.pattern {
        args.push(format!("pattern={}", naming.string_literal(p)));
    }
    if c.unique_items {
        args.push("unique_items=True".to_owned());
    }
    let empty = Constraints::default();
    match ty {
        TypeRef::Array { items } => {
            let ic = c.items.as_deref().unwrap_or(&empty);
            if let Some(r) = rules_inner(ir, naming, items, ic, seen) {
                args.push(format!("items={r}"));
            }
        }
        TypeRef::Map { values } => {
            let vc = c.values.as_deref().unwrap_or(&empty);
            if let Some(r) = rules_inner(ir, naming, values, vc, seen) {
                args.push(format!("values={r}"));
            }
        }
        TypeRef::Named { id } => {
            if let Some(def) = ir.types.get(id)
                && let TypeKind::Alias(a) = &def.kind
                && seen.insert(id.clone())
            {
                let also = rules_inner(ir, naming, &a.target, &def.constraints, seen);
                seen.remove(id);
                if let Some(r) = also {
                    args.push(format!("also={r}"));
                }
            } else if let Some(def) = ir.types.get(id)
                && let TypeKind::Tuple(t) = &def.kind
                && seen.insert(id.clone())
            {
                let positions: Vec<Option<String>> = t
                    .items
                    .iter()
                    .map(|i| rules_inner(ir, naming, &i.ty, &i.constraints, seen))
                    .collect();
                seen.remove(id);
                if positions.iter().any(Option::is_some) {
                    let list: Vec<String> = positions
                        .into_iter()
                        .map(|r| r.unwrap_or_else(|| "None".to_owned()))
                        .collect();
                    let comma = if list.len() == 1 { "," } else { "" };
                    args.push(format!("positions=({}{comma})", list.join(", ")));
                }
            }
        }
        TypeRef::Primitive(_) | TypeRef::Nullable { .. } => {}
    }
    (!args.is_empty()).then(|| format!("_model_runtime.Rules({})", args.join(", ")))
}

impl Gen<'_> {
    /// The `validate` method of a struct (`validation = "on"` only).
    pub(super) fn validate_method(
        &self,
        fields: &[super::items::FieldPlan],
        extra: Option<(&str, &TypeRef)>,
    ) -> Option<Vec<String>> {
        if !self.validation {
            return None;
        }
        self.flags.borrow_mut().validation = true;
        let mut entries: Vec<String> = fields
            .iter()
            .map(|fp| {
                let r = if self.cx.has_pointer_override(&fp.f.source) {
                    None
                } else {
                    rules(self.cx.ir, self.naming(), &fp.f.ty, &fp.f.constraints)
                };
                format!(
                    "({}, self.{}, {}),",
                    self.lit(&fp.f.wire_name),
                    fp.name,
                    r.unwrap_or_else(|| "None".to_owned())
                )
            })
            .collect();
        if let Some((name, ty)) = extra {
            let r = rules(self.cx.ir, self.naming(), ty, &Constraints::default());
            entries.push(format!(
                "(None, self.{name}, {}),",
                r.map_or_else(
                    || "None".to_owned(),
                    |r| format!("_model_runtime.Rules(values={r})")
                )
            ));
        }
        let mut lines = vec![
            "def validate(self, path: str = \"$\") -> None:".to_owned(),
            "    \"\"\"Checks the constraints of the API description; raises `_model_runtime.ValidationError`.\"\"\"".to_owned(),
        ];
        if entries.is_empty() {
            lines.push("    _model_runtime.check_fields(path, ())".to_owned());
        } else {
            lines.push("    _model_runtime.check_fields(".to_owned());
            lines.push("        path,".to_owned());
            lines.push("        (".to_owned());
            lines.extend(entries.into_iter().map(|e| format!("            {e}")));
            lines.push("        ),".to_owned());
            lines.push("    )".to_owned());
        }
        Some(lines)
    }
}
