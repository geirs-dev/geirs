//! Imports in the TypeScript plugins' syntax, and how they are written.
//!
//! [`geirs_plugin::TypeExpr::imports`] and [`geirs_plugin::Snippet::imports`]
//! hold strings `"[type ]<name> from <specifier>"`:
//!
//! | Specifier | Meaning |
//! |---|---|
//! | `@model:<TypeId>` | the model module that declares type `<TypeId>` |
//! | `@schema:<TypeId>` | the schema module of type `<TypeId>` (`zod` / `valibot` models: `src/schemas/<unit>.ts`); a name imported from one is not also imported from a model module (unified schema names: the schema module exports the type too) |
//! | `@src:<path>` | `src/<path>.ts` of the generated package (`@src:runtime/codec`) |
//! | anything else | a package specifier, used verbatim (`decimal.js`) |
//!
//! `type` marks a type-only import (`import type { X }`); a name
//! `* as <ns>` is a namespace import (`import * as z from "zod";`, one
//! statement of its own). A `[targets.types]`
//! override's `import` uses the same syntax: `"type Decimal from decimal.js"`.
//! A file gathers what its code needs in an [`Imports`] and renders it
//! relative to its own path, one statement per module:
//! `import type { A, B } from "../models/a.js";` when every name is a type,
//! else `import { type A, b } from "./x.js";`.

use std::collections::BTreeMap;

use geirs_core::TypeId;

use crate::fmt;

/// `type <name> from @model:<id>`.
pub fn model_type(name: &str, id: &TypeId) -> String {
    format!("type {name} from @model:{}", id.as_str())
}

/// `<name> from @model:<id>` (a value: a codec function, an enum object).
pub fn model_value(name: &str, id: &TypeId) -> String {
    format!("{name} from @model:{}", id.as_str())
}

/// `<name> from @src:<path>`.
pub fn src_value(name: &str, path: &str) -> String {
    format!("{name} from @src:{path}")
}

/// `type <name> from @src:<path>`.
pub fn src_type(name: &str, path: &str) -> String {
    format!("type {name} from @src:{path}")
}

/// `<name> from @schema:<id>` (a schema constant).
pub fn schema_value(name: &str, id: &TypeId) -> String {
    format!("{name} from @schema:{}", id.as_str())
}

/// `* as <ns> from <package>` (a namespace import).
pub fn namespace(ns: &str, package: &str) -> String {
    format!("* as {ns} from {package}")
}

/// `type * as <ns> from <specifier>` (a type-only namespace import).
pub fn type_namespace(ns: &str, specifier: &str) -> String {
    format!("type * as {ns} from {specifier}")
}

/// What one import string asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub name: String,
    pub type_only: bool,
    pub specifier: String,
}

/// Parses `"[type ]<name> from <specifier>"`; `None` when malformed.
pub fn parse(s: &str) -> Option<Parsed> {
    let s = s.trim();
    let (type_only, rest) = match s.strip_prefix("type ") {
        Some(r) => (true, r.trim_start()),
        None => (false, s),
    };
    let (name, specifier) = rest.split_once(" from ")?;
    let name = name.trim();
    let specifier = specifier.trim().trim_matches('"').trim_matches('\'');
    if name.is_empty() || specifier.is_empty() {
        return None;
    }
    Some(Parsed {
        name: name.to_owned(),
        type_only,
        specifier: specifier.to_owned(),
    })
}

/// The imports of one file, by specifier: name → `true` when imported as
/// a value.
#[derive(Debug, Clone, Default)]
pub struct Imports {
    by_spec: BTreeMap<String, BTreeMap<String, bool>>,
}

impl Imports {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one import string (ignored when malformed).
    pub fn add(&mut self, import: &str) {
        if let Some(p) = parse(import) {
            let entry = self
                .by_spec
                .entry(p.specifier)
                .or_default()
                .entry(p.name)
                .or_insert(false);
            *entry |= !p.type_only;
        }
    }

    pub fn extend<'a>(&mut self, imports: impl IntoIterator<Item = &'a String>) {
        for i in imports {
            self.add(i);
        }
    }

    pub fn value(&mut self, name: &str, specifier: &str) {
        self.add(&format!("{name} from {specifier}"));
    }

    pub fn ty(&mut self, name: &str, specifier: &str) {
        self.add(&format!("type {name} from {specifier}"));
    }

    pub fn is_empty(&self) -> bool {
        self.by_spec.is_empty()
    }

    /// The import statements of the file at `from` (a path in the output
    /// tree, `src/models/page.ts`). `model_module` maps a type id to the
    /// `src`-relative path of its module (`models/page`); imports that
    /// resolve to `from` itself are left out.
    pub fn render(&self, from: &str, model_module: &dyn Fn(&TypeId) -> Option<String>) -> String {
        let mut statements: BTreeMap<(u8, String), BTreeMap<String, bool>> = BTreeMap::new();
        // With unified schema names a schema module exports the type and
        // the schema under one name: importing it from there covers both.
        let from_schemas: std::collections::BTreeSet<&String> = self
            .by_spec
            .iter()
            .filter(|(spec, _)| spec.starts_with("@schema:"))
            .flat_map(|(_, names)| names.keys())
            .collect();
        for (spec, names) in &self.by_spec {
            let names: BTreeMap<String, bool> = if spec.starts_with("@model:") {
                names
                    .iter()
                    .filter(|(n, _)| !from_schemas.contains(n))
                    .map(|(n, v)| (n.clone(), *v))
                    .collect()
            } else {
                names.clone()
            };
            if names.is_empty() {
                continue;
            }
            let names = &names;
            let (order, target) = if let Some(id) = spec.strip_prefix("@model:") {
                let Some(m) = model_module(&TypeId::new(id)) else {
                    continue;
                };
                (1, Some(format!("src/{m}.ts")))
            } else if let Some(id) = spec.strip_prefix("@schema:") {
                let Some(m) = model_module(&TypeId::new(id)) else {
                    continue;
                };
                let m = m.strip_prefix("models/").unwrap_or(&m);
                (1, Some(format!("src/schemas/{m}.ts")))
            } else if let Some(p) = spec.strip_prefix("@src:") {
                (1, Some(format!("src/{p}.ts")))
            } else {
                (0, None)
            };
            let module = match target {
                Some(t) if t == from => continue,
                Some(t) => relative(from, &t),
                None => spec.clone(),
            };
            let entry = statements.entry((order, module)).or_default();
            for (n, v) in names {
                *entry.entry(n.clone()).or_insert(false) |= *v;
            }
        }
        let mut out = String::new();
        for ((_, module), names) in &statements {
            let mut names = names.clone();
            let namespaces: Vec<String> = names
                .keys()
                .filter(|n| n.starts_with("* as "))
                .cloned()
                .collect();
            for ns in namespaces {
                let value = names.remove(&ns).unwrap_or(true);
                out.push_str(&format!(
                    "import {}{ns} from {};\n",
                    if value { "" } else { "type " },
                    crate::naming::quote(module)
                ));
            }
            if names.is_empty() {
                continue;
            }
            let any_value = names.values().any(|v| *v);
            let items: Vec<String> = names
                .iter()
                .map(|(n, v)| {
                    if any_value && !v {
                        format!("type {n}")
                    } else {
                        n.clone()
                    }
                })
                .collect();
            let head = if any_value { "import" } else { "import type" };
            out.push_str(&fmt::import_statement(
                head,
                &items,
                &crate::naming::quote(module),
            ));
        }
        out
    }
}

/// The relative module specifier from file `from` to file `to` (both paths
/// in the output tree), with a `.js` extension: `src/models/a.ts` →
/// `src/runtime/codec.ts` is `../runtime/codec.js`.
pub fn relative(from: &str, to: &str) -> String {
    let from_dir: Vec<&str> = {
        let mut parts: Vec<&str> = from.split('/').collect();
        parts.pop();
        parts
    };
    let to_parts: Vec<&str> = to.split('/').collect();
    let (to_dir, file) = to_parts.split_at(to_parts.len().saturating_sub(1));
    let common = from_dir
        .iter()
        .zip(to_dir.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = String::new();
    let ups = from_dir.len() - common;
    if ups == 0 {
        out.push_str("./");
    } else {
        for _ in 0..ups {
            out.push_str("../");
        }
    }
    for d in &to_dir[common..] {
        out.push_str(d);
        out.push('/');
    }
    let file = file.first().copied().unwrap_or_default();
    let stem = file.strip_suffix(".ts").unwrap_or(file);
    out.push_str(stem);
    out.push_str(".js");
    out
}

/// The file-level suppression allowed for generated code that uses an item
/// the spec marks deprecated (the TypeScript `#[allow(deprecated)]`).
pub const DEPRECATED_DIRECTIVE: &str = "/* eslint-disable @typescript-eslint/no-deprecated -- the API description deprecates items this generated file still handles */";

/// The prelude of a generated module: the deprecation directive (when
/// `deprecated`) and the imports, each followed by a blank line.
pub fn prelude(deprecated: bool, imports: &str) -> String {
    let mut out = String::new();
    if deprecated {
        out.push_str(DEPRECATED_DIRECTIVE);
        out.push_str("\n\n");
    }
    if !imports.is_empty() {
        out.push_str(imports);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert_eq!(
            parse("type Page from @model:Page"),
            Some(Parsed {
                name: "Page".into(),
                type_only: true,
                specifier: "@model:Page".into()
            })
        );
        assert_eq!(
            parse("decodePage from @model:a/b").unwrap().specifier,
            "@model:a/b"
        );
        assert!(parse("nothing").is_none());
    }

    #[test]
    fn relative_paths() {
        assert_eq!(
            relative("src/models/a.ts", "src/runtime/codec.ts"),
            "../runtime/codec.js"
        );
        assert_eq!(relative("src/models/a.ts", "src/models/b.ts"), "./b.js");
        assert_eq!(
            relative("src/index.ts", "src/models/index.ts"),
            "./models/index.js"
        );
        assert_eq!(
            relative("src/operations/x.ts", "src/security.ts"),
            "../security.js"
        );
    }

    #[test]
    fn renders_type_only_and_mixed() {
        let mut i = Imports::new();
        i.add("type Page from @model:Page");
        i.add("decodePage from @model:Page");
        i.add("type Mutable from @src:runtime/codec");
        i.add("type Self from @model:Me");
        i.add("type Decimal from decimal.js");
        let modules = |id: &TypeId| match id.as_str() {
            "Page" => Some("models/page".to_owned()),
            "Me" => Some("models/me".to_owned()),
            _ => None,
        };
        let text = i.render("src/models/me.ts", &modules);
        assert_eq!(
            text,
            "import type { Decimal } from \"decimal.js\";\nimport type { Mutable } from \"../runtime/codec.js\";\nimport { type Page, decodePage } from \"./page.js\";\n"
        );
    }
}
