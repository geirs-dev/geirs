# The geirs IR (version 6)

Plugins see only the IR. The IR is a language-neutral, fully resolved,
deterministic description of an API. The normalizer
(`crates/geirs-normalize`) builds it from an OpenAPI 3.0 or 3.1 document.
This page is the contract for plugin authors. The Rust types in
`crates/geirs-core` are the source of truth. Their doc comments repeat every
**invariant** listed here.

```bash
geirs ir dump fixtures/specs/acme/openapi.json --pretty   # the IR as JSON
geirs ir schema                                            # its JSON Schema
geirs lint spec.yaml -v                                     # diagnostics only
```

Every fixture under `fixtures/specs/` has an IR snapshot in
`crates/geirs-normalize/tests/snapshots/<fixture>.snap`. Read a snapshot to
see a construct end to end.

## 1. Conventions

- **Versioned.** `ir_version` is `6` (`geirs_core::IR_VERSION`). Any change
  to the IR's serialized shape bumps the version, an added optional field
  included. The same change updates every plugin. The versions:
  - 2 adds streaming responses (`ResponseKind::EventStream`,
    `ResponseKind::JsonLines`, the `event_stream_response` and
    `json_lines_response` features; [ir-streaming-responses](../adr/ir-streaming-responses.md)).
  - 3 adds tuples (`TypeKind::Tuple`, `Slot::TupleItem`, the `tuples`
    feature).
  - 4 adds `Field::fixed` ([normalize-fixed-tag-fields](../adr/normalize-fixed-tag-fields.md)).
  - 5 adds `nullable`, `constraints` and `source` to response headers. It removes the stored
    `features` field: `Ir::features()` computes it. It gives each idea one
    word: `HttpMethod`,
    `OperationId`, `SchemeId`, `OperationTag`, `Primitive::{Float, Binary,
    JsonValue}`, `StringFormat::Base64`, `BodyKind::Binary`,
    `ResponseKind::Binary`, `FormUrlEncoded::parts`, `presence` on every
    value, `TypeDef::kind` (flattened), `TypeEdge` and `Slot`,
    `Usage::param_or_header`, `Ir::unreached_components`, `EventData`,
    `NamedEvent`, `NamedEventData::Absent`, `StatusCode::Range::first_digit`,
    and the features `binary_in_models` and `url_encoded_request_body`.
    It removes `ApiInfo::spec_sha256`: generated headers no longer print a
    spec hash.
  - 6 renames three fields to the same rule:
    `Ir::security_schemes`, `wire_name` on `PathSegment::Param` and
    `SecurityKind::ApiKey`, and `id` on `BodyKind::{Multipart,
    FormUrlEncoded}`.
- **Deterministic.** The same input and config give byte-identical JSON.
  Maps are `IndexMap`s in spec order. No output iterates a `HashMap`.
- **Pointers.** Every type, field, operation, parameter, response header and
  security scheme has a `source`. It is a JSON pointer in URI-fragment form
  (`#/components/schemas/Foo/properties/bar`). Segments are escaped with
  `~0`/`~1` and are not percent-encoded. Use `source` in diagnostics. When
  the spec references other files ([§15](#15-supported-ignored-and-unsupported-input)), the pointer
  is into the *bundled* document. A hoisted schema's source is
  `#/components/schemas/<Name>`, not a place in the file it came from.
  Diagnostics, not the IR, map such pointers back to `<file>#<pointer>`
  ([§16](#16-diagnostics)).
- **Names are word lists** ([§3](#3-names)). The IR never contains a cased
  identifier. A plugin must case names, escape reserved words and handle
  leading digits.
- **Every type is named.** The normalizer hoists inline objects, enums and
  unions into `types` with deterministic names
  ([§9](#9-hoisting-and-names)).
- **Nothing is dropped silently.** A construct the IR cannot express is an
  error diagnostic. A construct the normalizer deliberately ignores is a
  warning or an info ([§16](#16-diagnostics)).
- **Serde shape.** An enum whose variants carry fields is an internally
  tagged JSON object. `TypeKind`, `TypeRef` and most others use the tag
  `kind`. `Primitive`, `EnumRepr` and `SecurityKind` use `type`.
  `TagStyle` uses `style`. A `TypeDef` holds its `TypeKind` flattened:
  `kind` and the kind's fields sit beside `name`, `origin` and the rest.
  - An enum without fields is a plain string (`Presence`, `HttpMethod`,
    `ParamLocation`, `ParamStyle`, `Feature`). The exception is
    `TypeOrigin`, which is tagged: `{"kind": "component"}`.
  - `EnumValue` is untagged: a JSON string or integer. `StringFormat` is
    the format string (`"date-time"`).
  - Empty, false and absent optional fields are omitted.

## 2. Root

```rust
pub struct Ir {
    pub ir_version: u32,                       // 6
    pub info: ApiInfo,                         // title, version, openapi_version, servers, operation tags
    pub types: IndexMap<TypeId, TypeDef>,      // components (spec order), then hoisted/derived (creation order)
    pub operations: Vec<Operation>,            // paths in spec order, methods in spec order
    pub unreached_components: Vec<TypeId>,     // component schemas no operation reaches
    pub security_schemes: Vec<SecurityScheme>, // components.securitySchemes, spec order
}
// Ir::features() computes what the IR uses (§14). The IR stores no copy.
```

- **`unreached_components`** lists the component schemas in `types` that no operation
  reaches, directly or transitively. Acme's WebSocket and route-planner wire types
  (`TrackerMessage`, `RouteOperation`, …: 6 of 46) are unreached.
  **A plugin must emit them like any other type.** `[filter] standalone`
  decides whether the normalizer keeps them
  ([§13](#13-filters-overrides-and-extensions)).

## 3. Names

```rust
pub struct Name { pub original: String, pub words: Vec<String> }
```

`words` are lowercase and never empty. `original` is the string they came
from: a spec name, a wire name, an enum value, a rename, or the PascalCase
id of a hoisted type. The helpers are `pascal()`, `camel()`, `snake()`,
`screaming_snake()`, `kebab()` and `key()`. `key()` joins the words
**without** a separator. It is the uniqueness key: `a 1 b` → `a1b`.

**Splitting rules** (`geirs_core::name::split_words`):

1. Every non-alphanumeric character (`_ - . space / : @ $ …`) separates
   words and is dropped.
2. Inside an alphanumeric run, a word starts at a lowercase letter or digit
   followed by an uppercase letter (`fooBar`, `utf16Offset`). A word also
   starts at the last capital of a capital run followed by a lowercase
   letter (`HTTPServer`).
3. Digits stay attached to the letters before them. A word may start with a
   digit (`1st`). A plugin must prefix such identifiers where its language
   requires it.
4. Words are lowercased. Lowercasing is Unicode-aware, and non-ASCII
   letters are kept.

Values with no alphanumeric character get symbol words
(`Name::for_value`): `-` → `minus`, `+` → `plus`, `""` → `empty`, and any
other symbol → `value`. Negative integer enum values get a leading `minus`.

| Input | Words |
|---|---|
| `fooBar`, `FooBar`, `foo_bar`, `foo-bar`, `foo.bar`, `foo bar`, `foo/bar` | `foo bar` |
| `update:route` | `update route` |
| `snake_and-kebab` | `snake and kebab` |
| `HTTPServer` | `http server` |
| `getHTTPResponse` | `get http response` |
| `utf16Offset` | `utf16 offset` |
| `int64` / `Int64Value` | `int64` / `int64 value` |
| `v2beta` | `v2beta` |
| `1st` | `1st` |
| `OAuth2Token` | `o auth2 token` |
| `o_auth` | `o auth` |
| `TableRow` | `table row` |
| `ABC` | `abc` |
| `__x__` | `x` |
| `Écoute` | `écoute` |
| `-` / `""` / `+-` / `€` | `minus` / `empty` / `plus minus` / `value` |

The table is the unit test `name::tests::split_table`.

**Uniqueness.** Type and operation names are unique by `key()` across the
IR. Field, variant, enum-variant, parameter, form-part and response-header
names are unique by `key()` within their scope. The key ignores word
boundaries. Two names with different keys therefore stay different in
**every** casing above, and when compared case-insensitively. For example,
`a_1_b` (words `a 1 b`) and `A1B` (words `a1 b`) both give `A1B` in
PascalCase, so they collide. Names that differ only in where a word starts
(`foo bar` and `foobar`) collide too.

- The normalizer appends a numeric word to a collision it finds while
  building (`a1 b 2` → `A1B2`) and reports `I-NAME-COLLISION`.
- A rename that creates a collision (`x-geirs-name`, `[names]`,
  `[targets.names]`) is an `E-NAME-COLLISION` error.
- The `name-casing` fixture shows both cases.
- A plugin's own escaping (reserved words, digit prefixes, suffixes for
  shadowed names) can create collisions. The plugin must report them.

**The IR does not escape reserved words.** `type`, `self`, `None` and
`default` reach plugins as plain words. A plugin must escape them (see the
`reserved-words` fixture).

## 4. Types

```rust
pub struct TypeDef {
    pub name: Name,
    pub doc: Doc,                          // title → summary (unless it only repeats the name), description, examples
    pub deprecated: bool,
    pub origin: TypeOrigin,                // component | hoisted | derived
    pub source: Pointer,
    pub recursive_via: Vec<TypeEdge>,      // §8
    pub usage: Usage,                      // json | form | param_or_header (§4, "Usage")
    pub constraints: Constraints,          // §5b, mostly on aliases
    #[serde(flatten)]
    pub kind: TypeKind,                    // struct | enum | tagged_union | untagged_union | alias | tuple
}
```

`TypeId` is the key in `types`. For a component it is the component name
verbatim (`BlockObject`, even `a/b~c`). For a hoisted or derived type it is
the PascalCase name (`BatchOpMove`). Ids are stable, and config refers to
types by id. **A plugin must emit `name`, never the id.**

`origin` has three values:

- `component`: a schema under `components/schemas`.
- `hoisted`: an inline object, enum or union that the normalizer gave its
  own name.
- `derived`: a type the normalizer builds with no single schema behind it.
  Examples are a union payload with the tag property stripped and an
  `allOf` distributed over a union.

**Invariant:** a type definition is never nullable. Nullability lives at the
use site ([§6](#6-nullability)).

### Struct

```json
{"kind": "struct",
 "fields": [{"wire_name": "dry_run", "name": {"original": "dry_run", "words": ["dry", "run"]},
             "ty": {"kind": "primitive", "type": "bool"},
             "presence": "optional", "nullable": true,
             "source": "#/components/schemas/ManifestUploadForm/properties/dry_run"}],
 "additional": {"kind": "primitive", "type": "any"}}
```

`Field { wire_name, name, ty, presence, nullable, default, fixed, doc,
deprecated, read_only, write_only, constraints, source }`. Fields are in
spec order. After `allOf` flattening they are in member order. `additional`
is set when the schema declares `additionalProperties` as a schema (its
type) or as `true` (`any`). It is absent when `additionalProperties` is
absent or `false`. A plugin should always tolerate unknown properties when
decoding. `additional` says whether to **keep** them. `default` is verbatim
JSON and may be `null`.

**`fixed`** ([normalize-fixed-tag-fields](../adr/normalize-fixed-tag-fields.md)) is the only value
the field carries. It is set on the tag field of a component that is a
member of internally tagged unions, when every such union gives the
component the same tag value. **Invariant:** `fixed` is a JSON string (an
integer for an integer field), and the field is not nullable. Otherwise
the normalizer reports `E-IR-INVALID`. The field stays on the wire. Every
plugin must follow these rules:

- The caller never supplies the field. It is not an argument of a
  constructor, builder or initializer.
- Encoders always write the field.
- Decoders accept the field and do not reject another value.

A plugin that ignores `fixed` stays correct and keeps the old API.

**`read_only` / `write_only`.** The IR keeps one model per schema and
carries these as flags. Every plugin must **never send a `read_only` field**:
skip it when encoding a request. The other rules:

- A required `read_only` field stays required when decoding.
- A `write_only` field may be absent from responses. A plugin that cannot
  express "required only when sending" makes the field optional and
  documents it.

The features `read_only_fields` and `write_only_fields` flag their use.
A normalizer option could split schemas into request and response models,
as hey-api does by default. It would add types without changing the IR's
shape.

### Usage

```rust
pub struct Usage { pub json: bool, pub form: bool, pub param_or_header: bool }
```

The normalizer computes `Usage` on the final IR from what references each
type:

- `json`: reachable from a JSON request or response body, a standalone
  schema or `keep_types`.
- `form`: reachable from a `multipart/*` or
  `application/x-www-form-urlencoded` body (its schema or its parts).
- `param_or_header`: reachable from a parameter or response header.

A **form-only** type (`form && !json`, feature `form_only_types`) is only
ever sent as a form body. Acme's `ManifestUploadForm` is one: it holds the
multipart fields of `POST /shipments/import/manifest`, with a required
binary `file`. A model backend must emit a form-only type **without a JSON
codec**. It must map `Primitive::Binary` fields to the language's file or
upload type (`bytes | IO[bytes]`, an `io.Reader`, bytes or a stream). A
transport builds the request from the operation's `FormPart`s (names,
requiredness, per-part content types). Raw bytes in a type used as JSON, or
in a JSON body, raise `W-BYTES-IN-JSON`. JSON has no binary encoding, and
`format: byte` (base64) is the JSON form.

### Enum

```json
{"kind": "enum", "repr": {"type": "integer", "bits": 32, "signed": true},
 "variants": [{"value": -1, "name": {"original": "-1", "words": ["minus", "1"]}}], "open": true}
```

`repr` is `{"type": "string"}` or `{"type": "integer", bits, signed}`.
`value` is a JSON string or integer. Alternative names come from the value, or
from `x-enum-varnames` / `x-enumNames`. Variant descriptions come from
`x-enum-descriptions`. An `enum` that contains `null` makes the *use*
nullable, and the normalizer removes the `null`. A `oneOf` whose members
are all single string constants (documented enums) is also an enum. The
normalizer drops duplicate values.

**Closed enums** (`open: false`, the default): decoding a value the enum
does not list fails. **Open enums** (`x-geirs-open: true`): decoding an
unknown value must not fail. A plugin must keep an `Unknown(value)`
fallback that preserves the value.

### Alias

`{"kind": "alias", "target": <TypeRef>}` is a component schema that is a
primitive, array, map or `$ref`. `Paragraph: {type: object}` becomes
`alias map<any>`. `Wrapper: {allOf: [$ref: Base]}` becomes `alias Base`.
The exception is a single-member `allOf` over a polymorphic base
([§7](#inherited-unions-allof-polymorphism)). It is a struct, not an alias
of the union.

**Invariant:** following alias targets from any alias, through `Nullable`,
ends at a type that is not an alias or at an array, a map or a primitive.
It never comes back to the alias. A plugin can follow an alias chain without a
depth limit. A spec whose `$ref`s, single-member `allOf`s or nullable
`oneOf`s loop is `E-REF-CYCLE`.

An alias can carry `TypeDef.constraints` (`Slug: {type: string, pattern:
…}`). A plain type alias (Go `type A = B`, a Kotlin or Swift `typealias`, a
Rust `type`) cannot carry them, so a backend that validates needs a distinct
type for an alias with constraints.

### Tuple

```json
{"kind": "tuple",
 "items": [{"name": {"original": "item0", "words": ["item", "0"]},
            "ty": {"kind": "primitive", "type": "number", "bits": 64},
            "source": "#/components/schemas/Point/prefixItems/0"},
           {"name": {"original": "item1", "words": ["item", "1"]},
            "ty": {"kind": "nullable", "inner": {"kind": "primitive", "type": "string"}},
            "source": "#/components/schemas/Point/prefixItems/1"}]}
```

A tuple is a JSON array of **exactly N items**, each position with its own
type (`prefixItems`). `TupleItem { name, ty, doc, constraints, source }`.

- **Wire format.** Encoders must write all N positions (`null` for a
  nullable position holding nothing). Decoders must reject any other
  length. A tuple is never a variadic list and never has optional trailing
  positions.
- **Names.** Positions are named `item <i>`, 0-based (`item_0`, `Item0`,
  `item0`), so they are unique by `key()`. Two things rename a position:
  - `x-geirs-name` on the `prefixItems` entry.
  - A `[names]` key `field:<TypeId>.<index>`. An index past the last
    position is `E-RENAME-UNKNOWN`. A tuple has no wire names, so the key
    is not ambiguous with a struct field.

  A schema title goes to the position's `doc`, never to its name. A plugin
  that cannot name a position (a Rust tuple struct, a Python `tuple[...]`)
  uses the index.
- **Types.** `ty` is a nested position, so it may be `TypeRef::Nullable`
  (`prefixItems: [{type: [string, 'null']}]`). The normalizer hoists an
  inline object, enum or union at a position under `<Parent>Item<i>`.
  `constraints` are the position's own (`minLength` of the string at
  position 1). The tuple's own `minItems` and `maxItems` are not carried,
  because the length rule implies them.
- **Accepted input.** `type: array` (or no `type`) with `prefixItems` and
  `items` absent, `false`, `true` or `{}`. A schema can still allow other
  lengths: it has no `minItems`, or `minItems` below N, or neither
  `items: false` nor `maxItems <= N`. The normalizer generates the
  fixed-length tuple and reports `W-TUPLE-LENGTH-FIXED`. These are
  `E-SCHEMA-UNSUPPORTED`:
  - `items: <schema>` next to `prefixItems` (a variadic tail).
  - `maxItems < N`.
  - `minItems > N`.
  - A cycle formed only by tuple positions, union variants and aliases,
    with no struct field, array or map on it (see §8).

  `additionalItems` and the array form of `items` are also errors.
- **Parameters and headers.** A tuple travels as JSON text like a union
  (`ParamShape::Json`).
- **Feature.** `tuples` is a type feature. A model backend that cannot
  express fixed-length arrays leaves it out of `supports()` and gets
  `E-CAPABILITY-MISSING`.

### Tagged and untagged unions

See [§7](#7-unions).

## 5. Type references

```rust
pub enum TypeRef {
    Named { id: TypeId },
    Array { items: Box<TypeRef> },
    Map { values: Box<TypeRef> },          // JSON object as dictionary, string keys
    Nullable { inner: Box<TypeRef> },      // nested positions only (§6)
    Primitive(Primitive),
}
pub enum Primitive {
    String { format: Option<StringFormat> },
    Integer { bits: u8, signed: bool },    // bits: 8 | 16 | 32 | 64
    Float { bits: u8 },                    // 32 | 64
    Bool,
    Binary,                                // raw binary data (not base64)
    JsonValue,                             // any JSON value, null included
}
```

JSON: `{"kind": "named", "id": "Foo"}`, `{"kind": "array", "items": …}`,
`{"kind": "primitive", "type": "string", "format": "date-time"}`.

| OpenAPI | TypeRef |
|---|---|
| `type: string` | `String { format: None }` |
| `format: date-time`, `date`, `time`, `duration`, `uuid`, `uri`, `email`, `hostname`, `ipv4`, `ipv6`, `password`, `decimal` | `String { format }` (`StringFormat`, serialized as the format string) |
| any other `format` on a string | `String { format: Other("…") }` |
| `format: byte`, `contentEncoding: base64` | `String { format: byte }` (base64 text) |
| `format: binary`; `contentMediaType` (non-text, no encoding) | `Binary` |
| `type: integer` (no format) | `Integer { bits: 64, signed: true }` |
| `format: int8/int16/int32/int64` | `Integer { bits, signed: true }` |
| `format: uint8…uint64` | `Integer { bits, signed: false }` |
| any integer with `minimum >= 0`, unless `[normalize] unsigned_from_minimum = false` | `signed: false` (utoipa marks Rust unsigned types this way) |
| `type: number` / `format: double` / `format: float` | `Float { 64 }` / `{ 64 }` / `{ 32 }` |
| `type: boolean` | `Bool` |
| `type: array` (`items` absent → `any`) | `Array` |
| `type: array` with `prefixItems` (fixed length, §4 "Tuple") | `Named` → `tuple` |
| `type: object` with `properties` | `Named` → hoisted `struct` |
| `type: object`, no properties, `additionalProperties: S` | `Map { S }` |
| `type: object`, no properties, no `additionalProperties` (or `true`) | `Map { any }` |
| `type: object`, no properties, `additionalProperties: false` | `Named` → empty `struct` |
| `{}`, `true`, no type | `JsonValue` |
| `enum`, `const` | `Named` → `enum` |
| `type: [A, B]` (several non-null types) | `Named` → `untagged_union` + `W-SCHEMA-MULTI-TYPE` |
| `$ref` to a component | `Named { id: <component> }` |
| `$ref` to any other location | the target, lowered in place (hoisted if it defines a type; memoized by pointer) |
| `$ref` to a schema in another file | the schema is merged into `#/components/schemas/<Name>` by the loader (memoized per file and unit; `Name`, then `<file>_<Name>`, then `Name2`, … on a collision), then as a `$ref` to a component |

`propertyNames: {type: string}` is accepted, because map keys are strings.
Any other `propertyNames` is ignored with `W-SCHEMA-PROPERTY-NAMES-IGNORED`.

The normalizer reads `patternProperties` and `unevaluatedProperties` as
`additionalProperties`. The IR has no construct for them.

- `patternProperties` gives the value type of the other properties.
  - All patterns must share one schema. Otherwise the values are `any`.
  - The key patterns are not checked (`W-SCHEMA-PATTERN-KEYS-IGNORED`).
  - Without `properties`, the schema is a `Map { S }`.
  - With `properties`, it is a struct whose `additional` is `S`. This
    also holds next to `additionalProperties: false`.
  - `additionalProperties: true` keeps `any`.
  - A different `additionalProperties` schema is `E-SCHEMA-UNSUPPORTED`.
- `unevaluatedProperties` is `additionalProperties` of the schema it sits
  on. For an `allOf`, that schema is the merged composite. `false` closes
  the struct. A different `additionalProperties` beside it is
  `E-SCHEMA-UNSUPPORTED`. Two different schemas across `allOf` members are
  `E-ALLOF-CONFLICT`.
- `unevaluatedItems: false` only narrows (`W-SCHEMA-NARROWING-IGNORED`).
  `unevaluatedItems: <schema>` would add a variadic tail and is
  `E-SCHEMA-UNSUPPORTED`.

## 5b. Constraints

The IR carries validation keywords and does **not enforce** them. A plugin
validates only when the target's `validation` is on. The shared target
option is `validation = "off" | "on"` (`geirs_plugin::CommonOptions`). It
defaults to `on` for a model backend that implements validation and `off`
for the others. Constraints never change the type a value
maps to.

```rust
pub struct Constraints {
    pub minimum, maximum, exclusive_minimum, exclusive_maximum, multiple_of: Option<Number>,
    pub min_length, max_length: Option<u64>, pub pattern: Option<String>,   // ECMA-262, verbatim
    pub min_items, max_items: Option<u64>, pub unique_items: bool,
    pub min_properties, max_properties: Option<u64>,
    pub items: Option<Box<Constraints>>,   // of array items
    pub values: Option<Box<Constraints>>,  // of map values
}
```

Constraints sit where the schema is used: `Field.constraints`,
`Param.constraints`, `FormPart.constraints` and `ResponseHeader.constraints`. `TypeDef.constraints`
holds the constraints of a named type's own schema, such as an alias
`Slug: {type: string, pattern: …}`. A `$ref` field carries no copy of its
target's constraints. OpenAPI 3.0's boolean `exclusiveMinimum: true` with
`minimum: 5` becomes `exclusive_minimum: 5`. Empty constraints are omitted
from the JSON. The one exception: `minimum >= 0` makes an integer unsigned
(§5), unless `[normalize] unsigned_from_minimum = false`. See the
`constraints` and `constraints-3.0` fixtures.

## 6. Nullability

Pass 2 folds every way of saying "or null" into a flag. It removes `null`
from the schema:

| Spec | Result |
|---|---|
| `type: [X, "null"]` (3.1) | `X`, nullable |
| `nullable: true` (3.0) | nullable |
| `enum: [a, b, null]` | `enum [a, b]`, nullable |
| `oneOf`/`anyOf: [{type: null}, X]` (any order) | `X`, nullable; the wrapper's description/default win |
| `oneOf`/`anyOf: [{type: null}, X, Y]` | union of `X`, `Y`, nullable |
| `allOf: [$ref] + nullable: true` / `allOf: [$ref, {nullable: true}]` | the ref, nullable |
| `$ref` to a nullable component | nullable at the use site |
| `type: "null"` alone | `any`, nullable, `W-SCHEMA-NULL-ONLY` |

Where the flag goes:

- The flag is `Field.nullable`, `Param.nullable`, `FormPart.nullable`,
  `ResponseHeader.nullable`, or `nullable` on JSON bodies and responses. **Invariant:** the `ty` next to
  such a flag is never `TypeRef::Nullable`.
- `TypeRef::Nullable` appears only in nested positions: array items, map
  values, `additional`, alias targets, `Value` union payloads and untagged
  variants. It is never nested twice.

**The four-state matrix.** Every language plugin must document its mapping
and pass the shared round-trip fixture:

| `presence` | `nullable` | JSON | Rust | Python (pydantic2) | Python (dataclasses) | Go | Swift | Java | TypeScript | Kotlin |
|---|---|---|---|---|---|---|---|---|---|---|
| required | false | present, non-null | `T` | `T` | `T` | `T` | `T` | `T` (primitive for scalars) | `T` | `T` |
| required | true | present, may be `null` | `Option<T>` | `T \| None` (no default) | `T \| None` (no default) | `*T` | `T?` | boxed `T`, may be `null` | `T \| null` | `T?` |
| optional | false | may be absent | `Option<T>` + skip | `T \| None = None` + exclude unset | `T \| None = None` (`None` not sent) | `*T`, left out when `nil` | `T?` | boxed `T`, `null` not sent | `x?: T` | `T? = null`, not sent |
| optional | true | absent ≠ `null` ≠ value | `Option<Option<T>>` | `T \| None = None` + `model_fields_set` | `T \| Unset \| None = UNSET` | `Nullable[T]` | `Nullable<T>` | `Nullable<T>` | `x?: T \| null` | `Nullable<T> = Nullable.Absent` |

See the `nullable-matrix` fixtures (3.1 and 3.0 syntax).

## 7. Unions

```rust
pub struct TaggedUnionDef { pub style: TagStyle, pub variants: Vec<UnionVariant>, pub open: bool }
pub enum TagStyle { Internal { tag }, External, Adjacent { tag, content } }
pub struct UnionVariant { pub tag_value: String, pub name: Name, pub payload: VariantPayload, pub doc: Doc }
pub enum VariantPayload {
    Struct { id },      // a struct type
    Union { id },       // another (internally tagged) union: nested union
    Value { ty },       // any other value (external/adjacent only)
    Unit,               // no payload
}
pub struct UntaggedUnionDef { pub variants: Vec<UntaggedVariant { name, ty }> }
```

### Wire formats

| Style | Alternative `v` with payload `p` | Unit variant |
|---|---|---|
| `internal {tag}` | `{"<tag>": "v", ...fields of p}` | `{"<tag>": "v"}` |
| `external` | `{"v": p}` | `"v"` |
| `adjacent {tag, content}` | `{"<tag>": "v", "<content>": p}` | `{"<tag>": "v"}` |
| untagged | `p` (decoders take the best fit, see below) | — |

**Invariants (internal style):**

- Payloads are `Struct`, `Union` or `Unit`, never `Value`.
- A `Struct` payload never has a field whose `wire_name` is the tag. The
  normalizer strips it and makes a `derived` copy of the referenced struct,
  one per component and tag, which every union that uses that component
  shares. It reports `I-UNION-TAG-FIELD-STRIPPED`, or `W-UNION-TAG-SHADOWS-FIELD`
  when the stripped property carried other data.
- A `Union` payload is an internally tagged union whose tag differs from the
  tag of **every** enclosing union, so a decoder reads each tag once.
  A plugin must write its own tag and fields beside the outer tag:
  `{"category": "text", "type": "text_insert", "pos": 3}`.

**Closed unions** (`open: false`, the default): decoding an unknown tag
fails. **Open unions** (`x-geirs-open: true`): decoding an unknown tag must
not fail. A plugin must keep an `Unknown` variant that holds the raw JSON.

**Untagged unions:** a decoder gives each variant a score, then tries the
variants from the highest score to the lowest. Equal scores keep the order
of the variants. The first variant that decodes wins.

- `object_shapes` returns the forms of JSON object a type decodes. Each shape
  has the keys it needs (`required`) and the keys it knows. A struct has one
  shape. A union has the shapes of each of its variants.
- `needed_keys` returns the keys a struct needs: its required keys, except
  fixed fields, nullable fields and fields whose type is an alias of a
  nullable type. Many decoders read a missing nullable key as `null`.
- A struct with `additional`, a map, any JSON value and the unknown case of
  an open tagged union know every key.
- A type that a target's `[targets.types]` replaces knows every key and needs
  none: it decodes as code the generator does not see. `EmitCtx::untagged_plan`
  applies this in every language.
- A shape matches when all the keys it needs are present. A variant's score
  is the largest number of the object's top-level keys that one of its
  matching shapes knows. It is 0 when no shape matches, and for a value that
  is not an object.
- Compute every score before decoding. Decoding a variant to compare it with
  a later one takes exponential time on a recursive union.
- When at most one variant can be an object, the keys cannot decide: the
  decoder tries the variants in order (`UntaggedPlan::best_fit` is false).
  pydantic counts object variants of one Python type once, because its `|`
  union keeps one of them.
- Go also checks the keys of nested types before it decodes, and breaks ties
  by the keys that each variant drops (ADR `normalize-union-classification`).
- Nested keys and the values of tags do not count.
- Array variants of different item types are not told apart by their items.
  Every array has score 0, so the first array variant decodes any array
  that its items allow, and an encoder uses it for every array. A later
  array variant can only decode an array that the earlier ones reject. A
  plugin may omit the encoder branch of a variant that an earlier one
  already takes. Go still picks by the item keys, as it does for nested
  types.

**Invariant:** following variants and alias targets from an untagged union,
through `Nullable`, never comes back to it. A decoder would follow such a
cycle without reading any more of the value, so the normalizer reports
`E-UNION-CYCLE` on a union of the cycle, with the path. Every union on a
cycle is named in at least one error. A cycle is valid when it goes through:

- a property or `additional` of a struct, an array or a map;
- the content of an external or adjacent variant.

A cycle through internally tagged variants alone always reads a tag twice, so
the normalizer reports it with `E-UNION-NESTED-INVALID` (§7).

A cycle of untagged unions and tuple positions is an error on the tuple
(§8).

`I-UNION-VARIANT-OVERLAP` names each pair of struct variants (through
aliases and nullable wrappers) where all the required properties of the
earlier one are properties of the later one. A value of the later one may
then also decode as the earlier one.

### Classification (pass 4)

For a `oneOf`/`anyOf` with several non-null members, the first matching
rule wins:

1. **Nullable wrapper**: one non-null member is left after pass 2. The
   schema is not a union.
2. **Explicit `discriminator`** gives `internal {tag: propertyName}`. Tag
   values come from these sources, in order:
   1. `mapping`, with `$ref` or bare schema names. Several values for one
      schema share one payload.
   2. The variant's single-value `enum`/`const`.
   3. The component name of a `$ref` variant.
3. **Inferred internal**: every variant is an object (inline, `$ref`, or
   `allOf`). Some property is required in all of them with a single-value
   string `enum`/`const` (also through a `$ref` to a one-value enum), and
   the values are distinct. The first such property in the first variant is
   the tag. *Adjacent refinement:* every variant has only the tag plus one
   property with a shared name `c`, and at least one `c` is not an object.
   The union is then `adjacent {tag, content: c}`. The wire format is
   identical. The refinement only avoids wrapper structs around scalars.
4. **External**: every variant is an object with exactly one required
   property and nothing else, or a single string constant (unit variant).
   The keys differ.
5. **Enum**: every variant is a single string constant.
6. **Untagged** otherwise, with `W-UNION-UNTAGGED`. A plugin may reject the
   `untagged_union` feature.

Spec snippets (from the fixtures):

```yaml
# internal, inferred (tagged-union-internal-inferred) → Shape { circle(ShapeCircle), point }
Shape:
  oneOf:
    - {type: object, required: [type, radius], properties: {type: {enum: [circle]}, radius: {type: number}}}
    - {type: object, required: [type], properties: {type: {enum: [point]}}}

# nested union through allOf (Acme RouteOperation) → payload {kind: union, id: StopOperation}
RouteOperation:
  oneOf:
    - allOf: [{$ref: '#/components/schemas/StopOperation'}, {type: object, required: [category], properties: {category: {enum: [stop]}}}]

# external (Acme ShipmentError) → {"Conflict": "message"}, payload {kind: value, ty: string}
ShipmentError:
  oneOf:
    - {type: object, required: [Conflict], properties: {Conflict: {type: string}}}

# adjacent (tagged-union-adjacent) → {"t": "text", "c": "hello"}
Message:
  oneOf:
    - {type: object, required: [t, c], properties: {t: {enum: [text]}, c: {type: string}}}
    - {type: object, required: [t], properties: {t: {enum: [ping]}}}
```

The normalizer hoists inline variant payloads as `<Union><TagValue>`
(`BatchOpMove`). A variant that is only the tag is `Unit`. A `$ref` variant
uses the referenced struct directly, unless the tag must be stripped.
Variant names come from the tag value, or from `x-geirs-name` on the
`oneOf` member, which also names a hoisted payload.

### Inherited unions (`allOf` polymorphism)

A component with a `discriminator` and **no** `oneOf`/`anyOf` is a
*polymorphic base*. The components that extend it with `allOf` are its
subtypes (OpenAPI's inheritance idiom). The base lowers to
`tagged_union {style: internal {tag}, open}` with flat variants. The IR has
no separate construct for it. The report class is `internal_inherited`, and
the base gets `I-UNION-INHERITED`, which lists the members.

```yaml
# tagged-union-allof-inheritance → Pet is a union {cat, dog, Puppy, Lizard}
Pet:
  type: object
  required: [petType, name]
  properties: {petType: {type: string}, name: {type: string}}
  discriminator: {propertyName: petType, mapping: {cat: Cat, dog: Dog}}
Cat:
  allOf: [{$ref: '#/components/schemas/Pet'}, {type: object, properties: {indoor: {type: boolean}}}]
Dog:   # an intermediate node: its own discriminator makes Dog a union too
  allOf: [{$ref: '#/components/schemas/Pet'}, {type: object, properties: {bark: {type: string}}}]
  discriminator: {propertyName: petType}
Puppy:
  allOf: [{$ref: '#/components/schemas/Dog'}, {type: object, properties: {ageWeeks: {type: integer}}}]
Lizard:
  allOf: [{$ref: '#/components/schemas/Pet'}]
```

```text
Pet    tagged_union internal(petType)
         cat    → struct PetCat    (derived: name, indoor)
         dog    → struct PetDog    (derived: name, bark)
         Puppy  → struct PetPuppy  (derived: name, bark, ageWeeks)
         Lizard → struct PetLizard (derived: name)
Dog    tagged_union internal(petType)   # dog → DogDog, Puppy → DogPuppy
Cat, Puppy, Lizard: plain structs, tag field included (`fixed`: "cat", "Puppy", "Lizard")
```

- **Subtype:** component `C` extends `P` when a top-level `allOf` member of
  `C` is a `$ref` to component `P`. In OpenAPI 3.1, `C` also extends `P`
  when `C` is a `$ref` to `P` with sibling keywords. Descendants are
  transitive. Only top-level `allOf` members count. A pure `$ref` alias is
  not a subtype.
- **Members**, in `components/schemas` order:
  - The descendants.
  - The mapping targets that are component schemas, even when they do not
    extend the base.
  - The base itself, when its `mapping` names it or when it is a subtype of
    another polymorphic base. An intermediate node is concrete.

  A root base that its `mapping` does not name is abstract and has no
  variant of its own.
- **Tag values** follow the explicit rule: `mapping` (several values may
  share one payload), else the subtype's single-value `enum`/`const` on the
  tag, else the component name. In a hierarchy, the *effective mapping* is
  the base's own mapping followed by the mappings of the other polymorphic
  bases that use the same `propertyName`: ancestors nearest first, then
  descendants. These extra mappings apply to the members that the base's
  own mapping does not name. That is how `Dog`'s union uses Pet's `dog`.
- **Payloads** are `derived` struct copies of the subtypes without the tag,
  as for an explicit `oneOf` (`I-UNION-TAG-FIELD-STRIPPED`,
  `W-UNION-TAG-SHADOWS-FIELD`). A subtype that is itself a polymorphic base
  gets a copy of its fields, never a payload pointing at its own union. It
  becomes `unit` when only the tag is left.
- Every `$ref: Base` means "any subtype". The subtypes stay ordinary
  structs that include the tag field, so a request can build one directly.
- A single-member subtype (`Lizard`) is flattened into a struct. Otherwise
  it would be an alias of the union, and its variant payload would point at
  a union (`E-UNION-PAYLOAD`).
- A base **with** `oneOf`/`anyOf` keeps the explicit list. The subtypes are
  not added to it.
- `x-geirs-inherit: false` on the base opts out. The base is not a
  polymorphic base and lowers as a plain struct. The normalizer drops its
  `discriminator` with no diagnostic. The schemas that `allOf` it are
  ordinary structs with its fields flattened in. A `$ref` to it means
  exactly that struct.

**Acme** classifies as follows (`crates/geirs-normalize/tests/acme.rs`):

- 7 nullable wrappers.
- 5 inferred internal (`type` ×3, `op` ×1, `kind` ×1).
- 2 internal through `allOf`: `RouteOperation` (tag `category`, nested-union
  payloads) and `PackageContent` (tag `type`, struct payloads).
- 2 external.
- 0 untagged.

## 8. Recursion

```rust
pub struct TypeEdge { pub slot: Slot, pub target: TypeId, pub through_collection: bool }
pub enum Slot { Field { wire_name }, Additional, Variant { tag_value }, UntaggedVariant { index }, AliasTarget, TupleItem { index } }
```

A type is recursive when it is in a strongly connected component of the type
graph that has a cycle. `recursive_via` lists **every** edge from the type
into its own component. A language that stores values inline must add
indirection on edges with `through_collection: false` (Rust `Box`, Swift
`indirect` or a class, Go pointer). Edges through arrays and maps are
listed for completeness. Examples from the `recursion` fixture:

- `Node.next → Node` (direct).
- `Tree.children → [Tree]` (through a collection).
- `A.b → B` and `B.a → A` (mutual).
- `Expr` → variant `add` → `ExprAdd` → fields `left`/`right` → `Expr`.

A tuple position cannot be boxed. The normalizer rejects a tuple that is
part of a cycle through a position (`member: tuple_item`,
`through_collection: false`) with `E-SCHEMA-UNSUPPORTED`, but only when the
cycle has no struct field, array or map on it. `A = [string, B]` with
`B = {a: A}` is accepted, because the field is boxed. A plugin can
therefore see a direct `tuple_item` edge. A required field typed as a
recursive tuple needs the same indirection as a required field typed as a
recursive struct.

## 9. Hoisting and names

| Where the inline schema is | Hoisted name |
|---|---|
| property `f` of type `P` | `<P><F>` |
| array items of property `f` | `<P><F>Item` |
| map values (`additionalProperties`) of property `f` | `<P><F>Value` |
| variant with tag value `v` of union `U` | `<U><V>` (external: `<U><Key>`) |
| untagged member `n` of union `U` | `<U>Variant<n>` |
| request body of operation `op` | `<Op>Request` |
| response `s` of operation `op` | `<Op><S>Response` (`201`, `2xx`, `default`) |
| parameter `p` of operation `op` | `<Op><P>` |
| `$ref` to a non-component location | its pointer's meaningful segments (`Outer/properties/inner` → `OuterInner`) |
| `allOf` distributed over union `U` | `<Name><Variant>` (`RichTextMention`) |

`<P>` is the parent's **name words** at hoisting time. Renames (§13) do not
cascade to hoisted children. The normalizer reserves component names first.
A hoisted name that collides gets a numeric suffix (`OrderStatus3`), never
the component.

**Stripped copies** of a component are named after it. The component
keeps its own name, so the copy takes a `Payload` suffix: `WeeklyPayload`
for `Weekly`.

**Union variant payloads** (wrapper structs, distributed `allOf` variants)
first try a `Variant` suffix. In Acme, `TrackerMessage`'s
variant `shipment:scan` wraps the component
`TrackerMessageShipmentScan`, so the wrapper is
`TrackerMessageShipmentScanVariant`. A number is the last resort.
`[names] "type:<id>"` can rename any of these types.

## 10. `allOf`

- **Single member** (`allOf: [$ref]`, with annotations or `nullable`)
  becomes the member. The wrapper's description and default apply to the
  use site.
- **Flatten**: all members merge into one struct, through `$ref`s and
  nested `allOf`. Properties are in member order, and `required` is the
  union. A property defined twice must be identical (ignoring annotations)
  or a plain `string` narrowed by an `enum`/`const`. Otherwise the result
  is `E-ALLOF-CONFLICT`. Annotations of the definitions merge:
  `readOnly`, `writeOnly` and `deprecated` are OR-ed, the later
  `description`, `title` and `default` win, `examples` concatenate and
  `x-*` keys merge with the later value winning. A property that is
  `readOnly` in one member and `writeOnly` in another is
  `E-ALLOF-CONFLICT`. A `false` member is `E-SCHEMA-FALSE`. Non-object
  members are `E-ALLOF-NON-OBJECT`. A `$ref` with `required` beside it
  (3.1) is a flatten of `allOf: [$ref, {required}]`, so the listed
  properties become required.
  [normalize-allof-merge](../adr/normalize-allof-merge.md)
- **Union + properties** outside a `oneOf` (`allOf: [$ref → internally
  tagged union, {props}]`, or `properties` next to a `oneOf`) is
  *distributed*. The result is a union with the same tag. Its variants are
  `derived` structs holding the variant's fields plus `props`
  (`I-ALLOF-DISTRIBUTED`). The `allof-union-distribute` fixture is an example. Anything else
  with a union member is `E-ALLOF-UNION`.
- **Union variant** `allOf: [$ref → union, {tag}]` inside a `oneOf` is a
  nested union ([§7](#7-unions)).
- **Polymorphic subtype**: a component whose top-level `allOf` names a
  polymorphic base ([§7](#inherited-unions-allof-polymorphism)) is
  flattened into a struct, even when that is its only member. It is not an
  alias of the base's union.
- An OpenAPI 3.1 `$ref` with sibling keywords behaves like
  `allOf: [$ref, siblings]`.

## 11. Operations

```rust
pub struct Operation {
    pub id: OperationId,             // operationId, or `<method>_<path words>` (I-OPERATION-ID-SYNTHESIZED)
    pub name: Name, pub tags: Vec<String>, pub method: HttpMethod,
    pub path: PathTemplate,          // template + [Literal{value} | Param{wire_name}] segments
    pub servers: Vec<Server>,        // operation/path-level; empty = info.servers
    pub params: Vec<Param>,          // path params first (template order), then spec order
    pub body: Option<RequestBody>,
    pub responses: Vec<Response>,    // spec order
    pub security: Vec<SecurityRequirement>,
    pub doc: Doc, pub deprecated: bool, pub source: Pointer,
}
```

**Parameters**: `Param { wire_name, name, location (path|query|header|cookie),
presence, style, explode, allow_reserved, ty, nullable, default, doc,
deprecated, source }`.

- The normalizer merges in path-level parameters. An operation-level
  parameter wins by name and location.
- `style` and `explode` are resolved. The default style is `simple` for
  path and header parameters, and `form` for query and cookie parameters.
  `explode` defaults to `true` for `form` only.
- Path parameters are always required (`presence: required`). A path parameter without the flag
  raises `W-PATH-PARAM-OPTIONAL`.
- `deepObject` requires an object type (`map` or struct), seen through aliases.
- The header parameters `Accept`, `Content-Type` and `Authorization` are
  dropped with `W-PARAM-IGNORED`, because OpenAPI says to ignore them.
- A parameter with `content` is `E-PARAM-INVALID`.

**Request body**: `RequestBody { presence, contents: [BodyContent {
content_type, kind, examples }], doc }`. It has one entry per content type,
in spec order. A client picks the first content type it supports.

| Content type (case-insensitive, parameters ignored) | `BodyKind` / `ResponseKind` |
|---|---|
| `application/json`, `*/*+json`, `text/json` | `json { ty, nullable }` (no schema → `any`) |
| `multipart/*` | body: `multipart { id?, parts }`; response: `binary` + `W-RESPONSE-CONTENT-RAW` |
| `application/x-www-form-urlencoded` | body: `form_url_encoded { id?, parts }` (one part per form field); response: as above |
| `text/*` | `text` |
| anything else (`application/octet-stream`, `application/zip`, …) | `binary` |

`FormPart { wire_name, name, ty, presence, nullable, content_type, doc }`:

- `ty` is `binary` for file parts. An array means a repeated part.
- `content_type` is `encoding.<part>.contentType`.
- `schema` is the struct id when the body schema is a `$ref`.

A request body in a non-JSON, non-form format with a non-string schema is
`E-REQUEST-CONTENT-UNSUPPORTED`. The same content in a response is read as `binary`
with `W-RESPONSE-CONTENT-RAW`.

**Responses**: `Response { status, contents, headers, doc }`. `status` is
`{kind: code, code: 200}`, `{kind: range, first_digit: 4}` (`4XX`) or
`{kind: default}`. `contents` is empty for a response without a body
(`204`). `headers` lists the declared response headers and skips
`Content-Type`: `ResponseHeader { wire_name, name, ty, presence, nullable,
doc, constraints, source }`. A header cannot carry JSON `null`, so a
`nullable` header is treated like an absent one, as for parameters.

**`default` and success.** An operation whose only response is `default`
documents no 2xx status, so a client treats any 2xx as success and decodes
it as the `default` payload; any other status is the typed `default` error.
Beside a documented 2xx, `default` only types the errors, and a 2xx the
operation does not document is an unexpected status with the raw body. The
IR keeps the single `default` response; the shared planner derives the `2XX`
success.

**Streaming responses.** On a **2xx** response, the media types below are
read as streams, not as text or bytes. On other statuses, `text/event-stream`
is `text` and the JSON-lines types are `binary`. Request bodies are never
streams.

| Content type | `ResponseKind` |
|---|---|
| `text/event-stream` | `event_stream { data, events }` |
| `application/x-ndjson`, `application/ndjson`, `application/jsonl`, `application/x-jsonlines`, `application/json-seq`, `*/*+json-seq` | `json_lines { item, nullable }` |

```rust
EventStream { data: EventData, events: Vec<NamedEvent> }   // events omitted when empty
JsonLines   { item: TypeRef, nullable: bool }              // item never Nullable
EventData   = Text | Json { ty: TypeRef, nullable: bool }  // ty never Nullable
NamedEvent  { wire_name: String, data: NamedEventData }    // Json | Text | Absent
```

The item type comes from `itemSchema` on the media type. `itemSchema` is an
OpenAPI 3.2 keyword. The loader accepts it in 3.0 and 3.1 documents too,
without `W-SPEC-UNKNOWN-FIELD`. Without `itemSchema`, the item type comes
from `schema`, and the normalizer reports `I-STREAM-ITEM-SCHEMA`. The
normalizer reads the schema as follows:

- *JSON lines*: an `array` schema stands for its `items`. Any other schema
  is one item. No schema is `any`.
- *SSE* (server-sent events):
  - An object whose properties are only `event`, `data`, `id` and `retry`,
    and that has `data` or `event`, is an **event object**. The normalizer
    always reads the `itemSchema` of an SSE stream this way when it is one.
  - A `oneOf`/`anyOf` of event objects is a union of **named events**.
  - Any other `schema` is the schema of `data`. An `array` schema stands
    for its items.
  - No schema means text.
- An event's `data` is `Json` in three cases: its schema has
  `contentSchema` (the type), or `contentMediaType` containing `json`
  (`any`), or a structured schema (object, array, `$ref`). It is `Text` for
  `string` or no schema. A non-JSON `contentMediaType` on a non-string
  schema is `E-STREAM-INVALID`.

**Named events.** Events are named when every member of the union has an
`event` property with a single `const` or one-value `enum`. A lone event
object counts when its `event` is such a constant. For named events, the
normalizer builds a derived type named `<operation> event`. It is an
adjacently tagged union (`tag: "event"`, `content: "data"`) with one variant
per event, closed unless the union schema says `x-geirs-open: true`
([ir-closed-enums-and-unions](../adr/ir-closed-enums-and-unions.md)).
Variants are named from the event ([`Name::for_value`]), so `[names]
variant:` overrides work. The variant payload is:

- the `data` type (`Value`, or `Struct`/`Union` for a named type);
- `Value { string }` for text data;
- `Unit` for an event without `data`.

The response is then `EventStream { data: Json { ty: Named(<that union>) },
events }`, with one `NamedEvent` per variant, in the union's order. `events`
is empty **iff** the stream is not by-event. Pass 8 checks that the union
matches.

**Runtime contract.** The contract is the same in every language. Each
transport inlines a small decoder ([plugin-inlined-runtime](../adr/plugin-inlined-runtime.md)).

*SSE* parsing follows the WHATWG rules:

- Read lines ending in `\n`, `\r\n` or `\r`.
- Skip lines that start with `:`.
- Split `field:value`. Drop one leading space of the value.
- Join several `data` lines with `\n`.
- Dispatch on a blank line. **Never dispatch an empty `data` buffer.**
- The event name is `message` when no `event:` line came.

Each dispatch yields a generic `SseEvent<T> { event: String, data: T, id:
Option<String>, retry: Option<u64> }`.

- `id` is the *last event ID* in effect at dispatch. It persists across
  events, as the spec says.
- `retry` is in milliseconds. It is set only on the event whose block
  carried a valid `retry:` line.
- `data` is decoded by the stream's `EventData`. `Text` is the raw string.
  `Json` goes through the model codec's `decode_json`.

For a by-event stream, the runtime first builds the JSON value
`{"event": <name>, "data": <parsed JSON | raw string | absent>}`. The shape
follows the matching `NamedEvent`. An event that no `NamedEvent` names gets
the raw string. The runtime then decodes that value with the union codec:
an open union yields its `Unknown` variant, a closed one fails.

A block without any `data` line is not dispatched. An event declared with
`none` data (a bare `event: done`) must therefore still carry a `data:`
line, possibly empty, on the wire to arrive. Its data is ignored. A stream
that ends mid-event discards the incomplete block. Reconnection is out of
scope. Callers resume with `Last-Event-ID`.

*JSON lines* are split on `\n`. The decoder trims a trailing `\r` and a
leading `\x1E` (the RFC 7464 record separator) and skips blank lines.
NDJSON, JSON Lines and single-line JSON text sequences therefore share one
decoder. Multi-line `json-seq` records are not supported. Each line is
decoded with `decode_json` into the item type.

A transport raises status errors before it returns a stream. The stream
raises decode and transport errors per item.

Request side: a streaming call sends `Accept: <the streaming content type>`
(`geirs_plugin::client::accept_header`).

A streaming 2xx response must be the only 2xx response of its operation
(`E-STREAM-INVALID`).

**Alternatives.** A response can offer JSON (or another primary content,
`Response::primary_content`: the JSON content, else the first) and also a
stream. It raises `I-STREAM-ALTERNATIVE`. The IR keeps both contents. The
primary content decides the operation's method. The stream raises no
streaming feature, so a transport that cannot stream keeps generating the
JSON method only. A transport that streams also generates `<operation>
stream` per request content. It takes the same arguments and body. It
sends `Accept: <the stream's content type>` and returns the stream of the
first streaming content. The helpers are
`geirs_plugin::client::stream_alternative`, `op_stream_alternative`,
`plan_responses_with(.., Alternative::Stream)` and `OpPlan::stream`. The client
never sets a `stream: true` request field. Callers do. A plugin must name
every primary method first, then the stream variants, numbered when the
name is taken.

**Stream handle.** Every stream exposes:

- the response status;
- the raw headers, case-insensitive. Declared response headers are not
  typed on a stream. The method docs list their names;
- the *last event ID*, per the WHATWG rules. It updates at each dispatch
  block end from the id buffer, even when the block has no `data`. An
  incomplete trailing block does not count;
- the latest valid `retry:` value (SSE only).

The client does not reconnect. Callers resume with a `Last-Event-ID`
request header.

**Security**: `security` is a list of alternatives. A client must apply
each `SecurityRequirement { schemes: [SchemeUse { scheme, scopes }] }` in
full. A requirement with **no** schemes means anonymous access is allowed
(Acme's public tracking endpoint: `security: [{}]`). An empty list means no auth.
Operation `security` overrides the document default.

## 12. Security schemes

`SecurityScheme { id, name, kind, doc, source }`. `kind` has the tag `type`
and these values:

- `api_key { wire_name, location: header|query|cookie }`
- `http_bearer { bearer_format? }`
- `http_basic`
- `oauth2 { flows }` and `open_id_connect { url }`. The IR records them.
  Clients take a ready token.
- `mutual_tls`

Other HTTP schemes and unknown types are `E-SECURITY-UNSUPPORTED`. Acme
uses one cookie API key (`session_cookie`).

## 13. Filters, overrides and extensions

These inputs come from `geirs.toml` and are target-neutral.
`geirs_plugin::generate` makes the target's copy of the IR with
`geirs_normalize::retarget`. It applies the per-target `[targets.names]`
with the same rules, re-checks `E-NAME-COLLISION`, and drops the operations
the transport cannot stream (`streaming = "warn"` or `"skip"`). It then
drops the types only those operations reached and recomputes `unreached_components`
and `usage`, so every invariant on this page holds for the IR a plugin
receives. `EmitCtx::type_expr` applies `[targets.types]`
(`docs/writing-a-plugin.md` §5).

- **`[normalize]`** has one key, `unsigned_from_minimum` (default `true`).
  While it is `true`, an integer with `minimum >= 0` is unsigned (§5), which
  is how utoipa marks Rust unsigned types. `false` leaves only the `uint*`
  formats.
- **`[filter]`** (pass 6) has these keys:
  - `include_tags`, `exclude_tags`, `include_operations`,
    `exclude_operations`.
  - `include_paths`: globs, where `*` matches within a segment and `**`
    across segments.
  - `standalone = "keep" | "drop" | ["Name", …]`.
  - `keep_types`.
  - `deprecated_operations = "drop" | "keep"`. The default is `drop`:
    operations with `deprecated: true` are left out with
    `I-OPERATION-DEPRECATED-DROPPED`, unless `include_operations` names them. Client
    code that calls a dropped operation fails to compile or type-check.

  The filter prunes types to what the kept operations reach, plus kept
  standalone schemas, plus `keep_types`, plus their references. Unknown
  entries raise `W-FILTER-UNKNOWN`. The normalizer identifies standalone
  schemas against **all** operations. After filtering, `unreached_components` lists
  the component schemas that no *kept* operation reaches.
- **`[names]`** (pass 7) maps a key to a new name, which the normalizer
  splits into words. The keys are:
  - `"type:<TypeId>"`
  - `"operation:<operationId>"`
  - `"field:<TypeId>.<wire_name>"`, or `"field:<TypeId>.<index>"` for a
    tuple position (0-based)
  - `"variant:<TypeId>.<tag or enum value>"`
  - `"param:<operationId>.<wire_name>"`

  An unknown target is `E-RENAME-UNKNOWN`. A new name with no letters or
  digits is `E-RENAME-INVALID`. `geirs.toml` rejects a malformed key when
  it loads. Ids and wire names never
  change.
- **Vendor extensions**:
  - `x-geirs-name: <string>` on a schema (type), property (field),
    operation, parameter, `oneOf` member (variant and its hoisted payload),
    or `prefixItems` entry (tuple position, also beside a `$ref`).
    `[names]` wins over it.
  - `x-geirs-ignore: true` on an operation, optional property, optional
    parameter, or component schema leaves the item out with `I-IGNORE-APPLIED`.
    The normalizer applies it while lowering, so ignored items never enter
    the IR. On a required item it is `E-IGNORE-INVALID`. An ignored
    component that is still referenced is also `E-IGNORE-INVALID`.
  - `x-geirs-open: true` on an enum or union opens it; `false` (the
    default) keeps it closed.
  - `x-geirs-inherit: false` on a component with a `discriminator` and no
    `oneOf`/`anyOf` makes it not an `allOf` polymorphic base (§7
    "Inherited unions").
  - `x-enum-varnames` / `x-enumNames`, `x-enum-descriptions` /
    `x-enumDescriptions` on enums.

## 14. Features

`Ir::features()` returns a `FeatureSet`: a list of `{feature, count,
sources}`, sorted by feature, with up to 5 sorted source pointers each. It
is computed from the IR's current content each time, so an edit can never
leave it stale. The IR does not store it, and `geirs ir dump` does not print
it. The capability check compares the type features with the model
backend's `supports()` and the other features with the transport's, and
names the sources when something is missing. A feature is something the IR
uses. A capability (`ModelCap`) is something a model backend provides to a
transport. The capability check (`E-CAPABILITY-MISSING`) covers both. The auth
features (`api_key_*`, `http_bearer`, `http_basic`, `oauth2`,
`open_id_connect`, `mutual_tls`) count only the schemes that some kept
operation's `security` references. A scheme that is only declared stays in
`security_schemes` and raises no feature. The features are:

`json_request_body`, `multipart_request_body`, `url_encoded_request_body`,
`binary_request_body`, `text_request_body`, `json_response`,
`binary_response`, `text_response`, `response_headers`,
`event_stream_response`, `json_lines_response` (transport features: a
streaming 2xx response of that kind), `path_params`,
`query_params`, `header_params`, `cookie_params`, `deep_object_params`,
`array_params`, `object_params`, `uncommon_param_styles` (label, matrix,
space/pipe delimited), `api_key_header`, `api_key_query`, `api_key_cookie`,
`http_bearer`, `http_basic`, `oauth2`, `open_id_connect`, `mutual_tls`,
`optional_auth`, `string_enum`, `integer_enum`, `tagged_union_internal`,
`tagged_union_external`, `tagged_union_adjacent`, `nested_union`,
`untagged_union`, `recursion`, `maps`, `tuples`, `additional_properties`,
`required_nullable`, `optional_nullable`, `nested_nullable`, `int64`,
`unsigned_integers`, `small_integers`, `float32`, `date_time`, `date`,
`time`, `duration`, `uuid`, `base64`, `binary_in_models`, `any_value`,
`constraints`, `read_only_fields`, `write_only_fields`, `form_only_types`.

## 15. Supported, ignored and unsupported input

- **OpenAPI** 3.0.x and 3.1.x, in JSON or YAML. The YAML parser is
  `serde_yaml_ng` (YAML 1.2): `yes` stays a string, and integer map keys
  such as `200:` are fine. Swagger 2.0 and other versions are `E-VERSION`.
- **`$ref`**: the loader accepts internal JSON pointers (`~0`/`~1`,
  percent-encoding) to anywhere in the document, including `$defs` and
  places inside other schemas. It also accepts `$ref`s to the components
  `parameters`, `requestBodies`, `responses`, `headers`, `examples`,
  `securitySchemes` and to path items. A plain-name anchor is
  `E-REF-INVALID`.

  **`$ref`s to local files** (`other.yaml#/Foo`, `schemas/pet.json`) are
  bundled by the loader when the spec is loaded from a path
  ([loader-external-refs](../adr/loader-external-refs.md)). The loader merges the content
  into the root document and rewrites every `$ref` to an internal pointer.
  Nothing after the loader sees another file.
  - The loader reads only regular files under the directory of the root
    spec. `..` and symlinks may not leave it.
  - A URL, an absolute path or an escape is `E-REF-OUTSIDE-SPEC`. A missing
    file or fragment is `E-REF-NOT-FOUND`. An unreadable file is
    `E-PARSE`.
  - The loader hoists schemas into components. The units are
    `components/schemas/N`, `$defs/N`, `definitions/N`, and a top-level `N`
    of a file that is a map of schemas. Otherwise the unit is the whole
    file, named after its stem.
  - The loader copies other objects (parameters, responses, path items, …)
    in place.
  - `$id` base URIs are not supported, and `$anchor` is ignored.
  - `load_bytes` has no directory, so a file `$ref` there is
    `E-REF-OUTSIDE-SPEC`.
- **Schema keywords used**: `$ref`, `type`, `nullable`, `format`, `enum`,
  `const`, `properties`, `required`, `additionalProperties`,
  `propertyNames`, `patternProperties`, `unevaluatedProperties`, `items`,
  `prefixItems`, `oneOf`, `anyOf`, `allOf`, `discriminator`,
  `title`, `description`, `default`, `example`, `examples`, `deprecated`,
  `readOnly`, `writeOnly`, `contentEncoding`, `contentMediaType`,
  `contentSchema` (only an SSE event's `data`, see §11), `x-*`,
  and the validation keywords carried as constraints (§5b): `minimum`,
  `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf`,
  `minLength`, `maxLength`, `pattern`, `minItems`, `maxItems`,
  `uniqueItems`, `minProperties`, `maxProperties`.
- **Accepted and ignored**: these keywords are for validation or
  documentation only. They do not change the client type, and the IR does
  not carry them: `contains`, `minContains`, `maxContains`,
  `dependentRequired`, `xml`, `externalDocs`, `$comment`, `$anchor`,
  `$schema`, `$defs`, `definitions`, `$vocabulary`. Ignoring `$anchor`
  loses nothing, because a `$ref` to `#name` is `E-REF-INVALID`.
- **Narrowing, ignored with `W-SCHEMA-NARROWING-IGNORED`.** These keywords
  only remove valid values and cannot add or reshape data
  ([diagnostics-errors-not-drops](../adr/diagnostics-errors-not-drops.md)):
  - `not`.
  - `unevaluatedItems: false`.
  - `if`/`then`/`else` and `dependentSchemas`, when no branch defines a
    property that the schema's own `properties` lacks.

  `not: {}` is the `false` schema (`E-SCHEMA-FALSE`). A `oneOf`/`anyOf`
  member that is only `not` is `E-SCHEMA-UNSUPPORTED`. The same rules apply
  to the keywords of an `allOf` member or a nullable wrapper.
- **Unsupported** (`E-SCHEMA-UNSUPPORTED`):
  - `if`/`then`/`else` and `dependentSchemas` with a branch that adds a
    property or uses a `$ref`.
  - Variadic `prefixItems`: with an `items` schema, or with
    `minItems`/`maxItems` that no fixed length satisfies. The fixed-length
    form is a tuple (§4).
  - `items` as an array, and `additionalItems`.
  - `unevaluatedItems` other than a boolean.
  - `$id`, `$dynamicRef`, `$dynamicAnchor`, `$recursiveRef`,
    `$recursiveAnchor`.
- **`E-DISCRIMINATOR-INVALID`** covers these cases:
  - A `discriminator` without `oneOf`/`anyOf` on a component that nothing
    extends and whose mapping names no component. The normalizer lowers it
    as a plain struct.
  - A `discriminator` without `oneOf`/`anyOf` on an inline schema. The
    normalizer ignores it.
  - A mapping target that is not a component schema, or a mapping that
    matches no variant.
  - Two variants that claim one tag value.

  A discriminator on a base with subtypes is supported
  ([§7](#inherited-unions-allof-polymorphism)).
- **Ignored with a warning** (`W-SPEC-IGNORED`): `callbacks`, `links`,
  `webhooks` and `externalValue` examples. Unknown non-`x-` fields raise
  `W-SPEC-UNKNOWN-FIELD` or `W-SCHEMA-UNKNOWN-KEYWORD`.

## 16. Diagnostics

`Diagnostic { code, severity, message, location?, hint? }`. The code is
stable. Its first letter is the severity. Errors fail `geirs lint` and
`geirs ir dump`, and a plugin must not use the IR then. Warnings print.
Infos show with `geirs lint -v`. `geirs lint --format json` prints the list
as JSON. Every error code has a fixture under
`fixtures/specs/errors/<code-without-E>/`.

`location` is a JSON pointer `#/…` for a node of the root spec. For a node from another
file of a multi-file spec, it is `<file>#<pointer>`. The path is relative
to the root spec's directory, `/`-separated and never absolute
(`schemas/pet.yaml#/properties/name`). The loader reports a `$ref` it could
not follow once, at the `$ref` itself.

<!-- codes:start (generated from geirs_core::diag::CODES; regenerate: GEIRS_UPDATE_DOCS=1 cargo test -p geirs-core) -->
| Code | Severity | Meaning |
|---|---|---|
| `E-IO` | error | the spec or config file cannot be read |
| `E-PARSE` | error | the file is not valid JSON or YAML |
| `E-VERSION` | error | not OpenAPI 3.0.x or 3.1.x (Swagger 2.0 included) |
| `E-SPEC-INVALID` | error | a field has the wrong JSON type or a required field is missing |
| `E-REF-OUTSIDE-SPEC` | error | a `$ref` points to a URL, an absolute path, or a file outside the spec's directory |
| `E-REF-NOT-FOUND` | error | a `$ref` points to a location that does not exist |
| `E-REF-INVALID` | error | a `$ref` is malformed, or points to the wrong kind of object |
| `E-REF-CYCLE` | error | a chain of `$ref`s loops without reaching a definition |
| `W-SPEC-UNKNOWN-FIELD` | warning | an unknown, non-`x-` field in a spec object; ignored |
| `W-SCHEMA-UNKNOWN-KEYWORD` | warning | an unknown, non-`x-` schema keyword; ignored |
| `W-SPEC-IGNORED` | warning | a construct with no effect on clients (callbacks, webhooks, links, `externalValue`) is ignored |
| `E-SCHEMA-UNSUPPORTED` | error | a schema keyword the IR cannot express (a conditional that adds a property, `patternProperties` next to a different `additionalProperties`, variadic `prefixItems`, …) |
| `W-SCHEMA-NARROWING-IGNORED` | warning | a keyword that only narrows the valid values (`not`, a conditional that adds no property, `dependentSchemas`) is ignored; the client does not check it |
| `E-SCHEMA-FALSE` | error | the `false` schema (matches nothing) is used |
| `W-SCHEMA-NULL-ONLY` | warning | a schema only allows `null`; mapped to a nullable `any` |
| `W-SCHEMA-MULTI-TYPE` | warning | `type` lists several non-null types; mapped to an untagged union |
| `W-REQUIRED-UNKNOWN` | warning | `required` names a property that is not defined; ignored |
| `W-SCHEMA-PROPERTY-NAMES-IGNORED` | warning | `propertyNames` other than `{type: string}`; ignored (map keys are strings) |
| `W-SCHEMA-PATTERN-KEYS-IGNORED` | warning | `patternProperties` key patterns are ignored: matching and other keys share one value type (`any` when the patterns disagree) |
| `W-TUPLE-LENGTH-FIXED` | warning | a `prefixItems` schema that allows arrays of other lengths; it is generated as a fixed-length tuple of its N positions, and other lengths fail to decode |
| `E-ENUM-INVALID` | error | an enum is empty, mixes value types, or has values that are neither strings nor integers |
| `E-ALLOF-CONFLICT` | error | two `allOf` members define the same property differently |
| `E-ALLOF-NON-OBJECT` | error | an `allOf` member is not an object schema |
| `E-ALLOF-UNION` | error | an `allOf` combines a union in a way the IR cannot express |
| `I-ALLOF-DISTRIBUTED` | info | `allOf: [union, {props}]` was distributed into a union of extended variants |
| `E-DISCRIMINATOR-INVALID` | error | a `discriminator` is inconsistent with its variants |
| `E-UNION-NESTED-INVALID` | error | a nested-union variant is not an internally tagged union with a tag different from every enclosing union |
| `E-UNION-PAYLOAD` | error | a union variant payload cannot be represented in its tag style |
| `E-UNION-CYCLE` | error | an untagged union contains itself with no property, array or map in between |
| `W-UNION-SUBTYPE-UNLISTED` | warning | a component extends a `discriminator` + `oneOf`/`anyOf` base with `allOf` but is not listed in the union; it is left out |
| `W-UNION-UNTAGGED` | warning | a union has no recognizable tag; emitted as an untagged union |
| `W-UNION-TAG-SHADOWS-FIELD` | warning | a variant's own property has the tag's name and other values; the tag wins and the property is dropped from the variant |
| `I-UNION-INHERITED` | info | a `discriminator` without `oneOf`/`anyOf` became a union of the component schemas that extend it with `allOf` |
| `I-UNION-VARIANT-OVERLAP` | info | an untagged union has a struct variant whose required properties are a subset of a later struct variant's properties |
| `I-UNION-TAG-FIELD-STRIPPED` | info | a variant schema declares the tag property; a copy without it was made for the union payload |
| `I-NAME-COLLISION` | info | two generated names collided; a numeric suffix was added |
| `E-NAME-COLLISION` | error | after overrides, two items in the same scope have the same name |
| `E-OPERATION-ID-DUPLICATE` | error | two operations have the same `operationId` |
| `I-OPERATION-ID-SYNTHESIZED` | info | an operation has no `operationId`; one was built from method and path |
| `E-PARAM-INVALID` | error | a parameter has no schema, uses `content`, or an invalid style for its location |
| `W-PARAM-IGNORED` | warning | a header parameter OpenAPI says to ignore (`Accept`, `Content-Type`, `Authorization`) |
| `W-PATH-PARAM-OPTIONAL` | warning | a path parameter is not marked `required: true`; treated as required |
| `E-PATH-PARAM-MISSING` | error | a path template variable has no parameter, or a path parameter is not in the template |
| `E-REQUEST-CONTENT-UNSUPPORTED` | error | a request body content type or schema the IR cannot express |
| `W-RESPONSE-CONTENT-RAW` | warning | a response body with a schema in a non-JSON format; read as raw bytes |
| `W-BYTES-IN-JSON` | warning | raw bytes (`format: binary`) in a type sent as JSON, which has no binary encoding; use `format: byte` (base64) |
| `E-STREAM-INVALID` | error | a streaming response the IR cannot express: a union of events without a single `const` `event` per member, a duplicate event, `data` with a non-JSON `contentMediaType` that is not a string, or a streaming 2xx response beside another 2xx response |
| `I-STREAM-ALTERNATIVE` | info | a response that offers JSON and a stream: the operation returns the JSON and `<operation> stream` returns the stream (transports that stream) |
| `I-STREAM-ITEM-SCHEMA` | info | a streaming response's `schema` was read as its item, event or `data` schema because there is no `itemSchema` |
| `E-SECURITY-UNSUPPORTED` | error | a security scheme type or HTTP auth scheme that is not supported |
| `E-SECURITY-UNDEFINED` | error | a security requirement names an undeclared scheme |
| `W-FILTER-UNKNOWN` | warning | a `[filter]` entry matches no tag, operation, path or type |
| `E-RENAME-UNKNOWN` | error | a `[names]` or `[targets.names]` key targets something that does not exist |
| `E-RENAME-INVALID` | error | a `[names]` or `[targets.names]` entry gives a new name with no letters or digits, or its key is malformed |
| `E-VENDOR-EXTENSION-INVALID` | error | an `x-geirs-*` value is malformed, such as an `x-geirs-name` that is not a string or has no letters or digits |
| `I-IGNORE-APPLIED` | info | an item marked `x-geirs-ignore: true` was left out |
| `I-OPERATION-DEPRECATED-DROPPED` | info | a deprecated operation was left out (`[filter] deprecated_operations = "keep"` keeps it) |
| `E-IGNORE-INVALID` | error | `x-geirs-ignore` on something that cannot be left out (required property, path parameter) |
| `E-IR-INVALID` | error | internal consistency check failed (a normalizer bug; please report) |
| `E-CAPABILITY-MISSING` | error | the spec uses features the chosen model or transport backend does not support |
| `E-TYPE-OVERRIDE-UNKNOWN` | error | a `[targets.types]` key matches nothing in the IR |
| `E-TYPE-OVERRIDE-IMPORT` | error | a `[targets.types]` override imports a package that the generated code cannot use |
| `W-TEMPLATE-STALE` | warning | a template override declares an older version than the built-in template |
| `W-FORMATTER-MISSING` | warning | the language formatter is not on `PATH`; files are written unformatted |
| `W-FORMATTER-FAILED` | warning | the language formatter failed on a file; it is written unformatted |
| `W-PATTERN-UNSUPPORTED` | warning | a `pattern` cannot be compiled by the target's regex engine; it is not enforced |
| `W-VALIDATION-UNSUPPORTED` | warning | `validation = "on"` was asked of a model backend that does not implement it; no checks are generated |
| `W-STREAM-UNSUPPORTED` | warning | the transport cannot stream a `text/event-stream` or JSON-lines response; the operation is not generated (`streaming = "warn"`, the default; `"skip"` hides the warning, `"error"` raises `E-CAPABILITY-MISSING`) |
<!-- codes:end -->

A CLI test covers `E-IO` (unreadable file). `E-IR-INVALID` fires only on a
normalizer bug. Neither has a fixture. `geirs generate` (the plugin layer),
not the normalizer, raises the codes whose `CodeInfo::layer` is
`Layer::Generate` (`geirs_core::diag::generate_codes`). Tests in
`geirs-plugin` and the language crates raise each of them.

The table above is generated from `geirs_core::diag::CODES`. Edit the
summaries there, then run `GEIRS_UPDATE_DOCS=1 cargo test -p geirs-core`.

## 17. Checklist for plugin authors

The full guide is [`docs/writing-a-plugin.md`](writing-a-plugin.md). In
short, a plugin must do the following:

- Emit every type in `types`, including the `unreached_components`.
- Map the four nullability states ([§6](#6-nullability)) and
  `TypeRef::Nullable` in nested positions.
- Keep unknown enum values and union tags when `open` is true.
- Treat a `tuple` as an array of exactly N items. Write every position
  (`null` for a nullable one) and reject any other length when reading.
- Implement all three tag styles, `Unit` and `Value` payloads, and nested
  `Union` payloads. The fields of the inner union sit beside the outer tag.
- Add indirection on `recursive_via` edges with `through_collection: false`.
- Case and escape `Name`s itself, and handle words that start with digits.
  Names unique by `key()` stay unique in any casing. The plugin reports the
  collisions its own escaping creates (`E-NAME-COLLISION`).
- Use `wire_name` on the wire and `name` in code.
- List in `supports()` exactly the features the backend handles. The
  pipeline checks `Ir::features()` before emitting: type features against
  the model backend, the others against the transport.
- Never send `read_only` fields.
- Emit form-only types without a JSON codec.
- Keep `constraints` in generated code as metadata and docs. Enforce them
  only when the user enables validation.
