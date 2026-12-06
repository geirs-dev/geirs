//! The typed OpenAPI model. It covers only what the IR needs; everything else
//! stays reachable through [`Document::raw`](crate::Document::raw) by
//! pointer. Every node records the JSON pointer it was parsed from.
//!
//! Non-schema `$ref`s (parameters, request bodies, responses, headers, path
//! items, examples) are resolved while parsing; `pointer` is then the
//! location of the resolved definition. Schema `$ref`s are kept as
//! [`Schema::reference`] and resolved by the normalizer.

use indexmap::IndexMap;
use serde_json::Value;

/// OpenAPI major.minor line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecVersion {
    V3_0,
    V3_1,
}

#[derive(Debug, Clone, Default)]
pub struct Info {
    pub title: String,
    pub version: String,
    pub summary: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Server {
    pub url: String,
    pub description: Option<String>,
    pub variables: IndexMap<String, ServerVariable>,
}

#[derive(Debug, Clone)]
pub struct ServerVariable {
    pub default: String,
    pub values: Vec<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Tag {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Components {
    /// `components.schemas`, in spec order.
    pub schemas: IndexMap<String, Schema>,
    /// `components.securitySchemes`, in spec order.
    pub security_schemes: IndexMap<String, SecuritySchemeDef>,
}

#[derive(Debug, Clone)]
pub struct PathItem {
    pub pointer: String,
    pub summary: Option<String>,
    pub description: Option<String>,
    pub servers: Vec<Server>,
    pub parameters: Vec<Parameter>,
    /// `(method, operation)` in spec order; methods are lowercase.
    pub operations: Vec<(String, Operation)>,
}

#[derive(Debug, Clone)]
pub struct Operation {
    pub pointer: String,
    pub operation_id: Option<String>,
    pub summary: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub parameters: Vec<Parameter>,
    pub request_body: Option<RequestBody>,
    /// Status key (`200`, `2XX`, `default`) → response, in spec order.
    pub responses: IndexMap<String, Response>,
    /// `None`: inherit the document's `security`.
    pub security: Option<Vec<SecurityRequirement>>,
    pub servers: Vec<Server>,
    pub deprecated: bool,
    pub extensions: IndexMap<String, Value>,
}

#[derive(Debug, Clone)]
pub struct Parameter {
    pub pointer: String,
    pub name: String,
    /// `path`, `query`, `header` or `cookie` (validated by the parser).
    pub location: String,
    pub required: bool,
    pub deprecated: bool,
    pub style: Option<String>,
    pub explode: Option<bool>,
    pub allow_reserved: bool,
    pub schema: Option<Schema>,
    /// The parameter uses `content` instead of `schema`.
    pub has_content: bool,
    pub description: Option<String>,
    pub examples: Vec<Value>,
    pub extensions: IndexMap<String, Value>,
}

#[derive(Debug, Clone)]
pub struct RequestBody {
    pub pointer: String,
    pub description: Option<String>,
    pub required: bool,
    pub content: IndexMap<String, MediaType>,
}

#[derive(Debug, Clone)]
pub struct MediaType {
    pub pointer: String,
    pub schema: Option<Schema>,
    /// `itemSchema` (OpenAPI 3.2): the schema of one item of a streamed
    /// body. Accepted in 3.0 and 3.1 documents too.
    pub item_schema: Option<Schema>,
    pub examples: Vec<Value>,
    /// Part name → declared content type (`encoding.<name>.contentType`).
    pub encoding: IndexMap<String, Option<String>>,
}

#[derive(Debug, Clone)]
pub struct Response {
    pub pointer: String,
    pub description: Option<String>,
    pub content: IndexMap<String, MediaType>,
    pub headers: IndexMap<String, Header>,
}

#[derive(Debug, Clone)]
pub struct Header {
    pub pointer: String,
    pub description: Option<String>,
    pub required: bool,
    pub schema: Option<Schema>,
}

/// One alternative of a `security` list: scheme name → scopes.
#[derive(Debug, Clone, Default)]
pub struct SecurityRequirement {
    pub pointer: String,
    pub schemes: IndexMap<String, Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct SecuritySchemeDef {
    pub pointer: String,
    /// `apiKey`, `http`, `oauth2`, `openIdConnect`, `mutualTLS`.
    pub kind: String,
    pub description: Option<String>,
    /// apiKey: the header/query/cookie name.
    pub name: Option<String>,
    /// apiKey: `header`, `query` or `cookie`.
    pub location: Option<String>,
    /// http: `bearer`, `basic`, …
    pub scheme: Option<String>,
    pub bearer_format: Option<String>,
    /// oauth2: flow name → flow.
    pub flows: IndexMap<String, OAuthFlowDef>,
    pub open_id_connect_url: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct OAuthFlowDef {
    pub authorization_url: Option<String>,
    pub token_url: Option<String>,
    pub refresh_url: Option<String>,
    pub scopes: IndexMap<String, String>,
}

/// JSON Schema primitive type names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchemaType {
    String,
    Number,
    Integer,
    Boolean,
    Array,
    Object,
    Null,
}

impl SchemaType {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "string" => Self::String,
            "number" => Self::Number,
            "integer" => Self::Integer,
            "boolean" => Self::Boolean,
            "array" => Self::Array,
            "object" => Self::Object,
            "null" => Self::Null,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Integer => "integer",
            Self::Boolean => "boolean",
            Self::Array => "array",
            Self::Object => "object",
            Self::Null => "null",
        }
    }
}

#[derive(Debug, Clone)]
pub enum AdditionalProperties {
    Bool(bool),
    Schema(Box<Schema>),
}

#[derive(Debug, Clone)]
pub struct Discriminator {
    pub pointer: String,
    pub property_name: String,
    /// Tag value → `$ref` string or schema name, in spec order.
    pub mapping: IndexMap<String, String>,
}

/// Validation keywords of a schema, as written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SchemaConstraints {
    pub minimum: Option<serde_json::Number>,
    pub maximum: Option<serde_json::Number>,
    /// A number (3.1) or a boolean modifying `minimum` (3.0).
    pub exclusive_minimum: Option<Value>,
    /// A number (3.1) or a boolean modifying `maximum` (3.0).
    pub exclusive_maximum: Option<Value>,
    pub multiple_of: Option<serde_json::Number>,
    pub min_length: Option<u64>,
    pub max_length: Option<u64>,
    pub pattern: Option<String>,
    pub min_items: Option<u64>,
    pub max_items: Option<u64>,
    pub unique_items: bool,
    pub min_properties: Option<u64>,
    pub max_properties: Option<u64>,
}

/// A schema object (or a boolean schema).
#[derive(Debug, Clone, Default)]
pub struct Schema {
    pub pointer: String,
    /// `Some(b)` for the boolean schemas `true` / `false` (3.1).
    pub boolean: Option<bool>,
    /// `$ref`, verbatim.
    pub reference: Option<String>,
    /// `type`, normalized to a list (empty when absent).
    pub types: Vec<SchemaType>,
    /// 3.0 `nullable: true`.
    pub nullable: bool,
    pub format: Option<String>,
    pub enum_values: Option<Vec<Value>>,
    pub const_value: Option<Value>,
    pub properties: IndexMap<String, Schema>,
    pub required: Vec<String>,
    pub additional_properties: Option<AdditionalProperties>,
    /// `patternProperties`: key pattern to value schema, in spec order.
    pub pattern_properties: IndexMap<String, Schema>,
    /// `unevaluatedProperties`: like `additionalProperties`, for a composite.
    pub unevaluated_properties: Option<AdditionalProperties>,
    pub property_names: Option<Box<Schema>>,
    pub items: Option<Box<Schema>>,
    /// `prefixItems`: one schema per leading array position (a tuple).
    pub prefix_items: Option<Vec<Schema>>,
    pub one_of: Option<Vec<Schema>>,
    pub any_of: Option<Vec<Schema>>,
    pub all_of: Option<Vec<Schema>>,
    pub discriminator: Option<Discriminator>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub default: Option<Value>,
    /// `example` then `examples` entries, verbatim.
    pub examples: Vec<Value>,
    pub deprecated: bool,
    pub read_only: bool,
    pub write_only: bool,
    /// `minimum` (or a numeric `exclusiveMinimum`): used for signedness.
    pub minimum: Option<f64>,
    pub content_encoding: Option<String>,
    pub content_media_type: Option<String>,
    /// `contentSchema`: the schema of the decoded content (only consumed by
    /// streaming responses: an SSE event's `data`).
    pub content_schema: Option<Box<Schema>>,
    /// Validation keywords (carried into the IR as constraints).
    pub constraints: SchemaConstraints,
    /// `x-*` keys, in spec order.
    pub extensions: IndexMap<String, Value>,
    /// Keywords present that the IR cannot express (`not`, `if`, …). The
    /// normalizer reports them when it uses the schema.
    pub unsupported: Vec<String>,
    /// Detail for `unsupported` entries (a conditional branch that adds a
    /// property), as sentences.
    pub unsupported_notes: Vec<String>,
    /// Keywords that only narrow the valid values (`not`, `if`/`then`/`else`
    /// that add no property, `dependentSchemas`): accepted, warned about by
    /// the normalizer, ignored.
    pub narrowing: Vec<String>,
    /// `not: {}` (or `not: true`): nothing can match, same as `false`.
    pub not_everything: bool,
}

impl Schema {
    /// A schema with no constraints at all (`{}` or `true`).
    pub fn is_empty(&self) -> bool {
        self.reference.is_none()
            && self.types.is_empty()
            && self.format.is_none()
            && self.enum_values.is_none()
            && self.const_value.is_none()
            && self.properties.is_empty()
            && self.required.is_empty()
            && !self.has_open_keywords()
            && self.items.is_none()
            && self.prefix_items.is_none()
            && self.one_of.is_none()
            && self.any_of.is_none()
            && self.all_of.is_none()
            && self.boolean != Some(false)
            && !self.nullable
    }

    /// Any of the keywords that say what other properties may hold.
    pub fn has_open_keywords(&self) -> bool {
        self.additional_properties.is_some()
            || !self.pattern_properties.is_empty()
            || self.unevaluated_properties.is_some()
    }

    /// Has structural keywords besides `$ref` (3.1 allows siblings).
    pub fn has_structure_besides_ref(&self) -> bool {
        !self.types.is_empty()
            || self.enum_values.is_some()
            || self.const_value.is_some()
            || !self.properties.is_empty()
            || self.has_open_keywords()
            || self.items.is_some()
            || self.prefix_items.is_some()
            || self.one_of.is_some()
            || self.any_of.is_some()
            || self.all_of.is_some()
            || !self.required.is_empty()
    }

    /// Is exactly `{type: null}` (annotations allowed).
    pub fn is_null_only(&self) -> bool {
        self.types == [SchemaType::Null]
            && self.reference.is_none()
            && self.properties.is_empty()
            && self.one_of.is_none()
            && self.any_of.is_none()
            && self.all_of.is_none()
            && self.enum_values.is_none()
    }

    pub fn extension_str(&self, key: &str) -> Option<&str> {
        self.extensions.get(key).and_then(Value::as_str)
    }

    pub fn extension_bool(&self, key: &str) -> Option<bool> {
        self.extensions.get(key).and_then(Value::as_bool)
    }
}
