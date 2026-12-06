//! `validation = "on"`: `impl crate::model_runtime::Validate` for every model.
//!
//! With validation off (the default) every function here returns an empty
//! string and constraints only appear in doc comments.
//!
//! What is checked: number bounds and `multipleOf` on integers and
//! numbers; `minLength`/`maxLength`/`pattern` on `String` values (not on
//! dates, uuids, …); `minItems`/`maxItems`/`uniqueItems` on arrays;
//! `minProperties`/`maxProperties` on maps; `items`/`values` constraints
//! recursively; and nested models through their own `validate`. Constraints
//! of an alias (`Slug: {type: string, pattern: …}`) are checked where the
//! alias is used. A `pattern` the `regex` crate cannot parse raises
//! `W-PATTERN-UNSUPPORTED` and is not checked.

use geirs_core::diag::codes;
use geirs_core::{
    Constraints, Presence, Primitive, StringFormat, StructDef, TypeDef, TypeId, TypeKind, TypeRef,
    walk_type_ref,
};
use geirs_plugin::Result;

use super::{Gen, UnionVariantView};
use crate::options::UuidLib;

const ERR: &str = "crate::model_runtime::ValidationError";

impl Gen<'_> {
    fn wrap_impl(&self, name: &str, body: &str) -> String {
        let allow = if self.current_allow.get() {
            format!("{}\n", crate::attrs::ALLOW_DEPRECATED)
        } else {
            String::new()
        };
        format!(
            "\n{allow}impl crate::model_runtime::Validate for {name} {{\n    fn validate(&self) -> Result<(), {ERR}> {{\n{body}    }}\n}}\n"
        )
    }

    pub(super) fn validate_trivial(&self, name: &str, allow_deprecated: bool) -> String {
        if !self.validation {
            return String::new();
        }
        self.current_allow.set(allow_deprecated);
        self.wrap_impl(name, "        Ok(())\n")
    }

    /// `true` when `ty` reaches a generated model (which has its own
    /// `validate`).
    fn has_models(&self, ty: &TypeRef) -> bool {
        let mut found = false;
        walk_type_ref(ty, &mut |r, _| {
            if let TypeRef::Named { id } = r
                && self.cx.type_override(id).is_none()
            {
                found = true;
            }
        });
        found
    }

    /// Follows non-recursive aliases; returns the resolved type and the
    /// constraints of the aliases on the way.
    fn resolve(&self, ty: &TypeRef) -> (TypeRef, Vec<Constraints>) {
        let mut cur = ty.clone();
        let mut cons = Vec::new();
        for _ in 0..32 {
            let TypeRef::Named { id } = &cur else { break };
            if self.cx.type_override(id).is_some() {
                break;
            }
            let Some(def) = self.cx.ir.types.get(id) else {
                break;
            };
            let TypeKind::Alias(a) = &def.kind else { break };
            if !def.recursive_via.is_empty() {
                break;
            }
            if !def.constraints.is_empty() {
                cons.push(def.constraints.clone());
            }
            cur = a.target.clone();
        }
        (cur, cons)
    }

    /// Check statements for the value `v` (a `&T` binding) of type `ty`.
    fn checks(
        &self,
        v: &str,
        ty: &TypeRef,
        c: &Constraints,
        path: &str,
        depth: usize,
        pointer: &str,
    ) -> Vec<String> {
        let (resolved, alias_cons) = self.resolve(ty);
        let mut all = vec![c.clone()];
        all.extend(alias_cons);
        let mut out = Vec::new();
        for c in &all {
            if c.is_empty() {
                continue;
            }
            match &resolved {
                TypeRef::Primitive(Primitive::Integer { bits, signed }) => {
                    let as_f64 = if *bits == 64 {
                        format!("*{v} as f64")
                    } else {
                        format!("f64::from(*{v})")
                    };
                    let _ = signed;
                    if let Some(chk) = number_check(c) {
                        out.push(format!(
                            "crate::model_runtime::check_number({path}, {as_f64}, {chk})?;"
                        ));
                    }
                }
                TypeRef::Primitive(Primitive::Float { bits }) => {
                    let as_f64 = if *bits == 32 {
                        format!("f64::from(*{v})")
                    } else {
                        format!("*{v}")
                    };
                    if let Some(chk) = number_check(c) {
                        out.push(format!(
                            "crate::model_runtime::check_number({path}, {as_f64}, {chk})?;"
                        ));
                    }
                }
                TypeRef::Primitive(Primitive::String { format }) if self.is_rust_string(format) => {
                    if c.min_length.is_some() || c.max_length.is_some() {
                        out.push(format!(
                            "crate::model_runtime::check_count({path}, \"length\", {v}.chars().count(), {}, {})?;",
                            opt(c.min_length),
                            opt(c.max_length)
                        ));
                    }
                    if let Some(p) = &c.pattern {
                        match regex_syntax::Parser::new().parse(p) {
                            Ok(_) => {
                                self.set_regex();
                                let lit = self.naming().string_literal(p);
                                out.push(format!(
                                    "{{\n    static RE: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| regex::Regex::new({lit}).ok());\n    if let Some(re) = RE.as_ref() {{\n        crate::model_runtime::check_pattern({path}, {v}, re)?;\n    }}\n}}"
                                ));
                            }
                            Err(e) => self.cx.warn(
                                codes::W_PATTERN_UNSUPPORTED,
                                Some(pointer),
                                format!("pattern `{p}` is not supported by the `regex` crate ({e}); it is not checked"),
                            ),
                        }
                    }
                }
                TypeRef::Array { items } => {
                    if c.min_items.is_some() || c.max_items.is_some() {
                        out.push(format!(
                            "crate::model_runtime::check_count({path}, \"item count\", {v}.len(), {}, {})?;",
                            opt(c.min_items),
                            opt(c.max_items)
                        ));
                    }
                    if c.unique_items {
                        out.push(format!("crate::model_runtime::check_unique({path}, {v})?;"));
                    }
                    if let Some(ic) = &c.items {
                        let x = format!("item{depth}");
                        let p = format!("path{depth}");
                        let inner =
                            self.checks(&x, items, ic, &format!("&{p}"), depth + 1, pointer);
                        if !inner.is_empty() {
                            out.push(format!(
                                "for (i, {x}) in {v}.iter().enumerate() {{\n    let {p} = format!(\"{{}}.{{i}}\", {path});\n{}\n}}",
                                indent(&inner)
                            ));
                        }
                    }
                }
                TypeRef::Map { values } => {
                    if c.min_properties.is_some() || c.max_properties.is_some() {
                        out.push(format!(
                            "crate::model_runtime::check_count({path}, \"property count\", {v}.len(), {}, {})?;",
                            opt(c.min_properties),
                            opt(c.max_properties)
                        ));
                    }
                    if let Some(vc) = &c.values {
                        let x = format!("value{depth}");
                        let p = format!("path{depth}");
                        let inner =
                            self.checks(&x, values, vc, &format!("&{p}"), depth + 1, pointer);
                        if !inner.is_empty() {
                            out.push(format!(
                                "for (key, {x}) in {v} {{\n    let {p} = format!(\"{{}}.{{key}}\", {path});\n{}\n}}",
                                indent(&inner)
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn is_rust_string(&self, format: &Option<StringFormat>) -> bool {
        match format {
            Some(StringFormat::DateTime | StringFormat::Date) => {
                self.opts.datetime == crate::options::DateTimeLib::String
            }
            Some(StringFormat::Uuid) => self.opts.uuid == UuidLib::String,
            _ => true,
        }
    }

    pub(super) fn validate_struct(
        &self,
        _id: &TypeId,
        def: &TypeDef,
        name: &str,
        s: &StructDef,
    ) -> Result<String> {
        if !self.validation {
            return Ok(String::new());
        }
        self.current_allow.set(self.allow_deprecated(def));
        let mut body = String::new();
        for f in &s.fields {
            if self.cx.has_pointer_override(&f.source)
                || self.cx.is_overridden(&f.ty)
                || super::fixed_here(def, s, f)
            {
                continue;
            }
            let field = self.naming().field_name(&f.name);
            let wire = self.naming().string_literal(&f.wire_name);
            if self.has_models(&f.ty) {
                body.push_str(&format!(
                    "        crate::model_runtime::Validate::validate(&self.{field}).map_err(|e| e.under({wire}))?;\n"
                ));
            }
            let checks = self.checks("v", &f.ty, &f.constraints, &wire, 0, &f.source);
            if checks.is_empty() {
                continue;
            }
            let open = match (f.presence, f.nullable) {
                (Presence::Required, false) => format!("{{\n    let v = &self.{field};"),
                (Presence::Required, true) | (Presence::Optional, false) => {
                    format!("if let Some(v) = &self.{field} {{")
                }
                (Presence::Optional, true) => format!("if let Some(Some(v)) = &self.{field} {{"),
            };
            body.push_str(&format!("        {open}\n{}\n}}\n", indent(&checks)));
        }
        let _ = def;
        body.push_str("        Ok(())\n");
        Ok(self.wrap_impl(name, &body))
    }

    pub(super) fn validate_tuple(&self, _id: &TypeId, def: &TypeDef, name: &str) -> Result<String> {
        let TypeKind::Tuple(t) = &def.kind else {
            return Ok(String::new());
        };
        if !self.validation {
            return Ok(String::new());
        }
        self.current_allow.set(self.allow_deprecated(def));
        let mut body = String::new();
        for (i, item) in t.items.iter().enumerate() {
            if self.cx.has_pointer_override(&item.source) || self.cx.is_overridden(&item.ty) {
                continue;
            }
            let path = format!("\"{i}\"");
            let (inner, nullable) = match &item.ty {
                TypeRef::Nullable { inner } => (&**inner, true),
                other => (other, false),
            };
            let mut lines = Vec::new();
            if self.has_models(inner) {
                lines.push(format!(
                    "crate::model_runtime::Validate::validate(v).map_err(|e| e.under({path}))?;"
                ));
            }
            lines.extend(self.checks("v", inner, &item.constraints, &path, 0, &item.source));
            if lines.is_empty() {
                continue;
            }
            let open = if nullable {
                format!("if let Some(v) = &self.{i} {{")
            } else {
                format!("{{\n    let v = &self.{i};")
            };
            body.push_str(&format!("        {open}\n{}\n}}\n", indent(&lines)));
        }
        body.push_str("        Ok(())\n");
        Ok(self.wrap_impl(name, &body))
    }

    pub(super) fn validate_newtype(
        &self,
        _id: &TypeId,
        def: &TypeDef,
        name: &str,
        target: &TypeRef,
    ) -> Result<String> {
        if !self.validation {
            return Ok(String::new());
        }
        self.current_allow.set(self.allow_deprecated(def));
        let mut body = String::new();
        if self.has_models(target) {
            body.push_str("        crate::model_runtime::Validate::validate(&self.0)?;\n");
        }
        let checks = self.checks("v", target, &def.constraints, "\"\"", 0, &def.source);
        if !checks.is_empty() {
            body.push_str(&format!("        let v = &self.0;\n{}\n", indent(&checks)));
        }
        body.push_str("        Ok(())\n");
        Ok(self.wrap_impl(name, &body))
    }

    pub(super) fn validate_union(
        &self,
        _id: &TypeId,
        def: &TypeDef,
        name: &str,
        variants: &[UnionVariantView],
        unknown: Option<&String>,
    ) -> Result<String> {
        if !self.validation {
            return Ok(String::new());
        }
        self.current_allow.set(self.allow_deprecated(def));
        let payloads: Vec<&UnionVariantView> = variants.iter().filter(|v| !v.unit).collect();
        if payloads.is_empty() {
            return Ok(self.wrap_impl(name, "        Ok(())\n"));
        }
        let mut arms = String::new();
        for v in &payloads {
            arms.push_str(&format!(
                "            Self::{}(payload) => crate::model_runtime::Validate::validate(payload),\n",
                v.name
            ));
        }
        if payloads.len() < variants.len() || unknown.is_some() {
            arms.push_str("            _ => Ok(()),\n");
        }
        Ok(self.wrap_impl(name, &format!("        match self {{\n{arms}        }}\n")))
    }

    pub(super) fn validate_untagged(
        &self,
        _id: &TypeId,
        name: &str,
        variants: &[String],
        allow_deprecated: bool,
    ) -> Result<String> {
        if !self.validation {
            return Ok(String::new());
        }
        self.current_allow.set(allow_deprecated);
        let mut arms = String::new();
        for v in variants {
            arms.push_str(&format!(
                "            Self::{v}(payload) => crate::model_runtime::Validate::validate(payload),\n"
            ));
        }
        Ok(self.wrap_impl(name, &format!("        match self {{\n{arms}        }}\n")))
    }
}

fn opt(v: Option<u64>) -> String {
    v.map_or_else(|| "None".to_owned(), |n| format!("Some({n})"))
}

fn f64_lit(n: &serde_json::Number) -> String {
    format!("{:?}", n.as_f64().unwrap_or(0.0))
}

fn number_check(c: &Constraints) -> Option<String> {
    let mut parts = Vec::new();
    for (k, v) in [
        ("minimum", &c.minimum),
        ("maximum", &c.maximum),
        ("exclusive_minimum", &c.exclusive_minimum),
        ("exclusive_maximum", &c.exclusive_maximum),
        ("multiple_of", &c.multiple_of),
    ] {
        if let Some(n) = v {
            parts.push(format!("{k}: Some({})", f64_lit(n)));
        }
    }
    if parts.is_empty() {
        return None;
    }
    let rest = if parts.len() < 5 {
        ", ..Default::default()"
    } else {
        ""
    };
    Some(format!(
        "crate::model_runtime::NumberCheck {{ {}{rest} }}",
        parts.join(", ")
    ))
}

fn indent(lines: &[String]) -> String {
    lines
        .iter()
        .flat_map(|l| l.lines())
        .map(|l| format!("    {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}
