//! OpenAPI 3.0/3.1 loader.
//!
//! Reads JSON or YAML into a [`Document`]: the raw `serde_json::Value`
//! (spec order preserved) plus a typed model ([`model`]) covering what the IR
//! needs. Every model node records its JSON pointer. Problems are reported
//! as [`Diagnostics`]; loading never panics on bad input.
//!
//! See ADR `loader-own-model-and-yaml` for why this is an in-house
//! model rather than the `oas3` crate, and why `serde_yaml_ng`.

#![forbid(unsafe_code)]

mod bundle;
pub mod model;
mod parse;
pub mod pointer;

use std::collections::HashSet;
use std::path::Path;

use geirs_core::diag::codes;
use geirs_core::{Diagnostic, Diagnostics};
use indexmap::IndexMap;
use serde_json::Value;

pub use bundle::{MAX_FILES, Origin, SourceFile};
pub use model::*;
pub use pointer::RefError;

pub(crate) const EXTERNAL_HINT: &str = "load the spec from a file path so geirs can bundle local files under its directory (URLs are never fetched), or bundle it first (e.g. `redocly bundle`)";

/// Input syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Yaml,
}

/// A loaded OpenAPI document.
#[derive(Debug, Clone)]
pub struct Document {
    pub version: SpecVersion,
    /// The `openapi` field verbatim (`3.1.0`).
    pub openapi: String,
    pub format: Format,
    /// The whole document, keys in spec order. When the spec references other
    /// files this is the bundled document (see [`bundle`](crate)): their
    /// content merged in and every `$ref` internal.
    pub raw: Value,
    /// Files read besides the root spec, sorted by path. Empty for a
    /// single-file spec.
    pub files: Vec<SourceFile>,
    /// Where bundled content came from; see [`Document::locate`].
    pub origins: Vec<Origin>,
    /// Pointers of `$ref`s the bundler already reported; the parser and the
    /// normalizer do not report them again.
    pub reported_refs: HashSet<String>,
    pub info: Info,
    pub servers: Vec<Server>,
    pub tags: Vec<Tag>,
    pub paths: IndexMap<String, PathItem>,
    pub components: Components,
    /// Document-level `security` (`None` when absent).
    pub security: Option<Vec<SecurityRequirement>>,
}

/// Result of loading: a document unless a fatal error occurred, plus every
/// diagnostic found.
#[derive(Debug)]
pub struct LoadOutput {
    pub document: Option<Document>,
    pub diagnostics: Diagnostics,
}

/// Loads a spec file. The format comes from the extension (`.json`,
/// `.yaml`, `.yml`), falling back to content sniffing.
///
/// `$ref`s to local files under the spec's directory are bundled into the
/// document; see ADR `loader-external-refs`.
pub fn load_path(path: &Path) -> LoadOutput {
    let mut diagnostics = Diagnostics::default();
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            diagnostics.push(Diagnostic::new(
                codes::E_IO,
                None,
                format!("cannot read `{}`: {e}", path.display()),
            ));
            return LoadOutput {
                document: None,
                diagnostics,
            };
        }
    };
    let hint = match path.extension().and_then(|e| e.to_str()) {
        Some("json") => Some(Format::Json),
        Some("yaml" | "yml") => Some(Format::Yaml),
        _ => None,
    };
    let (format, mut raw) = match parse_text(&bytes, hint) {
        Ok(parsed) => parsed,
        Err(d) => {
            diagnostics.push(d);
            return LoadOutput {
                document: None,
                diagnostics,
            };
        }
    };
    let mut meta = bundle::Bundle::default();
    if bundle::has_external_refs(&raw) {
        meta = bundle::bundle(path, &mut raw, &mut diagnostics);
    }
    let document = build_document(raw, format, meta, &mut diagnostics);
    LoadOutput {
        document,
        diagnostics,
    }
}

/// Loads a spec from bytes. `hint` overrides format sniffing. There is no
/// directory to read from, so a `$ref` to another file is `E-REF-OUTSIDE-SPEC`;
/// use [`load_path`] to bundle local files.
pub fn load_bytes(bytes: &[u8], hint: Option<Format>) -> LoadOutput {
    let mut diagnostics = Diagnostics::default();
    let document = match parse_text(bytes, hint) {
        Ok((format, raw)) => {
            build_document(raw, format, bundle::Bundle::default(), &mut diagnostics)
        }
        Err(d) => {
            diagnostics.push(d);
            None
        }
    };
    LoadOutput {
        document,
        diagnostics,
    }
}

fn sniff(bytes: &[u8]) -> Format {
    match bytes.iter().find(|b| !b.is_ascii_whitespace()) {
        Some(b'{') => Format::Json,
        _ => Format::Yaml,
    }
}

fn parse_text(bytes: &[u8], hint: Option<Format>) -> Result<(Format, Value), Diagnostic> {
    let format = hint.unwrap_or_else(|| sniff(bytes));
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Err(Diagnostic::new(
            codes::E_PARSE,
            None,
            "the spec is not valid UTF-8",
        ));
    };
    let raw = match format {
        Format::Json => serde_json::from_str(text)
            .map_err(|e| Diagnostic::new(codes::E_PARSE, None, format!("invalid JSON: {e}")))?,
        Format::Yaml => serde_yaml_ng::from_str(text)
            .map_err(|e| Diagnostic::new(codes::E_PARSE, None, format!("invalid YAML: {e}")))?,
    };
    Ok((format, raw))
}

fn build_document(
    raw: Value,
    format: Format,
    meta: bundle::Bundle,
    diags: &mut Diagnostics,
) -> Option<Document> {
    let first_new = diags.0.len();
    let Some(root) = raw.as_object() else {
        diags.push(Diagnostic::new(
            codes::E_SPEC_INVALID,
            Some("#"),
            "the document must be an object",
        ));
        return None;
    };
    let (version, openapi) = match (root.get("openapi"), root.get("swagger")) {
        (Some(Value::String(v)), _) if v.starts_with("3.0.") || v == "3.0" => {
            (SpecVersion::V3_0, v.clone())
        }
        (Some(Value::String(v)), _) if v.starts_with("3.1.") || v == "3.1" => {
            (SpecVersion::V3_1, v.clone())
        }
        (Some(Value::Number(n)), _) => {
            diags.push(
                Diagnostic::new(
                    codes::E_VERSION,
                    Some("#/openapi"),
                    format!("`openapi` must be a string, found the number {n}"),
                )
                .with_hint("quote it in YAML: openapi: \"3.1.0\""),
            );
            return None;
        }
        (Some(other), _) => {
            diags.push(Diagnostic::new(
                codes::E_VERSION,
                Some("#/openapi"),
                format!("unsupported OpenAPI version {other}; supported: 3.0.x, 3.1.x"),
            ));
            return None;
        }
        (None, Some(_)) => {
            diags.push(
                Diagnostic::new(
                    codes::E_VERSION,
                    Some("#/swagger"),
                    "Swagger 2.0 documents are not supported",
                )
                .with_hint("convert to OpenAPI 3 first (e.g. swagger2openapi)"),
            );
            return None;
        }
        (None, None) => {
            diags.push(Diagnostic::new(
                codes::E_VERSION,
                Some("#"),
                "missing `openapi` version field",
            ));
            return None;
        }
    };

    // The parser borrows `raw`; the model it builds is owned, so `raw` can
    // move into the document afterwards.
    let (info, servers, tags, components, paths, security) = {
        let mut p = parse::Parser {
            root: &raw,
            version,
            reported: &meta.reported,
            diags,
        };
        p_check_root(&mut p, root);
        let info = p.info(root);
        let servers = p.servers(root, "#");
        let tags = p.tags(root);
        let components = p.components(root);
        let paths = p.paths(root);
        let security = root
            .get("security")
            .map(|s| p.security_requirements(s, "#/security"));
        (info, servers, tags, components, paths, security)
    };
    let bundle::Bundle {
        files,
        origins,
        reported,
    } = meta;
    let doc = Document {
        version,
        openapi,
        format,
        info,
        servers,
        tags,
        paths,
        components,
        security,
        raw,
        files,
        origins,
        reported_refs: reported,
    };
    // The parser saw bundled pointers; point diagnostics at the files.
    let fresh = Diagnostics(diags.0.split_off(first_new));
    diags.extend(doc.locate_diagnostics(fresh));
    Some(doc)
}

fn p_check_root(p: &mut parse::Parser<'_>, root: &serde_json::Map<String, Value>) {
    for k in root.keys() {
        if k.starts_with("x-") {
            continue;
        }
        match k.as_str() {
            "openapi" | "info" | "jsonSchemaDialect" | "servers" | "paths" | "components"
            | "security" | "tags" | "externalDocs" => {}
            "webhooks" => p.diags.emit(
                codes::W_SPEC_IGNORED,
                "#/webhooks",
                "`webhooks` describe calls the server makes; ignored by client generation",
            ),
            other => p.diags.emit(
                codes::W_SPEC_UNKNOWN_FIELD,
                &pointer::child("#", other),
                format!("unknown top-level field `{other}`; ignored"),
            ),
        }
    }
}

impl Document {
    /// Maps a pointer in the bundled document to the file it was written in:
    /// `#/components/schemas/Pet` becomes `schemas/pet.yaml#` when that
    /// schema was hoisted from the file. Pointers into the root spec, and
    /// anything that is not a `#…` pointer, come back unchanged.
    pub fn locate(&self, pointer: &str) -> String {
        if !pointer.starts_with('#') {
            return pointer.to_owned();
        }
        let best = self
            .origins
            .iter()
            .filter(|o| {
                pointer == o.bundled
                    || (pointer.starts_with(&o.bundled)
                        && pointer[o.bundled.len()..].starts_with('/'))
            })
            .max_by_key(|o| o.bundled.len());
        match best {
            Some(o) => format!("{}{}{}", o.file, o.pointer, &pointer[o.bundled.len()..]),
            None => pointer.to_owned(),
        }
    }

    /// [`locate`](Self::locate) for every diagnostic's pointer; duplicates
    /// the mapping creates are dropped.
    pub fn locate_diagnostics(&self, diags: Diagnostics) -> Diagnostics {
        if self.origins.is_empty() {
            return diags;
        }
        let mut out = Diagnostics::default();
        for mut d in diags.0 {
            if let Some(p) = &d.location {
                d.location = Some(self.locate(p));
            }
            out.push(d);
        }
        out
    }

    /// True when the bundler already reported the `$ref` at this (bundled)
    /// pointer.
    pub fn is_reported_ref(&self, pointer: &str) -> bool {
        self.reported_refs.contains(pointer)
    }

    /// Resolves a schema `$ref` to its canonical pointer, checking that the
    /// target exists.
    pub fn resolve_schema_ref(&self, reference: &str) -> Result<String, Diagnostic> {
        let target = pointer::parse_ref(reference).map_err(|e| match e {
            RefError::External(r) => Diagnostic::new(
                codes::E_REF_OUTSIDE_SPEC,
                None,
                format!("external `$ref` `{r}` cannot be followed"),
            )
            .with_hint(EXTERNAL_HINT),
            RefError::Invalid(msg) => Diagnostic::new(codes::E_REF_INVALID, None, msg),
        })?;
        if pointer::lookup(&self.raw, &target).is_none() {
            return Err(Diagnostic::new(
                codes::E_REF_NOT_FOUND,
                None,
                format!("`$ref` target `{reference}` does not exist"),
            ));
        }
        Ok(target)
    }

    /// The component schema name when `pointer` is `#/components/schemas/<name>`.
    pub fn component_name(pointer: &str) -> Option<String> {
        let segs = pointer::segments(pointer);
        match segs.as_slice() {
            [a, b, name] if a == "components" && b == "schemas" => Some(name.clone()),
            _ => None,
        }
    }

    /// Parses the schema at an arbitrary pointer (for `$ref`s that point
    /// inside another schema). Diagnostics from parsing go to `diags`.
    pub fn schema_at(&self, pointer: &str, diags: &mut Diagnostics) -> Option<Schema> {
        if let Some(name) = Self::component_name(pointer) {
            return self.components.schemas.get(&name).cloned();
        }
        let v = pointer::lookup(&self.raw, pointer)?;
        let mut p = parse::Parser {
            root: &self.raw,
            version: self.version,
            reported: &self.reported_refs,
            diags,
        };
        Some(p.schema(v, pointer))
    }

    /// The raw JSON at a pointer.
    pub fn raw_at(&self, pointer: &str) -> Option<&Value> {
        pointer::lookup(&self.raw, pointer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(s: &str) -> LoadOutput {
        load_bytes(s.as_bytes(), None)
    }

    #[test]
    fn yaml_with_integer_keys() {
        let out = load(
            "openapi: 3.0.3\ninfo: {title: t, version: '1'}\npaths:\n  /a:\n    get:\n      responses:\n        200: {description: ok}\n",
        );
        assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
        let doc = out.document.unwrap();
        assert_eq!(doc.format, Format::Yaml);
        assert_eq!(doc.version, SpecVersion::V3_0);
        let op = &doc.paths["/a"].operations[0].1;
        assert!(op.responses.contains_key("200"));
        assert_eq!(op.pointer, "#/paths/~1a/get");
    }

    #[test]
    fn rejects_swagger_and_bad_versions() {
        let out = load("{\"swagger\": \"2.0\"}");
        assert_eq!(out.diagnostics.0[0].code, "E-VERSION");
        let out = load("openapi: 3.1\ninfo: {title: t, version: '1'}\n");
        assert_eq!(out.diagnostics.0[0].code, "E-VERSION");
        let out = load("{\"openapi\": \"4.0.0\"}");
        assert_eq!(out.diagnostics.0[0].code, "E-VERSION");
    }

    #[test]
    fn parse_errors() {
        let out = load("{\"openapi\": ");
        assert_eq!(out.diagnostics.0[0].code, "E-PARSE");
        assert!(out.document.is_none());
    }

    #[test]
    fn schema_keywords() {
        let out = load(
            r##"{"openapi":"3.1.0","info":{"title":"t","version":"1"},"paths":{},
            "components":{"schemas":{"A":{"type":["string","null"],"not":{"type":"integer"},"maxLength":3,"frobnicate":1,"x-geirs-name":"B"}}}}"##,
        );
        let codes: Vec<_> = out.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["W-SCHEMA-UNKNOWN-KEYWORD"]);
        let doc = out.document.unwrap();
        let a = &doc.components.schemas["A"];
        assert_eq!(a.types, [SchemaType::String, SchemaType::Null]);
        assert_eq!(a.narrowing, ["not"]);
        assert_eq!(a.constraints.max_length, Some(3));
        assert_eq!(a.extension_str("x-geirs-name"), Some("B"));
    }

    #[test]
    fn non_schema_refs_resolve() {
        let out = load(
            r##"{"openapi":"3.0.0","info":{"title":"t","version":"1"},
            "paths":{"/a":{"get":{"parameters":[{"$ref":"#/components/parameters/P"}],
              "responses":{"200":{"$ref":"#/components/responses/R"}}}}},
            "components":{"parameters":{"P":{"name":"p","in":"query","schema":{"type":"string"}}},
              "responses":{"R":{"description":"ok"}}}}"##,
        );
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        let doc = out.document.unwrap();
        let op = &doc.paths["/a"].operations[0].1;
        assert_eq!(op.parameters[0].pointer, "#/components/parameters/P");
        assert_eq!(op.responses["200"].pointer, "#/components/responses/R");
    }

    #[test]
    fn external_and_cyclic_refs() {
        let out = load(
            r##"{"openapi":"3.0.0","info":{"title":"t","version":"1"},
            "paths":{"/a":{"get":{"parameters":[{"$ref":"other.yaml#/P"},{"$ref":"#/components/parameters/X"}],
              "responses":{"200":{"$ref":"#/components/responses/R"}}}}},
            "components":{"parameters":{"X":{"$ref":"#/components/parameters/X"}},
              "responses":{"R":{"$ref":"#/components/responses/Q"}}}}"##,
        );
        let codes: Vec<_> = out.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(
            codes,
            ["E-REF-OUTSIDE-SPEC", "E-REF-CYCLE", "E-REF-NOT-FOUND"]
        );
    }

    #[test]
    fn loads_acme() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/specs/acme/openapi.json");
        let out = load_path(&path);
        assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
        let doc = out.document.unwrap();
        assert_eq!(doc.version, SpecVersion::V3_1);
        assert_eq!(doc.components.schemas.len(), 46);
        let ops: usize = doc.paths.values().map(|p| p.operations.len()).sum();
        assert_eq!(ops, 23);
    }
}
