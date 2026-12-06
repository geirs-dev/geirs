//! Type definitions: `TypeDef`, `TypeKind` and everything they contain.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::*;

/// Identity of a type in [`Ir::types`].
///
/// For component schemas it is the component name as written in the spec
/// (`BlockObject`). For hoisted and derived types it is the PascalCase form
/// of the generated name (`BatchOpMove`). Ids are stable across runs and are
/// what `[names]`/`keep_types` config entries refer to. Plugins emit
/// [`TypeDef::name`], never the id.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct TypeId(pub String);

impl TypeId {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for TypeId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

impl From<String> for TypeId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl std::borrow::Borrow<str> for TypeId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TypeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A named type.
///
/// **Invariant:** type definitions are never nullable themselves.
/// Nullability lives where a type is used: [`Field::nullable`],
/// [`Param::nullable`], body `nullable` flags, or [`TypeRef::Nullable`] in
/// nested positions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TypeDef {
    pub name: Name,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deprecated: bool,
    pub origin: TypeOrigin,
    /// Where the schema this type was built from lives in the spec.
    pub source: Pointer,
    /// Members of this type whose target is in the same strongly connected
    /// component of the type graph, i.e. the edges that make it recursive.
    /// Empty for non-recursive types. See [`TypeEdge`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recursive_via: Vec<TypeEdge>,
    /// Where values of this type travel (JSON, form bodies, parameters).
    pub usage: Usage,
    /// Validation constraints of the schema itself (mostly on aliases:
    /// `Slug: {type: string, pattern: …}`).
    #[serde(default, skip_serializing_if = "Constraints::is_empty")]
    pub constraints: Constraints,
    /// The shape of the type. Flattened in JSON: its `kind` tag and fields
    /// sit beside the fields above.
    #[serde(flatten)]
    pub kind: TypeKind,
}

/// Where values of a type travel, computed from what references it in the
/// final IR (after filtering).
///
/// A type with `json: false` and `form: true` is only ever sent as a
/// multipart or form-urlencoded body (Acme's `ManifestUploadForm`): model
/// plugins should emit it without a JSON codec, with a file type for
/// [`Primitive::Binary`] fields, and transports build the request from the
/// operation's [`FormPart`]s.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    /// Reachable from a JSON request or response body, or a standalone
    /// schema or `keep_types` entry (JSON wire types).
    pub json: bool,
    /// Reachable from a `multipart/*` or `application/x-www-form-urlencoded`
    /// request body.
    pub form: bool,
    /// Reachable from a parameter or a response header.
    pub param_or_header: bool,
}

/// Validation keywords of a schema, carried so generated clients can check
/// them. **Plugins enforce them only when the target's `validation` option
/// is on**, the default for model backends that implement validation. They
/// never change the type a value maps to.
///
/// `exclusive_minimum`/`exclusive_maximum` are numbers (3.0's boolean form
/// is normalized: `minimum: 5, exclusiveMinimum: true` → `exclusive_minimum:
/// 5`). `items`/`values` hold the constraints of array items and map values,
/// mirroring the [`TypeRef`] shape.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Constraints {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive_minimum: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive_maximum: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiple_of: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u64>,
    /// ECMA-262 regular expression, verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_items: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unique_items: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_properties: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_properties: Option<u64>,
    /// Constraints of array items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Box<Constraints>>,
    /// Constraints of map values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Box<Constraints>>,
}

impl Constraints {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// Why a type exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypeOrigin {
    /// A schema under `components/schemas`.
    Component,
    /// An inline schema (object, enum or union) given its own name.
    Hoisted,
    /// A type the normalizer built that has no single schema in the spec: a
    /// variant payload with the tag property stripped, or an `allOf`
    /// distributed over a union's variants.
    Derived,
}

/// The shape of a type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypeKind {
    Struct(StructDef),
    Enum(EnumDef),
    TaggedUnion(TaggedUnionDef),
    UntaggedUnion(UntaggedUnionDef),
    Alias(AliasDef),
    Tuple(TupleDef),
}

/// A JSON array of exactly N items, each with its own type (`prefixItems`).
///
/// On the wire it is always an array of `items.len()` elements: encoders
/// write every position (`null` for a nullable position holding nothing) and
/// decoders reject any other length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TupleDef {
    /// Positions in order. **Invariant:** non-empty; names unique by
    /// [`Name::key`] (`item 0`, `item 1`, …).
    pub items: Vec<TupleItem>,
}

/// One position of a tuple.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TupleItem {
    /// `item <i>` (0-based), so `item_0` / `Item0` / `item0`. A schema title
    /// goes to `doc`, never to the name.
    pub name: Name,
    /// The type at this position. May be [`TypeRef::Nullable`] (this is a
    /// nested position, not a field).
    pub ty: TypeRef,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
    /// Validation constraints of the value (see [`Constraints`]).
    #[serde(default, skip_serializing_if = "Constraints::is_empty")]
    pub constraints: Constraints,
    pub source: Pointer,
}

/// A JSON object with known properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StructDef {
    /// Properties in spec order (after `allOf` flattening: members in order).
    ///
    /// **Invariant:** wire names are unique, and field names are unique by
    /// [`Name::key`].
    pub fields: Vec<Field>,
    /// Type of extra properties, when the schema declares
    /// `additionalProperties` as a schema or as `true`
    /// ([`Primitive::JsonValue`]). `None` when it is absent or `false`. Plugins
    /// should still ignore unknown properties when decoding (forward
    /// compatibility); `additional` says whether to *keep* them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional: Option<TypeRef>,
}

/// One property of a struct.
///
/// `presence` × `nullable` is the four-state matrix every plugin maps:
///
/// | presence | nullable | JSON |
/// |---|---|---|
/// | required | false | always present, never `null` |
/// | required | true | always present, may be `null` |
/// | optional | false | may be absent, never `null` |
/// | optional | true | may be absent, may be `null` (absent ≠ null) |
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Field {
    /// The JSON property name, verbatim.
    pub wire_name: String,
    pub name: Name,
    /// **Invariant:** never [`TypeRef::Nullable`] (nullability is `nullable`).
    pub ty: TypeRef,
    pub presence: Presence,
    pub nullable: bool,
    /// `default` from the spec, verbatim (may be `null`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present_value"
    )]
    pub default: Option<serde_json::Value>,
    /// The only value this field ever carries: the tag of a component that is
    /// a member of internally tagged unions (ADR `normalize-fixed-tag-fields`). **Invariant:** a JSON
    /// string, or an integer when `ty` is an integer; never set on a
    /// nullable field. Encoders always write it, callers never supply it,
    /// decoders accept the field and do not reject another value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deprecated: bool,
    /// Only sent by the server (`readOnly`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// Only sent by the client (`writeOnly`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub write_only: bool,
    /// Validation constraints of the value (see [`Constraints`]).
    #[serde(default, skip_serializing_if = "Constraints::is_empty")]
    pub constraints: Constraints,
    pub source: Pointer,
}

/// Whether a value must be present: a struct field, a parameter, a form
/// part, a response header or a request body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    Required,
    Optional,
}

impl Presence {
    /// [`Presence::Required`] for `true`, [`Presence::Optional`] for `false`.
    pub fn from_required(required: bool) -> Self {
        if required {
            Self::Required
        } else {
            Self::Optional
        }
    }

    pub fn is_required(self) -> bool {
        self == Self::Required
    }
}

/// A set of string or integer values. It is closed by default: see `open`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EnumDef {
    pub repr: EnumRepr,
    /// In spec order. **Invariant:** non-empty; values match `repr`; names
    /// unique by [`Name::key`].
    pub variants: Vec<EnumVariant>,
    /// When `true`, decoding an unknown value must not fail: generated code
    /// keeps an `Unknown(value)` fallback that preserves the value. `false`
    /// (the default) rejects it. Set to `true` with `x-geirs-open: true`.
    pub open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EnumRepr {
    String,
    /// Integer values; `bits`/`signed` as in [`Primitive::Integer`].
    Integer {
        bits: u8,
        signed: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EnumVariant {
    pub value: EnumValue,
    /// From the value ([`Name::for_value`]), or from `x-enum-varnames`.
    pub name: Name,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// An enum value as it appears on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum EnumValue {
    String(String),
    Integer(i64),
}

/// A union whose variants are told apart by a tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaggedUnionDef {
    pub style: TagStyle,
    /// In spec order. **Invariant:** non-empty; `tag_value`s unique; names
    /// unique by [`Name::key`].
    pub variants: Vec<UnionVariant>,
    /// When `true`, decoding an unknown tag must not fail: generated code
    /// keeps an `Unknown` variant holding the raw JSON. `false` (the
    /// default) rejects it. Set to `true` with `x-geirs-open: true`.
    pub open: bool,
}

/// How the tag is written on the wire (serde's vocabulary).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "style", rename_all = "snake_case")]
pub enum TagStyle {
    /// `{"<tag>": "<tag_value>", ...payload fields}`.
    ///
    /// **Invariant:** payloads are [`VariantPayload::Struct`] (whose fields
    /// never include one named `tag`), [`VariantPayload::Union`] (an
    /// internally tagged union with a *different* tag, whose fields are
    /// written beside the outer tag), or [`VariantPayload::Unit`] (only the
    /// tag).
    Internal { tag: String },
    /// `{"<tag_value>": payload}`, or the bare string `"<tag_value>"` for a
    /// [`VariantPayload::Unit`] variant. Payloads may be any kind.
    External,
    /// `{"<tag>": "<tag_value>", "<content>": payload}`; a
    /// [`VariantPayload::Unit`] variant has no `content` property.
    Adjacent { tag: String, content: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UnionVariant {
    /// The tag's value for this variant (for [`TagStyle::External`]: the
    /// single property name).
    pub tag_value: String,
    /// From the tag value ([`Name::for_value`]) unless overridden.
    pub name: Name,
    pub payload: VariantPayload,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
}

/// What a union variant carries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VariantPayload {
    /// A struct type (its id points to a [`TypeKind::Struct`]).
    Struct { id: TypeId },
    /// Another tagged union (nested union, e.g. Acme's `RouteOperation`).
    Union { id: TypeId },
    /// Any other value (external and adjacent styles only), e.g. the string
    /// in `{"Conflict": "message"}`.
    Value { ty: TypeRef },
    /// No payload.
    Unit,
}

/// A union with no tag. Decoders first try the variants that know the most of an
/// object's keys ([`crate::object_shapes`]), and equal ones in order. Last
/// resort; plugins may reject it (the `untagged_union` feature).
///
/// **Invariant:** following variants and alias targets from an untagged
/// union, through [`TypeRef::Nullable`], never comes back to it
/// (`E-UNION-CYCLE` otherwise).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UntaggedUnionDef {
    /// In spec order. Names unique by [`Name::key`].
    pub variants: Vec<UntaggedVariant>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UntaggedVariant {
    /// From the referenced type name, or the primitive kind (`string`,
    /// `integer`, …) for anonymous variants.
    pub name: Name,
    pub ty: TypeRef,
}

/// Another name for a type expression (a component schema that is a
/// primitive, array, map or reference).
///
/// The alias can carry [`TypeDef::constraints`] (`Slug: {type: string,
/// pattern: …}`). A plain type alias (Go `type A = B`, a Kotlin or Swift
/// `typealias`, a Rust `type`) cannot carry them, so a backend that
/// validates needs a distinct type for an alias with constraints.
///
/// **Invariant:** following alias targets from an alias, through
/// [`TypeRef::Nullable`], never comes back to it. A plugin can follow an
/// alias chain without a depth limit (`E-REF-CYCLE` otherwise).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AliasDef {
    pub target: TypeRef,
}

/// A use of a type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypeRef {
    /// A type in [`Ir::types`].
    Named { id: TypeId },
    /// A JSON array.
    Array { items: Box<TypeRef> },
    /// A JSON object used as a dictionary with string keys.
    Map { values: Box<TypeRef> },
    /// `T` or `null`. **Invariant:** only appears in nested positions (array
    /// items, map values, `additional`, alias targets, union payload values,
    /// untagged variants); never directly as a field, parameter or body
    /// type, where the `nullable` flag is used instead. Never nested twice.
    Nullable { inner: Box<TypeRef> },
    /// A scalar.
    Primitive(Primitive),
}

impl TypeRef {
    pub fn named(id: impl Into<String>) -> Self {
        Self::Named {
            id: TypeId(id.into()),
        }
    }

    pub fn array(items: TypeRef) -> Self {
        Self::Array {
            items: Box::new(items),
        }
    }

    pub fn map(values: TypeRef) -> Self {
        Self::Map {
            values: Box::new(values),
        }
    }

    /// Wraps in [`TypeRef::Nullable`] unless already nullable.
    pub fn nullable(inner: TypeRef) -> Self {
        match inner {
            TypeRef::Nullable { .. } => inner,
            other => Self::Nullable {
                inner: Box::new(other),
            },
        }
    }

    pub fn json_value() -> Self {
        Self::Primitive(Primitive::JsonValue)
    }

    pub fn string() -> Self {
        Self::Primitive(Primitive::String { format: None })
    }
}

/// Scalar types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Primitive {
    /// A JSON string. `format` refines it (`date-time`, `uuid`, …).
    String {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<StringFormat>,
    },
    /// `bits` is 8, 16, 32 or 64. From `format` (`int32`, `int64`, `uint8`…;
    /// no format means 64). `signed` is `false` for `uint*` formats, and for
    /// any integer with `minimum >= 0` (how utoipa marks Rust unsigned types)
    /// unless `[normalize] unsigned_from_minimum = false`.
    Integer {
        bits: u8,
        signed: bool,
    },
    /// A floating-point number (`type: number`). `bits` is 32 (`float`) or
    /// 64 (`double`, or no format).
    Float {
        bits: u8,
    },
    Bool,
    /// Raw binary data (`format: binary`, or `contentMediaType` without a
    /// JSON encoding): a file part in multipart, an octet-stream body. Not
    /// base64 text, which is a string with [`StringFormat::Base64`].
    Binary,
    /// Any JSON value, `null` included (`{}`, `true` schema, no type). The
    /// IR describes JSON data, so this is always a JSON value.
    JsonValue,
}

/// Known string formats. Unknown formats are kept verbatim in
/// [`StringFormat::Other`]. Serialized as a plain string (`"date-time"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StringFormat {
    DateTime,
    Date,
    Time,
    Duration,
    Uuid,
    Uri,
    Email,
    Hostname,
    Ipv4,
    Ipv6,
    /// Base64-encoded bytes in a JSON string (`format: byte`,
    /// `contentEncoding: base64`). Serialized as `byte`, OpenAPI's name.
    Base64,
    Password,
    /// Arbitrary-precision decimal carried as a string.
    Decimal,
    Other(String),
}

impl StringFormat {
    pub fn parse(s: &str) -> Self {
        match s {
            "date-time" => Self::DateTime,
            "date" => Self::Date,
            "time" => Self::Time,
            "duration" => Self::Duration,
            "uuid" => Self::Uuid,
            "uri" => Self::Uri,
            "email" => Self::Email,
            "hostname" => Self::Hostname,
            "ipv4" => Self::Ipv4,
            "ipv6" => Self::Ipv6,
            "byte" => Self::Base64,
            "password" => Self::Password,
            "decimal" => Self::Decimal,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::DateTime => "date-time",
            Self::Date => "date",
            Self::Time => "time",
            Self::Duration => "duration",
            Self::Uuid => "uuid",
            Self::Uri => "uri",
            Self::Email => "email",
            Self::Hostname => "hostname",
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
            Self::Base64 => "byte",
            Self::Password => "password",
            Self::Decimal => "decimal",
            Self::Other(s) => s,
        }
    }
}

impl Serialize for StringFormat {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for StringFormat {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(Self::parse(&s))
    }
}

impl JsonSchema for StringFormat {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "StringFormat".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "A string format. Known values: date-time, date, time, duration, uuid, uri, email, hostname, ipv4, ipv6, byte, password, decimal; any other string is kept verbatim."
        })
    }
}

/// A reference from one slot of a type to another named type: an edge of
/// the type graph.
///
/// [`TypeDef::recursive_via`] lists the edges that make a type recursive.
/// Plugins that store values inline (Rust structs and enums, Swift structs)
/// must add indirection on those with `through_collection == false` (`Box`,
/// `indirect`, a pointer). Edges through arrays and maps are already
/// indirect in most languages but are listed so every plugin sees the full
/// cycle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TypeEdge {
    /// The slot of the type the edge leaves from.
    pub slot: Slot,
    /// The type at the other end of the edge.
    pub target: TypeId,
    /// `true` when the path from the member to `target` goes through an
    /// array or a map.
    pub through_collection: bool,
}

/// The part of a type an edge leaves from: a field, the additional
/// properties, a variant, an alias target or a tuple position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Slot {
    Field {
        wire_name: String,
    },
    Additional,
    Variant {
        tag_value: String,
    },
    UntaggedVariant {
        index: usize,
    },
    AliasTarget,
    /// Position `index` of a [`TypeKind::Tuple`].
    TupleItem {
        index: usize,
    },
}
