//! `validation = "on"`: the spec's constraints as pydantic constraints.
//!
//! | Constraint | Python |
//! |---|---|
//! | `minimum`, `maximum`, `exclusive_minimum`, `exclusive_maximum`, `multiple_of` (numbers) | `Field(ge=…, le=…, gt=…, lt=…, multiple_of=…)` |
//! | `min_length`, `max_length` (strings), `min_items`, `max_items` (arrays), `min_properties`, `max_properties` (maps) | `Field(min_length=…, max_length=…)` |
//! | `pattern` | `AfterValidator(_model_runtime.Matches("…"))` (Python's `re`, compiled on first use; a pattern `re` cannot compile is not enforced) |
//! | `unique_items` | `AfterValidator(_model_runtime.unique_items)` |
//! | `items`, `values` | the same on the element type: `list[Annotated[T, Field(…)]]` |
//!
//! They sit where the schema is used: on a field's `Field(…)` (or its
//! `Annotated` type when a validator is needed) and on an alias's target.
//! Models then check them whenever they are built or decoded, and
//! `revalidate_instances="always"` makes `CodecContract::validate`
//! (`TypeAdapter[T](T).validate_python(value)`) check instances too.

use geirs_core::{Constraints, Primitive, TypeRef};

use super::Gen;

/// What a `Constraints` turns into at one level of a type.
#[derive(Debug, Default)]
pub(super) struct Parts {
    /// Keyword arguments of `pydantic.Field(…)`.
    pub args: Vec<String>,
    /// `pydantic.AfterValidator(…)` expressions.
    pub validators: Vec<String>,
}

impl Parts {
    pub fn is_empty(&self) -> bool {
        self.args.is_empty() && self.validators.is_empty()
    }
}

impl Gen<'_> {
    /// `true` when the target has `validation = "on"`.
    pub(super) fn validating(&self) -> bool {
        self.validation
    }

    /// The constraints that apply to `ty` itself (not to its items).
    pub(super) fn constraint_parts(&self, ty: &TypeRef, c: &Constraints) -> Parts {
        let mut p = Parts::default();
        if !self.validation {
            return p;
        }
        let mut num = |key: &str, v: &Option<serde_json::Number>| {
            if let Some(v) = v {
                p.args.push(format!("{key}={v}"));
            }
        };
        let inner = match ty {
            TypeRef::Nullable { inner } => inner.as_ref(),
            other => other,
        };
        match inner {
            TypeRef::Primitive(Primitive::Integer { .. } | Primitive::Float { .. }) => {
                num("ge", &c.minimum);
                num("le", &c.maximum);
                num("gt", &c.exclusive_minimum);
                num("lt", &c.exclusive_maximum);
                num("multiple_of", &c.multiple_of);
            }
            TypeRef::Primitive(Primitive::String { .. }) => {
                if let Some(v) = c.min_length {
                    p.args.push(format!("min_length={v}"));
                }
                if let Some(v) = c.max_length {
                    p.args.push(format!("max_length={v}"));
                }
                if let Some(pattern) = &c.pattern {
                    self.runtime();
                    self.flags().pattern = true;
                    p.validators.push(format!(
                        "pydantic.AfterValidator(_model_runtime.Matches({}))",
                        self.lit(pattern)
                    ));
                }
            }
            TypeRef::Array { .. } => {
                if let Some(v) = c.min_items {
                    p.args.push(format!("min_length={v}"));
                }
                if let Some(v) = c.max_items {
                    p.args.push(format!("max_length={v}"));
                }
                if c.unique_items {
                    self.runtime();
                    self.flags().unique = true;
                    p.validators
                        .push("pydantic.AfterValidator(_model_runtime.unique_items)".to_owned());
                }
            }
            TypeRef::Map { .. } => {
                if let Some(v) = c.min_properties {
                    p.args.push(format!("min_length={v}"));
                }
                if let Some(v) = c.max_properties {
                    p.args.push(format!("max_length={v}"));
                }
            }
            _ => {}
        }
        if !p.is_empty() {
            self.need("import pydantic");
        }
        p
    }

    /// `code` (the expression of `ty`) with the constraints of its items and
    /// values applied; the constraints of `ty` itself are left to the caller.
    pub(super) fn nested_constrained(&self, ty: &TypeRef, code: String, c: &Constraints) -> String {
        if !self.validation {
            return code;
        }
        match ty {
            TypeRef::Array { items } => match &c.items {
                Some(ic) => format!(
                    "list[{}]",
                    self.constrained(items, self.ty(items), ic.as_ref())
                ),
                None => code,
            },
            TypeRef::Map { values } => match &c.values {
                Some(vc) => format!(
                    "dict[str, {}]",
                    self.constrained(values, self.ty(values), vc.as_ref())
                ),
                None => code,
            },
            _ => code,
        }
    }

    /// `code` with all constraints applied, as `typing.Annotated[…]` when
    /// there is any.
    pub(super) fn constrained(&self, ty: &TypeRef, code: String, c: &Constraints) -> String {
        if !self.validation {
            return code;
        }
        let code = self.nested_constrained(ty, code, c);
        let p = self.constraint_parts(ty, c);
        if p.is_empty() {
            return code;
        }
        self.need("import typing");
        let mut meta = Vec::new();
        if !p.args.is_empty() {
            meta.push(format!("pydantic.Field({})", p.args.join(", ")));
        }
        meta.extend(p.validators);
        format!("typing.Annotated[{code}, {}]", meta.join(", "))
    }
}
