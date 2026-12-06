//! Diagnostics shared by the loader, the normalizer and the plugins.
//!
//! A diagnostic has a stable [`code`](Diagnostic::code) whose first letter
//! gives its severity (`E-` error, `W-` warning, `I-` info), a message, the
//! JSON pointer of the spec node it is about, and an optional hint.
//! Every code is listed in [`CODES`]. The table in `docs/ir.md` §16 is
//! generated from it:
//!
//! ```text
//! GEIRS_UPDATE_DOCS=1 cargo test -p geirs-core
//! ```

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How bad a diagnostic is. Errors fail the run; warnings print; infos are
/// shown by `geirs lint` and recorded for review.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    /// Severity of a code, from its prefix.
    pub fn of_code(code: &str) -> Self {
        match code.as_bytes().first() {
            Some(b'E') => Self::Error,
            Some(b'W') => Self::Warning,
            _ => Self::Info,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// One finding about the input spec or config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Diagnostic {
    /// Stable code, e.g. `E-REF-OUTSIDE-SPEC`. See [`CODES`].
    pub code: String,
    pub severity: Severity,
    pub message: String,
    /// Where the node the diagnostic is about lives, when there is one: a
    /// JSON pointer (`#/components/schemas/Foo/properties/bar`) into the root
    /// spec, or `<file>#<pointer>` for a node that came from another file of a
    /// multi-file spec, with a `/`-separated path relative to the root spec's
    /// directory (`schemas/pet.yaml#/properties/name`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl Diagnostic {
    /// Builds a diagnostic; the severity comes from the code prefix.
    pub fn new(code: &str, pointer: Option<&str>, message: impl Into<String>) -> Self {
        debug_assert!(
            CODES.iter().any(|c| c.code == code),
            "unregistered diagnostic code {code}"
        );
        Self {
            code: code.to_owned(),
            severity: Severity::of_code(code),
            message: message.into(),
            location: pointer.map(str::to_owned),
            hint: None,
        }
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// Renders the diagnostic as a few human-readable lines.
    pub fn render(&self) -> String {
        let mut out = format!("{}[{}]: {}", self.severity.label(), self.code, self.message);
        if let Some(p) = &self.location {
            out.push_str("\n  --> ");
            out.push_str(p);
        }
        if let Some(h) = &self.hint {
            out.push_str("\n  = hint: ");
            out.push_str(h);
        }
        out
    }
}

/// An ordered collection of diagnostics. Order is emission order, which is
/// deterministic (spec order).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Diagnostics(pub Vec<Diagnostic>);

impl Diagnostics {
    pub fn push(&mut self, d: Diagnostic) {
        // The same node can be visited through several paths; report once.
        if !self.0.contains(&d) {
            self.0.push(d);
        }
    }

    pub fn emit(&mut self, code: &str, pointer: &str, message: impl Into<String>) {
        self.push(Diagnostic::new(code, Some(pointer), message));
    }

    pub fn emit_hint(
        &mut self,
        code: &str,
        pointer: &str,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) {
        self.push(Diagnostic::new(code, Some(pointer), message).with_hint(hint));
    }

    pub fn extend(&mut self, other: Diagnostics) {
        for d in other.0 {
            self.push(d);
        }
    }

    pub fn has_errors(&self) -> bool {
        self.0.iter().any(Diagnostic::is_error)
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.0.iter().filter(|d| d.severity == severity).count()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Diagnostic> {
        self.0.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

/// A registered diagnostic code.
#[derive(Debug, Clone, Copy)]
pub struct CodeInfo {
    pub code: &'static str,
    /// The stage that raises the code.
    pub layer: Layer,
    /// One line, as printed in the table in `docs/ir.md` §16.
    pub summary: &'static str,
}

/// The stage of geirs that raises a diagnostic code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// The loader (`geirs-openapi`): reading, parsing and bundling the spec.
    Load,
    /// The normalizer (`geirs-normalize`): building the IR.
    Normalize,
    /// `geirs generate` (the plugin layer). These codes have no
    /// `fixtures/specs/errors/` fixture; the tests of `geirs-plugin` and the
    /// language crates raise each of them.
    Generate,
}

/// Diagnostic code constants. The prefix gives the severity.
pub mod codes {
    // Loader
    pub const E_IO: &str = "E-IO";
    pub const E_PARSE: &str = "E-PARSE";
    pub const E_VERSION: &str = "E-VERSION";
    pub const E_SPEC_INVALID: &str = "E-SPEC-INVALID";
    pub const E_REF_OUTSIDE_SPEC: &str = "E-REF-OUTSIDE-SPEC";
    pub const E_REF_NOT_FOUND: &str = "E-REF-NOT-FOUND";
    pub const E_REF_INVALID: &str = "E-REF-INVALID";
    pub const E_REF_CYCLE: &str = "E-REF-CYCLE";
    pub const W_SPEC_UNKNOWN_FIELD: &str = "W-SPEC-UNKNOWN-FIELD";
    pub const W_SCHEMA_UNKNOWN_KEYWORD: &str = "W-SCHEMA-UNKNOWN-KEYWORD";
    pub const W_SPEC_IGNORED: &str = "W-SPEC-IGNORED";
    // Schemas
    pub const E_SCHEMA_UNSUPPORTED: &str = "E-SCHEMA-UNSUPPORTED";
    pub const W_SCHEMA_NARROWING_IGNORED: &str = "W-SCHEMA-NARROWING-IGNORED";
    pub const E_SCHEMA_FALSE: &str = "E-SCHEMA-FALSE";
    pub const W_SCHEMA_NULL_ONLY: &str = "W-SCHEMA-NULL-ONLY";
    pub const W_SCHEMA_MULTI_TYPE: &str = "W-SCHEMA-MULTI-TYPE";
    pub const W_REQUIRED_UNKNOWN: &str = "W-REQUIRED-UNKNOWN";
    pub const W_SCHEMA_PROPERTY_NAMES_IGNORED: &str = "W-SCHEMA-PROPERTY-NAMES-IGNORED";
    pub const W_SCHEMA_PATTERN_KEYS_IGNORED: &str = "W-SCHEMA-PATTERN-KEYS-IGNORED";
    pub const W_TUPLE_LENGTH_FIXED: &str = "W-TUPLE-LENGTH-FIXED";
    pub const E_ENUM_INVALID: &str = "E-ENUM-INVALID";
    pub const E_ALLOF_CONFLICT: &str = "E-ALLOF-CONFLICT";
    pub const E_ALLOF_NON_OBJECT: &str = "E-ALLOF-NON-OBJECT";
    pub const E_ALLOF_UNION: &str = "E-ALLOF-UNION";
    pub const I_ALLOF_DISTRIBUTED: &str = "I-ALLOF-DISTRIBUTED";
    // Unions
    pub const E_DISCRIMINATOR_INVALID: &str = "E-DISCRIMINATOR-INVALID";
    pub const E_UNION_NESTED_INVALID: &str = "E-UNION-NESTED-INVALID";
    pub const E_UNION_PAYLOAD: &str = "E-UNION-PAYLOAD";
    pub const E_UNION_CYCLE: &str = "E-UNION-CYCLE";
    pub const W_UNION_UNTAGGED: &str = "W-UNION-UNTAGGED";
    pub const W_UNION_SUBTYPE_UNLISTED: &str = "W-UNION-SUBTYPE-UNLISTED";
    pub const W_UNION_TAG_SHADOWS_FIELD: &str = "W-UNION-TAG-SHADOWS-FIELD";
    pub const I_UNION_TAG_FIELD_STRIPPED: &str = "I-UNION-TAG-FIELD-STRIPPED";
    pub const I_UNION_INHERITED: &str = "I-UNION-INHERITED";
    pub const I_UNION_VARIANT_OVERLAP: &str = "I-UNION-VARIANT-OVERLAP";
    // Names
    pub const I_NAME_COLLISION: &str = "I-NAME-COLLISION";
    pub const E_NAME_COLLISION: &str = "E-NAME-COLLISION";
    // Operations
    pub const E_OPERATION_ID_DUPLICATE: &str = "E-OPERATION-ID-DUPLICATE";
    pub const I_OPERATION_ID_SYNTHESIZED: &str = "I-OPERATION-ID-SYNTHESIZED";
    pub const E_PARAM_INVALID: &str = "E-PARAM-INVALID";
    pub const W_PARAM_IGNORED: &str = "W-PARAM-IGNORED";
    pub const W_PATH_PARAM_OPTIONAL: &str = "W-PATH-PARAM-OPTIONAL";
    pub const E_PATH_PARAM_MISSING: &str = "E-PATH-PARAM-MISSING";
    pub const E_REQUEST_CONTENT_UNSUPPORTED: &str = "E-REQUEST-CONTENT-UNSUPPORTED";
    pub const W_RESPONSE_CONTENT_RAW: &str = "W-RESPONSE-CONTENT-RAW";
    pub const W_BYTES_IN_JSON: &str = "W-BYTES-IN-JSON";
    pub const E_STREAM_INVALID: &str = "E-STREAM-INVALID";
    pub const I_STREAM_ALTERNATIVE: &str = "I-STREAM-ALTERNATIVE";
    pub const I_STREAM_ITEM_SCHEMA: &str = "I-STREAM-ITEM-SCHEMA";
    pub const E_SECURITY_UNSUPPORTED: &str = "E-SECURITY-UNSUPPORTED";
    pub const E_SECURITY_UNDEFINED: &str = "E-SECURITY-UNDEFINED";
    // Config, filters, overrides
    pub const W_FILTER_UNKNOWN: &str = "W-FILTER-UNKNOWN";
    pub const E_RENAME_UNKNOWN: &str = "E-RENAME-UNKNOWN";
    pub const E_RENAME_INVALID: &str = "E-RENAME-INVALID";
    pub const E_VENDOR_EXTENSION_INVALID: &str = "E-VENDOR-EXTENSION-INVALID";
    pub const I_IGNORE_APPLIED: &str = "I-IGNORE-APPLIED";
    pub const I_OPERATION_DEPRECATED_DROPPED: &str = "I-OPERATION-DEPRECATED-DROPPED";
    pub const E_IGNORE_INVALID: &str = "E-IGNORE-INVALID";
    // Internal
    pub const E_IR_INVALID: &str = "E-IR-INVALID";
    // Generation: raised by `geirs generate`, not by the normalizer
    pub const E_CAPABILITY_MISSING: &str = "E-CAPABILITY-MISSING";
    pub const E_TYPE_OVERRIDE_UNKNOWN: &str = "E-TYPE-OVERRIDE-UNKNOWN";
    pub const E_TYPE_OVERRIDE_IMPORT: &str = "E-TYPE-OVERRIDE-IMPORT";
    pub const W_TEMPLATE_STALE: &str = "W-TEMPLATE-STALE";
    pub const W_FORMATTER_MISSING: &str = "W-FORMATTER-MISSING";
    pub const W_FORMATTER_FAILED: &str = "W-FORMATTER-FAILED";
    pub const W_PATTERN_UNSUPPORTED: &str = "W-PATTERN-UNSUPPORTED";
    pub const W_VALIDATION_UNSUPPORTED: &str = "W-VALIDATION-UNSUPPORTED";
    pub const W_STREAM_UNSUPPORTED: &str = "W-STREAM-UNSUPPORTED";
}

/// The codes raised while generating code (the plugin layer), not while
/// loading or normalizing a spec: those with [`Layer::Generate`].
pub fn generate_codes() -> impl Iterator<Item = &'static str> {
    CODES
        .iter()
        .filter(|c| c.layer == Layer::Generate)
        .map(|c| c.code)
}

/// Every diagnostic code with its layer and a one-line summary. The table in
/// `docs/ir.md` §16 is generated from this list (`docs_table_is_current`).
pub const CODES: &[CodeInfo] = &[
    CodeInfo {
        code: codes::E_IO,
        layer: Layer::Load,
        summary: "the spec or config file cannot be read",
    },
    CodeInfo {
        code: codes::E_PARSE,
        layer: Layer::Load,
        summary: "the file is not valid JSON or YAML",
    },
    CodeInfo {
        code: codes::E_VERSION,
        layer: Layer::Load,
        summary: "not OpenAPI 3.0.x or 3.1.x (Swagger 2.0 included)",
    },
    CodeInfo {
        code: codes::E_SPEC_INVALID,
        layer: Layer::Load,
        summary: "a field has the wrong JSON type or a required field is missing",
    },
    CodeInfo {
        code: codes::E_REF_OUTSIDE_SPEC,
        layer: Layer::Load,
        summary: "a `$ref` points to a URL, an absolute path, or a file outside the spec's directory",
    },
    CodeInfo {
        code: codes::E_REF_NOT_FOUND,
        layer: Layer::Load,
        summary: "a `$ref` points to a location that does not exist",
    },
    CodeInfo {
        code: codes::E_REF_INVALID,
        layer: Layer::Load,
        summary: "a `$ref` is malformed, or points to the wrong kind of object",
    },
    CodeInfo {
        code: codes::E_REF_CYCLE,
        layer: Layer::Load,
        summary: "a chain of `$ref`s loops without reaching a definition",
    },
    CodeInfo {
        code: codes::W_SPEC_UNKNOWN_FIELD,
        layer: Layer::Load,
        summary: "an unknown, non-`x-` field in a spec object; ignored",
    },
    CodeInfo {
        code: codes::W_SCHEMA_UNKNOWN_KEYWORD,
        layer: Layer::Load,
        summary: "an unknown, non-`x-` schema keyword; ignored",
    },
    CodeInfo {
        code: codes::W_SPEC_IGNORED,
        layer: Layer::Load,
        summary: "a construct with no effect on clients (callbacks, webhooks, links, `externalValue`) is ignored",
    },
    CodeInfo {
        code: codes::E_SCHEMA_UNSUPPORTED,
        layer: Layer::Normalize,
        summary: "a schema keyword the IR cannot express (a conditional that adds a property, `patternProperties` next to a different `additionalProperties`, variadic `prefixItems`, …)",
    },
    CodeInfo {
        code: codes::W_SCHEMA_NARROWING_IGNORED,
        layer: Layer::Normalize,
        summary: "a keyword that only narrows the valid values (`not`, a conditional that adds no property, `dependentSchemas`) is ignored; the client does not check it",
    },
    CodeInfo {
        code: codes::E_SCHEMA_FALSE,
        layer: Layer::Normalize,
        summary: "the `false` schema (matches nothing) is used",
    },
    CodeInfo {
        code: codes::W_SCHEMA_NULL_ONLY,
        layer: Layer::Normalize,
        summary: "a schema only allows `null`; mapped to a nullable `any`",
    },
    CodeInfo {
        code: codes::W_SCHEMA_MULTI_TYPE,
        layer: Layer::Normalize,
        summary: "`type` lists several non-null types; mapped to an untagged union",
    },
    CodeInfo {
        code: codes::W_REQUIRED_UNKNOWN,
        layer: Layer::Normalize,
        summary: "`required` names a property that is not defined; ignored",
    },
    CodeInfo {
        code: codes::W_SCHEMA_PROPERTY_NAMES_IGNORED,
        layer: Layer::Normalize,
        summary: "`propertyNames` other than `{type: string}`; ignored (map keys are strings)",
    },
    CodeInfo {
        code: codes::W_SCHEMA_PATTERN_KEYS_IGNORED,
        layer: Layer::Normalize,
        summary: "`patternProperties` key patterns are ignored: matching and other keys share one value type (`any` when the patterns disagree)",
    },
    CodeInfo {
        code: codes::W_TUPLE_LENGTH_FIXED,
        layer: Layer::Normalize,
        summary: "a `prefixItems` schema that allows arrays of other lengths; it is generated as a fixed-length tuple of its N positions, and other lengths fail to decode",
    },
    CodeInfo {
        code: codes::E_ENUM_INVALID,
        layer: Layer::Normalize,
        summary: "an enum is empty, mixes value types, or has values that are neither strings nor integers",
    },
    CodeInfo {
        code: codes::E_ALLOF_CONFLICT,
        layer: Layer::Normalize,
        summary: "two `allOf` members define the same property differently",
    },
    CodeInfo {
        code: codes::E_ALLOF_NON_OBJECT,
        layer: Layer::Normalize,
        summary: "an `allOf` member is not an object schema",
    },
    CodeInfo {
        code: codes::E_ALLOF_UNION,
        layer: Layer::Normalize,
        summary: "an `allOf` combines a union in a way the IR cannot express",
    },
    CodeInfo {
        code: codes::I_ALLOF_DISTRIBUTED,
        layer: Layer::Normalize,
        summary: "`allOf: [union, {props}]` was distributed into a union of extended variants",
    },
    CodeInfo {
        code: codes::E_DISCRIMINATOR_INVALID,
        layer: Layer::Normalize,
        summary: "a `discriminator` is inconsistent with its variants",
    },
    CodeInfo {
        code: codes::E_UNION_NESTED_INVALID,
        layer: Layer::Normalize,
        summary: "a nested-union variant is not an internally tagged union with a tag different from every enclosing union",
    },
    CodeInfo {
        code: codes::E_UNION_PAYLOAD,
        layer: Layer::Normalize,
        summary: "a union variant payload cannot be represented in its tag style",
    },
    CodeInfo {
        code: codes::E_UNION_CYCLE,
        layer: Layer::Normalize,
        summary: "an untagged union contains itself with no property, array or map in between",
    },
    CodeInfo {
        code: codes::W_UNION_SUBTYPE_UNLISTED,
        layer: Layer::Normalize,
        summary: "a component extends a `discriminator` + `oneOf`/`anyOf` base with `allOf` but is not listed in the union; it is left out",
    },
    CodeInfo {
        code: codes::W_UNION_UNTAGGED,
        layer: Layer::Normalize,
        summary: "a union has no recognizable tag; emitted as an untagged union",
    },
    CodeInfo {
        code: codes::W_UNION_TAG_SHADOWS_FIELD,
        layer: Layer::Normalize,
        summary: "a variant's own property has the tag's name and other values; the tag wins and the property is dropped from the variant",
    },
    CodeInfo {
        code: codes::I_UNION_INHERITED,
        layer: Layer::Normalize,
        summary: "a `discriminator` without `oneOf`/`anyOf` became a union of the component schemas that extend it with `allOf`",
    },
    CodeInfo {
        code: codes::I_UNION_VARIANT_OVERLAP,
        layer: Layer::Normalize,
        summary: "an untagged union has a struct variant whose required properties are a subset of a later struct variant's properties",
    },
    CodeInfo {
        code: codes::I_UNION_TAG_FIELD_STRIPPED,
        layer: Layer::Normalize,
        summary: "a variant schema declares the tag property; a copy without it was made for the union payload",
    },
    CodeInfo {
        code: codes::I_NAME_COLLISION,
        layer: Layer::Normalize,
        summary: "two generated names collided; a numeric suffix was added",
    },
    CodeInfo {
        code: codes::E_NAME_COLLISION,
        layer: Layer::Normalize,
        summary: "after overrides, two items in the same scope have the same name",
    },
    CodeInfo {
        code: codes::E_OPERATION_ID_DUPLICATE,
        layer: Layer::Normalize,
        summary: "two operations have the same `operationId`",
    },
    CodeInfo {
        code: codes::I_OPERATION_ID_SYNTHESIZED,
        layer: Layer::Normalize,
        summary: "an operation has no `operationId`; one was built from method and path",
    },
    CodeInfo {
        code: codes::E_PARAM_INVALID,
        layer: Layer::Normalize,
        summary: "a parameter has no schema, uses `content`, or an invalid style for its location",
    },
    CodeInfo {
        code: codes::W_PARAM_IGNORED,
        layer: Layer::Normalize,
        summary: "a header parameter OpenAPI says to ignore (`Accept`, `Content-Type`, `Authorization`)",
    },
    CodeInfo {
        code: codes::W_PATH_PARAM_OPTIONAL,
        layer: Layer::Normalize,
        summary: "a path parameter is not marked `required: true`; treated as required",
    },
    CodeInfo {
        code: codes::E_PATH_PARAM_MISSING,
        layer: Layer::Normalize,
        summary: "a path template variable has no parameter, or a path parameter is not in the template",
    },
    CodeInfo {
        code: codes::E_REQUEST_CONTENT_UNSUPPORTED,
        layer: Layer::Normalize,
        summary: "a request body content type or schema the IR cannot express",
    },
    CodeInfo {
        code: codes::W_RESPONSE_CONTENT_RAW,
        layer: Layer::Normalize,
        summary: "a response body with a schema in a non-JSON format; read as raw bytes",
    },
    CodeInfo {
        code: codes::W_BYTES_IN_JSON,
        layer: Layer::Normalize,
        summary: "raw bytes (`format: binary`) in a type sent as JSON, which has no binary encoding; use `format: byte` (base64)",
    },
    CodeInfo {
        code: codes::E_STREAM_INVALID,
        layer: Layer::Normalize,
        summary: "a streaming response the IR cannot express: a union of events without a single `const` `event` per member, a duplicate event, `data` with a non-JSON `contentMediaType` that is not a string, or a streaming 2xx response beside another 2xx response",
    },
    CodeInfo {
        code: codes::I_STREAM_ALTERNATIVE,
        layer: Layer::Normalize,
        summary: "a response that offers JSON and a stream: the operation returns the JSON and `<operation> stream` returns the stream (transports that stream)",
    },
    CodeInfo {
        code: codes::I_STREAM_ITEM_SCHEMA,
        layer: Layer::Normalize,
        summary: "a streaming response's `schema` was read as its item, event or `data` schema because there is no `itemSchema`",
    },
    CodeInfo {
        code: codes::E_SECURITY_UNSUPPORTED,
        layer: Layer::Normalize,
        summary: "a security scheme type or HTTP auth scheme that is not supported",
    },
    CodeInfo {
        code: codes::E_SECURITY_UNDEFINED,
        layer: Layer::Normalize,
        summary: "a security requirement names an undeclared scheme",
    },
    CodeInfo {
        code: codes::W_FILTER_UNKNOWN,
        layer: Layer::Normalize,
        summary: "a `[filter]` entry matches no tag, operation, path or type",
    },
    CodeInfo {
        code: codes::E_RENAME_UNKNOWN,
        layer: Layer::Normalize,
        summary: "a `[names]` or `[targets.names]` key targets something that does not exist",
    },
    CodeInfo {
        code: codes::E_RENAME_INVALID,
        layer: Layer::Normalize,
        summary: "a `[names]` or `[targets.names]` entry gives a new name with no letters or digits, or its key is malformed",
    },
    CodeInfo {
        code: codes::E_VENDOR_EXTENSION_INVALID,
        layer: Layer::Normalize,
        summary: "an `x-geirs-*` value is malformed, such as an `x-geirs-name` that is not a string or has no letters or digits",
    },
    CodeInfo {
        code: codes::I_IGNORE_APPLIED,
        layer: Layer::Normalize,
        summary: "an item marked `x-geirs-ignore: true` was left out",
    },
    CodeInfo {
        code: codes::I_OPERATION_DEPRECATED_DROPPED,
        layer: Layer::Normalize,
        summary: "a deprecated operation was left out (`[filter] deprecated_operations = \"keep\"` keeps it)",
    },
    CodeInfo {
        code: codes::E_IGNORE_INVALID,
        layer: Layer::Normalize,
        summary: "`x-geirs-ignore` on something that cannot be left out (required property, path parameter)",
    },
    CodeInfo {
        code: codes::E_IR_INVALID,
        layer: Layer::Normalize,
        summary: "internal consistency check failed (a normalizer bug; please report)",
    },
    CodeInfo {
        code: codes::E_CAPABILITY_MISSING,
        layer: Layer::Generate,
        summary: "the spec uses features the chosen model or transport backend does not support",
    },
    CodeInfo {
        code: codes::E_TYPE_OVERRIDE_UNKNOWN,
        layer: Layer::Generate,
        summary: "a `[targets.types]` key matches nothing in the IR",
    },
    CodeInfo {
        code: codes::E_TYPE_OVERRIDE_IMPORT,
        layer: Layer::Generate,
        summary: "a `[targets.types]` override imports a package that the generated code cannot use",
    },
    CodeInfo {
        code: codes::W_TEMPLATE_STALE,
        layer: Layer::Generate,
        summary: "a template override declares an older version than the built-in template",
    },
    CodeInfo {
        code: codes::W_FORMATTER_MISSING,
        layer: Layer::Generate,
        summary: "the language formatter is not on `PATH`; files are written unformatted",
    },
    CodeInfo {
        code: codes::W_FORMATTER_FAILED,
        layer: Layer::Generate,
        summary: "the language formatter failed on a file; it is written unformatted",
    },
    CodeInfo {
        code: codes::W_PATTERN_UNSUPPORTED,
        layer: Layer::Generate,
        summary: "a `pattern` cannot be compiled by the target's regex engine; it is not enforced",
    },
    CodeInfo {
        code: codes::W_VALIDATION_UNSUPPORTED,
        layer: Layer::Generate,
        summary: "`validation = \"on\"` was asked of a model backend that does not implement it; no checks are generated",
    },
    CodeInfo {
        code: codes::W_STREAM_UNSUPPORTED,
        layer: Layer::Generate,
        summary: "the transport cannot stream a `text/event-stream` or JSON-lines response; the operation is not generated (`streaming = \"warn\"`, the default; `\"skip\"` hides the warning, `\"error\"` raises `E-CAPABILITY-MISSING`)",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE_START: &str = "<!-- codes:start (generated from geirs_core::diag::CODES; regenerate: GEIRS_UPDATE_DOCS=1 cargo test -p geirs-core) -->";
    const TABLE_END: &str = "<!-- codes:end -->";

    /// The diagnostics table of `docs/ir.md` §16, rendered from [`CODES`].
    fn table() -> String {
        let mut out = String::from("| Code | Severity | Meaning |\n|---|---|---|\n");
        for c in CODES {
            out.push_str(&format!(
                "| `{}` | {} | {} |\n",
                c.code,
                Severity::of_code(c.code).label(),
                c.summary
            ));
        }
        out
    }

    /// `docs/ir.md` §16 holds exactly the table [`CODES`] renders.
    /// `GEIRS_UPDATE_DOCS=1` rewrites it.
    #[test]
    fn docs_table_is_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ir.md");
        let doc = std::fs::read_to_string(path).unwrap();
        let start = doc
            .find(TABLE_START)
            .expect("docs/ir.md misses the codes:start marker");
        let end = doc
            .find(TABLE_END)
            .expect("docs/ir.md misses the codes:end marker");
        let body_start = start + TABLE_START.len() + 1;
        let expected = table();
        if std::env::var_os("GEIRS_UPDATE_DOCS").is_some_and(|v| v == "1") {
            let updated = format!("{}{expected}{}", &doc[..body_start], &doc[end..]);
            std::fs::write(path, updated).unwrap();
            return;
        }
        assert!(
            doc[body_start..end] == expected,
            "the codes table in docs/ir.md is stale; regenerate it with\n  \
             GEIRS_UPDATE_DOCS=1 cargo test -p geirs-core"
        );
    }

    #[test]
    fn summaries_are_one_line() {
        for c in CODES {
            assert!(
                !c.summary.contains('\n') && !c.summary.contains('|'),
                "{}",
                c.code
            );
        }
    }

    #[test]
    fn severity_from_prefix() {
        assert_eq!(Severity::of_code("E-X"), Severity::Error);
        assert_eq!(Severity::of_code("W-X"), Severity::Warning);
        assert_eq!(Severity::of_code("I-X"), Severity::Info);
        let d = Diagnostic::new(codes::E_PARSE, Some("#/a"), "m").with_hint("h");
        assert_eq!(d.render(), "error[E-PARSE]: m\n  --> #/a\n  = hint: h");
    }
}
