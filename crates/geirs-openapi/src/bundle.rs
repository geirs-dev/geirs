//! Bundling of `$ref`s to local files.
//!
//! The loader calls this before the typed model is parsed. Content reached
//! through a file `$ref` is merged into the root document and every `$ref`
//! is rewritten to an internal `#/…` pointer, so the parser, the normalizer
//! and the plugins only ever see one self-contained document.
//!
//! * A `$ref` in a *schema* position hoists the target unit into
//!   `#/components/schemas/<Name>` (memoized per file and unit, so cycles
//!   terminate and a schema referenced twice is one type).
//! * A `$ref` anywhere else (parameter, response, request body, header,
//!   example, path item, …) is replaced by a copy of its target.
//! * Only local regular files under the directory of the root spec are read.
//!   URLs, absolute paths and anything that escapes that directory (`..`
//!   or a symlink) are `E-REF-OUTSIDE-SPEC`.
//!
//! See ADR `loader-external-refs`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use geirs_core::Diagnostic;
use geirs_core::Diagnostics;
use geirs_core::diag::codes;
use indexmap::IndexMap;
use serde_json::Value;

use crate::pointer::{self, RefError, RefTarget, child};
use crate::{Format, parse_text};

/// Most files one spec may load.
pub const MAX_FILES: usize = 1000;

/// A file that was read while bundling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// Path relative to the root spec's directory, `/`-separated.
    pub path: String,
}

/// Where a part of the bundled document came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// Pointer in the bundled document (`#/components/schemas/Pet`).
    pub bundled: String,
    /// The source file, relative to the root spec's directory.
    pub file: String,
    /// Pointer in that file (`#` for the whole file).
    pub pointer: String,
}

/// What bundling produced besides the rewritten document.
#[derive(Debug, Default)]
pub(crate) struct Bundle {
    pub files: Vec<SourceFile>,
    pub origins: Vec<Origin>,
    pub reported: HashSet<String>,
}

/// True when some `$ref` string points outside the document.
pub(crate) fn has_external_refs(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, c)| {
            (k == "$ref" && c.as_str().is_some_and(|s| !s.starts_with('#'))) || has_external_refs(c)
        }),
        Value::Array(a) => a.iter().any(has_external_refs),
        _ => false,
    }
}

/// Bundles the file `$ref`s of `raw` (the parsed spec at `root_path`).
pub(crate) fn bundle(root_path: &Path, raw: &mut Value, diags: &mut Diagnostics) -> Bundle {
    if !raw.is_object() {
        return Bundle::default();
    }
    let dir = match root_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let sandbox = match std::fs::canonicalize(&dir) {
        Ok(p) => p,
        Err(e) => {
            diags.push(Diagnostic::new(
                codes::E_IO,
                None,
                format!("cannot resolve the directory of the spec: {e}"),
            ));
            return Bundle::default();
        }
    };
    let root_canon = std::fs::canonicalize(root_path)
        .unwrap_or_else(|_| sandbox.join(root_path.file_name().unwrap_or_default()));
    let mut taken = HashSet::new();
    if let Some(schemas) = raw
        .pointer("/components/schemas")
        .and_then(Value::as_object)
    {
        taken.extend(schemas.keys().cloned());
    }
    let mut b = Bundler {
        sandbox,
        files: vec![Loaded {
            rel: String::new(),
            stem: String::new(),
            value: Value::Null,
        }],
        by_canon: HashMap::from([(root_canon, Some(0))]),
        units: HashMap::new(),
        hoisted: IndexMap::new(),
        taken,
        stack: Vec::new(),
        origins: Vec::new(),
        reported: HashSet::new(),
        read: Vec::new(),
        diags,
    };
    b.walk(raw, 0, "#", "#", Kind::Other, "");
    let hoisted = std::mem::take(&mut b.hoisted);
    if !hoisted.is_empty() {
        insert_hoisted(raw, hoisted);
    }
    let mut files = b.read;
    files.sort_by(|a, c| a.path.cmp(&c.path));
    Bundle {
        files,
        origins: b.origins,
        reported: b.reported,
    }
}

fn insert_hoisted(raw: &mut Value, hoisted: IndexMap<String, Value>) {
    let Some(root) = raw.as_object_mut() else {
        return;
    };
    let components = root
        .entry("components")
        .or_insert_with(|| Value::Object(Default::default()));
    let Some(components) = components.as_object_mut() else {
        return;
    };
    let schemas = components
        .entry("schemas")
        .or_insert_with(|| Value::Object(Default::default()));
    let Some(schemas) = schemas.as_object_mut() else {
        return;
    };
    for (name, value) in hoisted {
        schemas.insert(name, value);
    }
}

struct Loaded {
    /// Relative to the sandbox, `/`-separated; empty for the root.
    rel: String,
    stem: String,
    value: Value,
}

/// What a node is, which decides how a `$ref` on it is bundled and which
/// children hold data rather than spec structure.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// An OpenAPI object (operation, parameter, response, path item, …).
    Other,
    /// A schema.
    Schema,
    /// A map of names to schemas (`properties`, `$defs`, `components.schemas`).
    SchemaMap,
    /// A map of names to examples.
    ExampleMap,
    /// A `components` map whose keys are component names (`responses`, ...).
    ComponentMap,
    /// An example object (its `value` is data).
    Example,
    /// A schema's `discriminator`.
    Discriminator,
}

/// Where a `$ref` sits, for diagnostics.
struct Site<'s> {
    file: usize,
    /// Pointer in the bundled document.
    out: &'s str,
    /// Pointer in the file the `$ref` is written in.
    inp: &'s str,
}

enum Outcome {
    /// Leave the node as it is and keep walking it.
    Keep,
    /// The `$ref` was rewritten in place; walk the siblings.
    Rewritten,
    /// Nothing more to do for this node (inlined, or failed).
    Done,
}

struct Bundler<'a> {
    sandbox: PathBuf,
    files: Vec<Loaded>,
    /// `None` for a file that failed to load (reported once).
    by_canon: HashMap<PathBuf, Option<usize>>,
    /// (file, unit pointer) to the hoisted schema name.
    units: HashMap<(usize, String), String>,
    hoisted: IndexMap<String, Value>,
    taken: HashSet<String>,
    /// Targets being inlined, to catch non-schema cycles.
    stack: Vec<(usize, String)>,
    origins: Vec<Origin>,
    reported: HashSet<String>,
    /// Files read so far, in reading order.
    read: Vec<SourceFile>,
    diags: &'a mut Diagnostics,
}

impl Bundler<'_> {
    /// Location of a node for a diagnostic: `#/ptr` in the root, otherwise
    /// `<file>#/ptr`.
    fn at(&self, file: usize, inp: &str) -> String {
        if file == 0 {
            inp.to_owned()
        } else {
            format!("{}{inp}", self.files[file].rel)
        }
    }

    fn fail(&mut self, site: &Site<'_>, code: &str, msg: String, hint: Option<&str>) {
        let mut d = Diagnostic::new(code, Some(&self.at(site.file, site.inp)), msg);
        if let Some(h) = hint {
            d = d.with_hint(h);
        }
        self.diags.push(d);
        self.reported.insert(site.out.to_owned());
    }

    fn walk(&mut self, v: &mut Value, file: usize, out: &str, inp: &str, kind: Kind, key: &str) {
        match v {
            Value::Array(a) => {
                for (i, c) in a.iter_mut().enumerate() {
                    let seg = i.to_string();
                    self.walk(c, file, &child(out, &seg), &child(inp, &seg), kind, key);
                }
            }
            Value::Object(_) => self.walk_object(v, file, out, inp, kind, key),
            _ => {}
        }
    }

    fn walk_object(
        &mut self,
        v: &mut Value,
        file: usize,
        out: &str,
        inp: &str,
        kind: Kind,
        key: &str,
    ) {
        match kind {
            Kind::SchemaMap | Kind::ExampleMap => {
                let Some(m) = v.as_object_mut() else { return };
                let ck = if kind == Kind::SchemaMap {
                    Kind::Schema
                } else {
                    Kind::Example
                };
                for k in m.keys().cloned().collect::<Vec<_>>() {
                    if let Some(c) = m.get_mut(&k) {
                        self.walk(c, file, &child(out, &k), &child(inp, &k), ck, &k);
                    }
                }
                return;
            }
            Kind::ComponentMap => {
                let Some(m) = v.as_object_mut() else { return };
                for k in m.keys().cloned().collect::<Vec<_>>() {
                    if let Some(c) = m.get_mut(&k) {
                        self.walk(c, file, &child(out, &k), &child(inp, &k), Kind::Other, &k);
                    }
                }
                return;
            }
            Kind::Discriminator => {
                self.walk_mapping(v, file, out, inp);
                return;
            }
            _ => {}
        }
        if let Some(r) = v.get("$ref").and_then(Value::as_str).map(str::to_owned) {
            let site = Site { file, out, inp };
            match self.follow(v, &r, &site, kind) {
                Outcome::Done => return,
                Outcome::Keep | Outcome::Rewritten => {}
            }
        }
        let Some(m) = v.as_object_mut() else { return };
        for k in m.keys().cloned().collect::<Vec<_>>() {
            if k == "$ref" || k.starts_with("x-") {
                continue;
            }
            let ck = match (kind, k.as_str()) {
                (Kind::Schema, "example" | "examples" | "default" | "const" | "enum") => continue,
                (
                    Kind::Schema,
                    "properties" | "patternProperties" | "$defs" | "definitions"
                    | "dependentSchemas",
                ) => Kind::SchemaMap,
                (Kind::Schema, "discriminator") => Kind::Discriminator,
                (Kind::Schema, _) => Kind::Schema,
                (Kind::Example, "value") => continue,
                (Kind::Example, _) => Kind::Other,
                (_, "example") => continue,
                (_, "examples") => Kind::ExampleMap,
                (_, "schema" | "itemSchema" | "contentSchema") => Kind::Schema,
                (_, "schemas") if key == "components" => Kind::SchemaMap,
                (
                    _,
                    "responses" | "parameters" | "requestBodies" | "headers" | "securitySchemes"
                    | "pathItems" | "callbacks" | "links",
                ) if key == "components" => Kind::ComponentMap,
                _ => Kind::Other,
            };
            if let Some(c) = m.get_mut(&k) {
                self.walk(c, file, &child(out, &k), &child(inp, &k), ck, &k);
            }
        }
    }

    /// Rewrites `discriminator.mapping` values that are file references.
    fn walk_mapping(&mut self, v: &mut Value, file: usize, out: &str, inp: &str) {
        let Some(mapping) = v.get_mut("mapping").and_then(Value::as_object_mut) else {
            return;
        };
        for k in mapping.keys().cloned().collect::<Vec<_>>() {
            let Some(r) = mapping.get(&k).and_then(Value::as_str).map(str::to_owned) else {
                continue;
            };
            let has_ext = [".yaml", ".yml", ".json"]
                .iter()
                .any(|e| r.to_ascii_lowercase().ends_with(e));
            if !(r.contains('/') || r.contains('#') || has_ext) {
                continue; // a bare schema name (may contain dots)
            }
            if r.starts_with('#') && file == 0 {
                continue;
            }
            let mout = child(&child(out, "mapping"), &k);
            let minp = child(&child(inp, "mapping"), &k);
            let site = Site {
                file,
                out: &mout,
                inp: &minp,
            };
            if let Some((tf, tp)) = self.target(&r, &site) {
                let new = self.schema_ref(tf, &tp);
                mapping.insert(k, Value::String(new));
            }
        }
    }

    /// Resolves a `$ref` to (file, pointer in that file). `None` when it is
    /// internal to the root (nothing to do) or it failed (reported).
    fn target(&mut self, r: &str, site: &Site<'_>) -> Option<(usize, String)> {
        let (tf, tp) = match pointer::parse_uri_ref(r) {
            Ok(RefTarget::Internal(p)) => (site.file, p),
            Ok(RefTarget::File { path, fragment }) => {
                (self.open(site.file, &path, r, site)?, fragment)
            }
            Ok(RefTarget::Url(_)) => {
                self.fail(
                    site,
                    codes::E_REF_OUTSIDE_SPEC,
                    format!("`$ref` `{r}` points to a URL; URLs are not fetched"),
                    Some(HINT_URL),
                );
                return None;
            }
            Err(RefError::External(_)) => {
                self.fail(
                    site,
                    codes::E_REF_OUTSIDE_SPEC,
                    format!("`$ref` `{r}` is an absolute path; only files under the spec's directory are read"),
                    Some(HINT_SANDBOX),
                );
                return None;
            }
            Err(RefError::Invalid(msg)) => {
                self.fail(site, codes::E_REF_INVALID, msg, None);
                return None;
            }
        };
        if tf != 0 && pointer::lookup(&self.files[tf].value, &tp).is_none() {
            let rel = self.files[tf].rel.clone();
            self.fail(
                site,
                codes::E_REF_NOT_FOUND,
                format!("`$ref` target `{r}` does not exist (looked in `{rel}`)"),
                None,
            );
            return None;
        }
        Some((tf, tp))
    }

    fn follow(&mut self, v: &mut Value, r: &str, site: &Site<'_>, kind: Kind) -> Outcome {
        // A root-internal `$ref` is already in its final form.
        if site.file == 0 && r.starts_with('#') {
            return Outcome::Keep;
        }
        let Some((tf, tp)) = self.target(r, site) else {
            // A failure in a root-internal pointer is the parser's to report.
            return Outcome::Done;
        };
        if tf == 0 {
            set_ref(v, tp);
            return if kind == Kind::Schema {
                Outcome::Rewritten
            } else {
                Outcome::Done
            };
        }
        if kind == Kind::Schema {
            let new = self.schema_ref(tf, &tp);
            set_ref(v, new);
            return Outcome::Rewritten;
        }
        // Not a schema: inline a copy of the target.
        let key = (tf, tp.clone());
        if self.stack.contains(&key) {
            self.fail(
                site,
                codes::E_REF_CYCLE,
                format!("`$ref` chain through `{r}` loops"),
                None,
            );
            return Outcome::Done;
        }
        let Some(mut clone) = pointer::lookup(&self.files[tf].value, &tp).cloned() else {
            return Outcome::Done;
        };
        self.origins.push(Origin {
            bundled: site.out.to_owned(),
            file: self.files[tf].rel.clone(),
            pointer: tp.clone(),
        });
        self.stack.push(key);
        self.walk(&mut clone, tf, site.out, &tp, kind, "");
        self.stack.pop();
        // OpenAPI 3.1 lets a reference override `summary` and `description`.
        if let (Some(old), Some(new)) = (v.as_object(), clone.as_object_mut()) {
            for k in ["summary", "description"] {
                if let Some(s) = old.get(k) {
                    new.insert(k.to_owned(), s.clone());
                }
            }
        }
        *v = clone;
        Outcome::Done
    }

    /// The `$ref` string for a schema living in `file` at `ptr`.
    fn schema_ref(&mut self, file: usize, ptr: &str) -> String {
        if file == 0 {
            return ptr.to_owned();
        }
        let segs = pointer::segments(ptr);
        let schema_like = is_schema_like(&self.files[file].value);
        let esc = |s: &str| child("#", s);
        let (unit, name, rest): (String, String, &[String]) = match segs.as_slice() {
            [a, b, n, rest @ ..] if a == "components" && b == "schemas" => (
                format!("#/components/schemas{}", &esc(n)[1..]),
                n.clone(),
                rest,
            ),
            [a, n, rest @ ..] if a == "$defs" || a == "definitions" => {
                (format!("#/{a}{}", &esc(n)[1..]), n.clone(), rest)
            }
            [n, rest @ ..] if !schema_like => (esc(n), n.clone(), rest),
            _ => ("#".to_owned(), self.files[file].stem.clone(), &segs[..]),
        };
        let hoisted_name = self.hoist(file, &unit, &name);
        let mut r = format!("#/components/schemas/{hoisted_name}");
        for s in rest {
            r.push('/');
            r.push_str(&pointer::escape(s).replace('%', "%25"));
        }
        r
    }

    /// Hoists the unit at `unit` of `file` into the root's schemas.
    fn hoist(&mut self, file: usize, unit: &str, name: &str) -> String {
        if let Some(n) = self.units.get(&(file, unit.to_owned())) {
            return n.clone();
        }
        let stem = self.files[file].stem.clone();
        let chosen = self.alloc(name, &stem);
        self.taken.insert(chosen.clone());
        self.units.insert((file, unit.to_owned()), chosen.clone());
        // Reserve the slot first: it fixes the order and ends cycles.
        self.hoisted.insert(chosen.clone(), Value::Null);
        let mut clone = pointer::lookup(&self.files[file].value, unit)
            .cloned()
            .unwrap_or(Value::Null);
        let out = child("#/components/schemas", &chosen);
        self.origins.push(Origin {
            bundled: out.clone(),
            file: self.files[file].rel.clone(),
            pointer: unit.to_owned(),
        });
        self.walk(&mut clone, file, &out, unit, Kind::Schema, "");
        self.hoisted.insert(chosen.clone(), clone);
        chosen
    }

    /// `Name`, `<stem>_<Name>`, `Name2`, `Name3`, …: the first one free.
    fn alloc(&self, name: &str, stem: &str) -> String {
        let name = sanitize(name);
        if !self.taken.contains(&name) {
            return name;
        }
        let prefixed = format!("{}_{name}", sanitize(stem));
        if prefixed != name && !self.taken.contains(&prefixed) {
            return prefixed;
        }
        (2..)
            .map(|n| format!("{name}{n}"))
            .find(|c| !self.taken.contains(c))
            .unwrap_or(name)
    }

    /// Opens (or finds) the file `path` refers to, relative to `from`.
    fn open(&mut self, from: usize, path: &str, r: &str, site: &Site<'_>) -> Option<usize> {
        let mut segs: Vec<&str> = self.files[from].rel.split('/').collect();
        segs.pop(); // the file name; the root's empty rel leaves nothing
        if self.files[from].rel.is_empty() {
            segs.clear();
        }
        for comp in path.split('/') {
            match comp {
                "" | "." => {}
                ".." => {
                    if segs.pop().is_none() {
                        self.escape(r, site);
                        return None;
                    }
                }
                c => segs.push(c),
            }
        }
        let mut full = self.sandbox.clone();
        full.extend(&segs);
        let canon = match std::fs::canonicalize(&full) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.fail(
                    site,
                    codes::E_REF_NOT_FOUND,
                    format!("`$ref` file `{}` does not exist", segs.join("/")),
                    None,
                );
                return None;
            }
            Err(e) => {
                self.fail(
                    site,
                    codes::E_IO,
                    format!("cannot read `{}`: {e}", segs.join("/")),
                    None,
                );
                return None;
            }
        };
        if !canon.starts_with(&self.sandbox) {
            self.escape(r, site);
            return None;
        }
        if let Some(known) = self.by_canon.get(&canon) {
            return *known;
        }
        if !canon.is_file() {
            self.escape(r, site);
            return None;
        }
        if self.files.len() > MAX_FILES {
            self.fail(
                site,
                codes::E_REF_OUTSIDE_SPEC,
                format!("the spec references more than {MAX_FILES} files"),
                Some(HINT_SANDBOX),
            );
            return None;
        }
        let rel = canon
            .strip_prefix(&self.sandbox)
            .map(|p| {
                p.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default();
        let loaded = std::fs::read(&canon)
            .map_err(|e| Diagnostic::new(codes::E_IO, None, format!("cannot read `{rel}`: {e}")))
            .and_then(|bytes| {
                let hint = match canon.extension().and_then(|e| e.to_str()) {
                    Some("json") => Some(Format::Json),
                    Some("yaml" | "yml") => Some(Format::Yaml),
                    _ => None,
                };
                parse_text(&bytes, hint).map(|(_, value)| value)
            });
        match loaded {
            Ok(value) => {
                self.read.push(SourceFile { path: rel.clone() });
                let stem = canon
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.files.push(Loaded { rel, stem, value });
                let id = self.files.len() - 1;
                self.by_canon.insert(canon, Some(id));
                Some(id)
            }
            Err(mut d) => {
                // Reported once, at the file; the sites that need it stay
                // quiet.
                d.location = Some(format!("{rel}#"));
                d.message = format!("{} (referenced by `{r}`)", d.message);
                self.diags.push(d);
                self.reported.insert(site.out.to_owned());
                self.by_canon.insert(canon, None);
                None
            }
        }
    }

    fn escape(&mut self, r: &str, site: &Site<'_>) {
        self.fail(
            site,
            codes::E_REF_OUTSIDE_SPEC,
            format!("`$ref` `{r}` is outside the spec's directory"),
            Some(HINT_SANDBOX),
        );
    }
}

const HINT_URL: &str = "geirs does not fetch URLs; download the file next to the spec, or bundle the spec first (e.g. `redocly bundle`)";
const HINT_SANDBOX: &str = "only local files under the directory of the spec file are read; move the file there, or bundle the spec first (e.g. `redocly bundle`)";

fn set_ref(v: &mut Value, new: String) {
    if let Some(m) = v.as_object_mut() {
        m.insert("$ref".to_owned(), Value::String(new));
    }
}

/// True when the root of a file looks like a schema rather than a map of
/// names to schemas.
fn is_schema_like(v: &Value) -> bool {
    const KEYWORDS: [&str; 16] = [
        "type",
        "properties",
        "allOf",
        "oneOf",
        "anyOf",
        "$ref",
        "enum",
        "items",
        "const",
        "not",
        "additionalProperties",
        "format",
        "required",
        "$schema",
        "$id",
        "$defs",
    ];
    v.as_object()
        .is_some_and(|m| KEYWORDS.iter().any(|k| m.contains_key(*k)))
}

/// Keeps a hoisted name usable in a pointer and a type name.
fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() { "Schema".to_owned() } else { s }
}
