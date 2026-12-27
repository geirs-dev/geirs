# Writing a plugin

This guide is the checklist for adding a **language**, a **model backend**
or a **transport backend**. The worked example is `crates/geirs-lang-rust`
(the Rust language with `serde` models). Each step names the file in that
crate that does it.

Before you start:

1. Read `docs/ir.md`. The intermediate representation (IR) is the typed
   model of the API that every plugin receives. Read §6 (nullability), §7
   (unions) and §17 (checklist for plugin authors) first.
2. Skim `crates/geirs-plugin/src/lib.rs`. The doc comments on its traits
   are the contract that this guide explains.

**Do not change a contract.** The contracts are the IR, the `geirs-plugin`
traits and `CodecContract`, `geirs.toml`, and the round-trip and scenario
formats. If a contract blocks you, take three steps:

1. Open a GitHub issue titled `Contract change: …`.
2. Work around the contract locally.
3. Say so in your pull request.

## 0. The pipeline in one picture

```text
geirs generate
  └─ normalize spec → IR (no errors allowed)
  └─ per [[targets]]: geirs_plugin::generate(ir, target, registry)
       1. select language / models / transport ("none" = models only), extensions
       2. validate [targets.options] against CommonOptions + language + model + transport schemas,
          and each [targets.extensions.<id>] against its extension's own schema
       3. geirs_normalize::retarget: apply [targets.names] (E-NAME-COLLISION / E-RENAME-UNKNOWN), drop unstreamable operations, restore invariants; parse [targets.types] (E-TYPE-OVERRIDE-UNKNOWN)
       4. capability check (E-CAPABILITY-MISSING)
       5. template set: target `templates` dir, then embedded defaults (W-TEMPLATE-STALE)
       6. extensions.before_models → model.emit_models → transport.emit_client
          → extensions.extra_files → language.emit_project
       7. header comment on every file the language can comment
       8. language.format (in memory)
  └─ write_output(out, tree): writes changed files, deletes stale files listed
     in .geirs-manifest.json (never others), rewrites the manifest
     (`geirs check` runs check_output(out, tree) instead: the same
     comparison, nothing written, exit 1 on any drift)
```

A plugin reads everything through `EmitCtx`
(`crates/geirs-plugin/src/ctx.rs`):
`cx.ir`, `cx.options::<T>()`, `cx.common_options()`, `cx.naming()`,
`cx.type_expr(ty)`, `cx.field_type_expr(field)`, `cx.type_override(id)`,
`cx.render(template, view)`, `cx.warn(code, pointer, msg)`,
`cx.after_type(..)`, `cx.after_operation(..)`, `cx.codec()`.

## 1. Crate layout

```text
crates/geirs-lang-<lang>/
  Cargo.toml                    # deps: geirs-plugin, geirs-core, geirs-config, serde, serde_json, schemars
  src/lib.rs                    # the LanguagePlugin impl + `pub static <LANG>`
  src/naming.rs                 # Naming impl + keyword lists + unit-test table
  src/types.rs                  # TypeMapper impl
  src/options.rs                # options struct (JsonSchema)
  src/project.rs                # manifest + root module (emit_project)
  src/<models-id>/mod.rs        # ModelBackend impl: views + emit
  src/<models-id>/codec.rs      # CodecContract impl
  src/roundtrip.rs              # round-trip runner generator (tests only: feature `test-support`)
  src/conformance.rs            # conformance runner generator (tests only: feature `test-support`)
  templates/<lang>/*.jinja      # language templates (project files)
  templates/<models-id>/*.jinja # model templates
  tests/generate.rs             # output snapshots + behavior tests
  tests/toolchain.rs            # toolchain session: build, round-trip, behavior, conformance
  tests/codec.rs                # CodecContract snippets
  tests/snapshots/              # insta snapshots (one per fixture)
```

`crates/geirs-lang-rust` follows this layout. Its `<models-id>` module is
`serde_backend`. A transport adds `src/transports/<transport-id>/` and
`templates/<transport-id>/` (Rust: `src/transports/reqwest/`).

## 2. Registering

1. Add the crate to the root `Cargo.toml` `[workspace.dependencies]`.
2. Declare plugins as unit structs in statics so the registry holds
   `&'static dyn …`:
   ```rust
   pub static RUST: RustLanguage = RustLanguage;
   static MODEL_BACKENDS: &[&dyn ModelBackend] = &[&SerdeBackend];
   static TRANSPORT_BACKENDS: &[&dyn TransportBackend] = &[&ReqwestBackend];
   ```
   (`crates/geirs-lang-rust/src/lib.rs`).
3. Register the plugin in `crates/geirs-registry/src/lib.rs`:
   - A language: add it to `geirs_registry::languages()`, keep the list
     sorted by id, and add the crate to `geirs-registry/Cargo.toml`.
   - A backend of an existing language: add it to that language's
     `model_backends()` or `transport_backends()` slice. The registry does
     not change.
   - An extension: add its static to `geirs_registry::extensions()`, sorted
     by id.
4. For a new language, also wire it into `.github/workflows/ci.yml`:
   - the `all` list of the `changes` job,
   - the `--exclude` list of the `rust` job,
   - its toolchain steps in the `lang` job.
5. Run `cargo test -p geirs-registry`. It checks every selection:
   - Options schemas merge without key collisions.
   - Template names are unique, versioned and prefixed with their owner's
     id.
   - Model backends declare only type features.
   - Transports declare only operation features.
6. Run `geirs plugins`. It lists the new plugin, and `--json` feeds the
   support matrix.

## 3. Options

- Define one struct per plugin that has options. Derive `Deserialize` and
  `JsonSchema`, add `#[serde(default)]`, and do **not** add
  `deny_unknown_fields`. All plugins share one options table, and the merged
  schema rejects unknown keys. Rust: `RustOptions` in `src/options.rs`
  (`crate`, `version`, `edition`, `datetime`, `uuid`, `map`).
- Return the schema from `options_schema()` (`schemars::schema_for!(T)`).
  Read the options with `cx.options::<T>()`.
- Put options that change **type mapping** in the language, not in a
  backend. The language owns the mapper.
- Do not redeclare `CommonOptions`. Every target has it:
  `validation = "off" | "on"`. The pipeline sets it to `on` when the
  target leaves it out and the model backend provides
  `ModelCap::Validation`, `off` otherwise. Read it with
  `cx.common_options()`.
- Keep these option names consistent across languages: `package`, `crate`
  or `module` for the package identity, then `version`, `datetime`, `map`
  and `validation`.
- Make the package name optional. Default to the spec title plus `client` in
  the language's convention, with `geirs_plugin::client_name` (§8.2, ADR
  `plugin-default-package-names`).

### 3.1 Extension options

An `Extension` is an optional add-on. A target enables it with the table
**`[targets.extensions.<id>]`**. The table holds the extension's options.
An empty table enables it with the defaults. Extensions run in id order.

- Return the schema of the table from `Extension::options_schema()`
  (`schemars::schema_for!(T)` of a struct with `properties`). The pipeline
  validates each table against that schema alone. It rejects unknown keys
  and prefixes the messages with `extensions.<id>`. An extension without a
  schema accepts an empty table only.
- Do not use `[targets.options]` for an extension. That table holds the
  options of the language, the model backend and the transport.
- Read the table with `cx.extension_options::<T>("<id>")` (`T: Default`).
- Return the extension's templates from `Extension::templates()`. Start
  their names with `<id>/`. `cargo test -p geirs-registry` checks this.
- Do the work in a hook, usually `extra_files`. It runs after the transport
  and before the language's project files.
- If the extension needs a particular transport, return
  `PluginError::Options` when the target uses another one.

[config-extension-options](../adr/config-extension-options.md) gives the reason for this
form. The TypeScript `tanstack-query` and `pinia-colada` extensions
(`crates/geirs-lang-typescript/src/queries/`) are the example.

## 4. Naming (`Naming`)

Naming rules are a pure function of the IR `Name`, which is a word list.
Implement every method. Each method must return a valid identifier for
**any** non-empty word list.

| Rule | Rust (`src/naming.rs`) | Your language |
|---|---|---|
| types, variants | `PascalCase` | |
| fields, params, functions, modules | `snake_case` | |
| keyword | `r#type`; `self_`/`Self_` where raw is illegal | |
| first word starts with a digit | prefix `v`: `1st` → `v1st` / `V1st` | |
| type name shadowing something generated code uses | trailing `_`: `Result_`, `Option_`, `Value_` | |
| string literal | `format!("{:?}")` | |

- Keep the keyword list complete for the newest language version (Rust:
  2024, `gen` included). Test it with a table (`naming::tests::table`).
- Words may be non-ASCII (`écoute`). Check that your language accepts them,
  or transliterate them.
- The serde backend adds `#[serde(rename = "…")]` whenever the identifier
  differs from the wire name. It adds `#[serde(rename_all = "…")]` only
  when one rule maps **every** field (`rename_all_rule`).
- Casing alone never makes two IR names collide. IR names are unique by
  `Name::key` (the words joined without a separator), so they differ in
  every casing, even case-insensitively (`docs/ir.md` §3).
- Report the collisions that your own escaping creates (reserved words,
  digit prefixes, trailing `_`).
- Keep generated helper names (`Unknown`, `additional_properties`) clear of
  user names. See `unique_name`.

## 5. Type mapping (`TypeMapper`)

`map(cx, ty)` returns a `TypeExpr { code, imports }` for a **value**
position. `code` is a `Code` ([plugin-structured-type-expressions](../adr/plugin-structured-type-expressions.md)),
not a string. Build it as follows:

- From text: `TypeExpr::new("Vec<u8>")`.
- A model type: `Code::model(id, name)`. Never write a model name as plain
  text, so that a transport can qualify it.
- A type your runtime declares beside the models (Go's `Date`):
  `Code::generated(name)` ([plugin-declared-names-as-data](../adr/plugin-declared-names-as-data.md)).
- A nested type: `inner.wrapped("Vec<", ">")`.
- A union: `Code::union([..])`.

`Display` gives the plain text.

The model backend applies presence and the field `nullable` flag (§6.1).
The mapper handles only `TypeRef::Nullable` (nested positions).

**Recurse through `cx.type_expr(inner)`**, never `self.map`. Then
`[targets.types]` overrides reach nested positions.

| IR | Rust (`src/types.rs`) | Your language |
|---|---|---|
| `integer` 8/16/32/64, signed/unsigned | `i8`…`i64`, `u8`…`u64` | |
| `number` 32 / 64 | `f32` / `f64` | |
| `boolean` | `bool` | |
| `string` (+ `uri`, `email`, `byte`, `decimal`, other formats) | `String` | |
| `string:date-time` | `chrono::DateTime<chrono::FixedOffset>` (default; keeps the offset) / `chrono::DateTime<chrono::Utc>` (`chrono-utc`) / `time::OffsetDateTime` / `String` | |
| `string:date` | `chrono::NaiveDate` / `time::Date` / `String` | |
| `string:uuid` | `uuid::Uuid` / `String` | |
| `bytes` | `Vec<u8>` (file type in form-only models, §6.7) | |
| `any` | `serde_json::Value` | |
| `array` | `Vec<T>` | |
| `map` | `BTreeMap<String, T>` / `IndexMap<String, T>` | |
| `nullable` (nested) | `Option<T>` | |
| `named` | the type's `Naming::type_name` | |

**Date-times keep their offset by default.** `2024-01-02T03:04:05+02:00`
re-encodes unchanged, and UTC re-encodes as `Z`. The round-trip sample has
a `+02:00` offset.

- Pick an offset-preserving type (Python `datetime` with `tzinfo`, Go
  `time.Time`).
- Offer a UTC-normalizing type as an option, never as the default.
- Treat a date-time without an offset as a decode error. It is not RFC 3339.

Overrides (`[targets.types]`, `crates/geirs-plugin/src/type_overrides.rs`)
apply in `cx.type_expr` and `cx.field_type_expr`, before your mapper. A key
is one of:

- a `TypeId`: the type is then **not emitted**, so check
  `cx.type_override(id)`;
- `<type>[:<format>]`, such as `string:date-time`;
- a JSON pointer to a field or parameter.

Put the override's `import`s in the import section of each file that names
the type (Rust: `use` lines at the top of each unit file).

A backend whose codec is generated code (no reflection) needs a convention
for the replacing type. Python `dataclasses` decodes with `T(value)` (the
JSON value). It encodes with `str(value)`, or with the value's own
`to_json_value()`.

## 6. Model backend (`ModelBackend`)

`emit_models` does the following:

- It emits **every** type in `cx.ir.types`, `unreached_components` included, in IR
  order. It skips overridden types.
- It appends `cx.after_type(id, def)` after each type.
- It emits `def.name` (through `Naming`), never the `TypeId`. Ids are raw
  spec names such as `a/b~c`.
- When the client shares the models' namespace (Go's package), it records
  every top-level name it declares, runtime helpers included, with
  `out.declare(name)`. The transport reads `out.declared()` and avoids
  them ([plugin-declared-names-as-data](../adr/plugin-declared-names-as-data.md)).

Rust: `serde_backend/mod.rs` (`Gen::emit`) writes one item per type into
`src/models/<stem>.rs` and the helpers into `src/model_runtime.rs`.

Write models one file (or module) per unit of the split plan,
`geirs_plugin::layout::partition` ([plugin-models-split-per-unit](../adr/plugin-models-split-per-unit.md)).
Java keeps one file per class.

- A strongly connected component of the type graph is one unit, so unit
  files never import each other in a cycle.
- Name a unit's file after its root type. Make the names unique
  case-insensitively (for macOS) and against the transport's and runtime's
  files.
- Import into each file exactly what it uses.
- Keep every model reachable where callers expect it (`crate::models::X`,
  `<pkg>.models.X`, the same package or module). The transport and the test
  runners then do not see the split. Rust: `layout.rs`, and `src/models.rs`
  re-exports every unit.

### 6.1 The nullable matrix

Fill in your column. The round-trip cases `null:<field>` and
`absent:<field>` test all four states.

| presence | nullable | JSON | Rust (`Gen::field`) | Your language |
|---|---|---|---|---|
| required | no | present, non-null | `T` | |
| required | yes | present, may be `null` | `Option<T>` | |
| optional | no | may be absent, never `null` | `Option<T>` + `#[serde(default, skip_serializing_if = "Option::is_none")]` | |
| optional | yes | absent ≠ `null` ≠ value | `Option<Option<T>>` + `default, skip_serializing_if, with = "crate::model_runtime::double_option"` | |

Re-encode an absent field as absent and `null` as `null`.

Choose how to decode a missing required-nullable field. Lenient decodes it
as `null` (Rust's `Option<T>`). Strict raises an error. Both Python
backends (`pydantic2` and `dataclasses`) are strict (`$.field: missing`).
They decode an explicit `null` as `None`.

### 6.2 Structs

- Use wire names verbatim (`Field.wire_name`).
- Never send a `read_only` field. Rust: `#[serde(skip_serializing)]`. The
  round-trip case's `encoded` omits it.
- Treat a `write_only` field like any other field.
- **Tolerate unknown properties** when decoding (no `deny_unknown_fields`).
  Keep them only when `additional` is set. Rust:
  `#[serde(flatten)] additional_properties: Map<String, T>`.
- Wrap in `Box` (or your indirection) every `recursive_via` edge with
  `through_collection: false` (`Gen::direct_edge`).
- Write docs from `doc` (`summary`, `description`). Add `constraints` and
  `default` as text (`docs.rs`).
- Sanitize Markdown so that your doc tool and linters accept it. Rust: code
  fences become `text`, wrapped list items are indented, and indented code
  is un-indented.
- Map `deprecated` to your deprecation marker (Rust: `#[deprecated]`).
- If your compiler warns inside generated code that uses a deprecated item,
  silence the warning **only there**. Rust: `#[allow(deprecated)]` on the
  items and impls that reference a deprecated item
  (`Gen::allow_deprecated`). This is the only suppression allowed in
  generated code. The `deprecated` fixture tests it.
- Document defaults but do not apply them. Optional fields stay absent.

### 6.3 Enums

- Support a string or integer `repr`. Use wire values verbatim.
- `open: false` (the default): reject unknown values.
- `open: true` (`x-geirs-open: true`): keep unknown values and re-encode
  them. Rust uses `Unknown(String)` or `Unknown(i64)`, hand-written
  `Serialize` and `Deserialize`, `as_str()` and `value()`, and `Display`.
- If a real variant is named `Unknown`, name the fallback `Unknown2`.

[ir-closed-enums-and-unions](../adr/ir-closed-enums-and-unions.md) gives the reason.

### 6.4 Tagged unions

Implement all three styles and every payload kind (`docs/ir.md` §7).
The styles are:

| Style | Wire (payload `p`) | Unit variant | Rust (`templates/serde/tagged_union.rs.jinja`) |
|---|---|---|---|
| internal `{tag}` | `{"<tag>": "v", ...fields of p}` | `{"<tag>": "v"}` | `model_runtime::encode_internal` / `decode_internal` |
| external | `{"v": p}` | `"v"` | `encode_external` / `decode_external` |
| adjacent `{tag, content}` | `{"<tag>": "v", "<content>": p}` | `{"<tag>": "v"}` | `encode_adjacent` / `decode_adjacent` |

The payload kinds are:

- `Struct`: a struct. In internal style it never has the tag field.
- `Union`: a nested, internally tagged union with a tag that no enclosing
  union uses. Its fields sit beside the outer tag (Acme's `RouteOperation`).
- `Value`: any type. External and adjacent styles only.
- `Unit`: no payload.

Follow these rules:

- When you decode an internal-style payload, remove the tag key first.
  Otherwise a struct with `additional` keeps it.
- Open unions keep the whole raw JSON (`Unknown(serde_json::Value)`).
- A **known** tag with a bad payload is a decode error.
- A missing tag is a decode error.
- Box large payloads if your linter checks enum size. Rust:
  `clippy::large_enum_variant`, `src/size.rs`.

### 6.5 Untagged unions

Decode the variant that **fits best** (`docs/ir.md` §7). Call
`cx.untagged_plan(u, &PlanOptions::with_binary(..))` once per union and
spell what it returns; do not rebuild the decision. The plan gives, per
variant, its JSON kinds and the shapes that score it, and `best_fit` for the
union. It applies the target's `[targets.types]` replacements, so every
language scores a replaced variant alike.

- When `best_fit` holds, score every variant from its shapes **before**
  decoding any. Try them from the highest score to the lowest, equal ones in
  order, and return the first that decodes.
- When it does not, every variant's shapes are empty: try the variants in
  order.
- `plan.doc()` is the shared documentation sentence. Add your own text after
  it when your decoder does more.
- Go also breaks ties by the keys that each variant drops. When a decoder
  does not check required keys, check them first, as Go does (ADR
  `normalize-union-classification`).

Try each variant **only on the JSON kinds its type accepts**. When the
decoders themselves do not reject other kinds, check the kind first. Spell
the variant's kinds from `kinds.names()`, which leaves out `Integer` beside
`Number` and is empty for "any". `PlanOptions::binary` is how your model
writes raw bytes in JSON (`ARRAY` for Rust's `Vec<u8>`, `STRING` for
base64). Serde's derived structs accept arrays, so without this rule `[7]`
decodes as a struct. Encode the payload as is.

The authored round-trip cases of `untagged-union-overlap` (its
`cases.json`, §11) check these choices in every language.

A backend can reject the `untagged_union` feature by leaving it out of
`supports()`.

Python `pydantic2` follows best fit, and pydantic's smart mode chooses
between variants with equal scores (ADR `normalize-union-classification`).
A `|` union keeps one member per Python type, so pydantic passes
`PlanOptions::merged`: object variants with the same Python type count once
toward `best_fit`. The Zod and Valibot schemas check TypeScript values, so
they pass `PlanOptions::keys`, a `ShapeKeys` that names TypeScript property
names (`crates/geirs-lang-typescript/src/schema/shapes.rs`).

Python `dataclasses` (`_model_runtime.decode_untagged`, or
`_model_runtime.decode_best_fit` when the keys decide) works like this:

- `decode_untagged` tries the variants in **declaration order**, which is
  the order of the spec's `oneOf` or `anyOf`. `decode_best_fit` tries the
  highest score first, and equal scores in declaration order.
- An integer also fits a `number` variant.
- A struct fits when its required fields decode.
- Both keep the first variant that decodes.
- The generated union docstring says so.

### 6.6 Aliases

Emit a type alias where the language has one (Rust: `pub type`). Emit a
newtype where an alias cannot work (Rust: recursive aliases, with
`#[serde(transparent)]`). The constraints of an alias apply where the alias
is used.

### 6.7 Form-only types

Types with `usage.form && !usage.json` travel only in multipart or form
bodies (Acme's `ManifestUploadForm`). Emit them **without a JSON codec**.
Use your file type for `bytes` fields. Rust emits a plain
`#[derive(Debug, Clone, PartialEq)]` struct with
`model_runtime::FileUpload { data, file_name, content_type }`.

Rust keeps the serde derives on a form-only type with no bytes field,
because it can be a JSON part.

Transports build the request from the operation's `FormPart`s through
`CodecContract::form_field` and `form_part`.

### 6.8 Validation (`validation = "on"`)

By default, constraints are documentation only. With `validation = "on"`,
generate checks and expose them through `CodecContract::validate`. Rust
writes an `impl model_runtime::Validate` per type (`serde_backend/validate.rs`).

The checks cover:

- number bounds and `multipleOf`;
- string length and `pattern`;
- item and property counts;
- `uniqueItems`;
- nested `items` and `values`;
- nested models.

If your regex engine cannot compile a pattern, raise
`W-PATTERN-UNSUPPORTED` and skip that check.

The generated validation must pass your linters too. The compile check
builds every fixture with `validation = "on"`.

### 6.9 Capabilities

- `supports()` returns the **type** features you emit
  (`Feature::is_type_feature`). A spec that uses a missing feature fails up
  front with `E-CAPABILITY-MISSING`, which names the spec locations. The
  serde backend supports all type features.
- `provides()` returns the `ModelCap`s that transports can require:
  `json_codec`, `text_codec`, `form_models`, `tri_state_null`, `open_enums`
  and `validation`. Claim only what you implement.

### 6.10 Tuples

A `TypeKind::Tuple` is a JSON array of **exactly N items**
([tuple contract](ir.md#tuple)). Every
model backend handles it, or leaves `Feature::Tuples` out of `supports()`.

- **Encode every position**, in order. A nullable position writes `null`.
- **Decode with a length check.** An array shorter or longer than N fails
  like any other decode error, with the path of the array. So does a value
  that is not an array.
- **Name positions by index.** The IR names are `item <i>`. A struct field,
  record component or labeled-tuple element is `item0`, `Item0` or
  `item_0`, by your casing. Where the language has real tuples (Rust,
  Python, TypeScript), use them and ignore the names.
- **Do not make one position a newtype.** If your language serializes a
  one-field wrapper as the bare value (serde's newtype structs), write a
  codec for `N == 1`. Use a hand-written codec or a one-element sequence.
- **Report an array.** Code that discriminates by JSON kind (untagged
  unions, `json_kinds` helpers) must treat a tuple as an `array`. A tuple
  cannot contain itself directly (`E-SCHEMA-UNSUPPORTED`), so it needs no
  indirection.
- **Validate each position.** A position's `constraints` are its own. A
  tuple's `minItems` and `maxItems` are not carried. Backends with
  `validation = "on"` check each position.
- **Send parameters as JSON.** `param_shape` returns `Json`: send JSON text,
  as for unions.

The `tuples` fixture (`fixtures/specs/tuples/`) and the round-trip cases
(`value`, `null:<i>`, and `short` and `long` as `decode_error`) test all of
this.

### 6.11 Fixed fields

A `Field` with `fixed` set is the tag field of a component struct that is
a variant of internally tagged unions
([normalize-fixed-tag-fields](../adr/normalize-fixed-tag-fields.md)). The field still exists on
the wire. Every model backend follows three rules:

- The **caller never supplies the field.** It is not a constructor,
  builder or initializer argument. A struct literal that omits it must
  still encode correctly.
- **Encoders always write the fixed value**, even when the property is
  optional.
- **Decoders accept the field and never reject another value** (round-trip
  case `other_value:<field>`).

A backend that ignores `fixed` stays correct but keeps the ordinary field
in its API.

Two kinds of struct keep the ordinary field. One is a struct used as a form
body, in backends whose form encoder reads struct fields (Rust, Go, Java).
The other is a struct with `additionalProperties`.

The forms per backend are:

| Backend | Form |
|---|---|
| Rust `serde` | The field is dropped from the struct (`#[serde(remote = "Self")]`); hand-written `Serialize` writes the tag through a flattened wrapper, `Deserialize` ignores the key. |
| Python `pydantic2` | `pet_type: Literal["cat"] = Field("cat", alias="petType")`; a before-validator maps any input to the fixed value and `model_post_init` marks it set, so it is always encoded. It can be passed, but never changes. |
| Python `dataclasses` | `field(default="cat", init=False)`; `to_json_value` writes it, `from_json_value` ignores the wire value. |
| Go | Not a struct field: a constant method named after it (`func (Cat) PetType() string`); `MarshalJSON` writes it, decoding ignores it. |
| TypeScript `plain`, `zod`, `valibot` | Optional in the interface, decoder, guard and schema (`petType?: string`, `z.exactOptional(z.string())`), with a doc line; the encoder writes the literal. |
| Swift | A computed constant `var petType: String { "cat" }`, left out of `init`; `encode(to:)` writes it, `init(from:)` skips it. |
| Kotlin | `@Transient val petType: String = "cat"` in the body, outside the primary constructor; the struct's serializer wraps the generated one and merges the fixed values into the object. |
| Java | Not a record component or builder setter; an accessor returns the constant, `toJson` writes it, `decodeJson` ignores it. |

## 7. `CodecContract`

A transport knows your models only through `CodecContract`. Each method
returns a `Snippet { code, imports, fallible }`, which is an expression in
your language. The transport supplies the input expressions.

`code` is a `Code`. When a snippet embeds a type expression or a model name
(`from_slice::<T>`), build it with `Code::wrap(prefix, &ty.code, suffix)`.
Then the model references stay references.

A transport in another module calls `code.render(&qualifier)` instead of
searching the text. Rust renders `crate::models::Pet`. Python renders
`models.Pet`. The qualifier gets `Some(id)` for a model and `None` for a
`Code::generated` name. `code.models()` lists the model types the snippet
uses.

| Method | Must evaluate to | Rust (`serde_backend/codec.rs`) |
|---|---|---|
| `encode_json(ty, value)` | JSON bytes; never writes read-only fields | `serde_json::to_vec(&value)` (fallible) |
| `decode_json(ty, bytes)` | a value of `cx.type_expr(ty)` | `serde_json::from_slice::<T>(&bytes)` (fallible) |
| `encode_text(ty, value)` | the string form of a scalar/enum (params, form text) | `crate::model_runtime::to_text(&value)` (fallible) |
| `decode_text(ty, text)` | a scalar/enum from a header string | `crate::model_runtime::from_text::<T>(&text)` (fallible) |
| `form_field(form_type, part, form)` | the part's field on the form model, as declared | `&form.file` |
| `form_part(part, value)` | `PartSnippet { kind: file \| text \| json, value, content_type }` for one value (one item of an array part) | file: `value`; text: `to_text(value)`; json: `serde_json::to_vec(value)` |
| `validate(ty, value)` | a fallible check, or `None` when validation is off | `crate::model_runtime::Validate::validate(&value)` |

- For a body or response with `nullable: true`, the transport passes
  `TypeRef::nullable(ty)`.
- Use no HTTP types in snippets. Use bytes and strings only, so that any
  transport can use them.
- Never name a model library in a transport's templates. A test checks
  this.
- Test every method's snippet in `tests/codec.rs`. Transports are written
  against these snippets.

Python shows how the split works:

- `pydantic2` returns `TypeAdapter(T).dump_json(value, by_alias=True,
  exclude_unset=True)` and `TypeAdapter(T).validate_json(bytes)`.
- `httpx2` sends `content=…` and decodes `response.content`.
- `aiohttp` sends `data=…` and decodes `await response.read()`.
- Neither transport changes when the other is used.
- The `dataclasses` backend returns `_model_runtime.encode_json(value)` and
  `_model_runtime.decode_json(data, Pet.from_json_value)`. The same `httpx2`
  templates pass the conformance corpus with it.
- `dataclasses` re-exports its user-facing names (`UNSET`, `Unset`,
  `DecodeError`, `decode_json`, `encode_json`) from the public module
  `<package>/codec.py` through an explicit `__all__`. A
  `from ._model_runtime import X as X` re-export trips ruff's `PLC0414`.

## 8. Transport backend (`TransportBackend`)

- `requires()` returns the `ModelCap`s you need. A JSON client needs
  `json_codec` and `text_codec`. Multipart needs `form_models`.
- `supports()` returns the **operation** features you implement: bodies,
  response kinds, parameter locations and styles, and auth schemes. Leave
  out what you do not implement. A spec that uses it fails up front.
- `emit_client(cx, out)` emits one method per `cx.ir.operations` entry
  (`Naming::operation_name`). Use **only** `cx.codec()` for values. Append
  `cx.after_operation(op)` after each method.
- Put the client next to the models. Rust: `src/client.rs`. The language's
  `emit_project` declares every `src/*.rs` as a module.
- Call `cx.codec().validate(..)` before you send a body, when it returns
  `Some`.
- Require runtime dependencies with `out.require_dependency(name, spec)`.

The conformance corpus (`docs/conformance.md`) pins the behavior:

- parameter serialization per `style` and `explode`;
- security alternatives: `[]` means no auth, `[{}]` means anonymous access
  is allowed, and all schemes of one requirement apply together;
- OAuth2 and OpenID Connect (OIDC) as a ready-made bearer token;
- errors as `status` or `decode`;
- text and bytes responses.

**Deprecated operations.** By default the IR drops deprecated operations
(`[filter] deprecated_operations = "drop"`, `I-OPERATION-DEPRECATED-DROPPED`), so
user code that calls one fails to compile or type-check. With `"keep"`,
mark the method deprecated (`Operation.deprecated`) so that callers get a
warning. Per language:

- Rust: `geirs_lang_rust::attrs::operation_deprecated(op)` gives
  `#[deprecated(note = "this operation is deprecated in the API description")]`.
  A method whose signature uses a deprecated type also gets
  `attrs::ALLOW_DEPRECATED` (`attrs::operation_uses_deprecated`), the same
  allow rule as §6.2.
- Python: `@typing_extensions.deprecated(...)`.
- Go: a `// Deprecated:` doc paragraph.
- Swift: `@available(*, deprecated, message:)`. Swift has no
  `allow(deprecated)`, and uses inside a deprecated declaration do not
  warn. So also mark deprecated a method whose signature or body names a
  deprecated model.
- Java: `@Deprecated` with a `@deprecated` Javadoc tag. Add
  `@SuppressWarnings("deprecation")` on a method that names a deprecated
  model.

**Per-call request options.** Headers and timeout are not part of the
transport trait. The `reqwest`, `httpx2`, `nethttp`, `urlsession`, `okhttp`
and `httpclient` transports all provide them, with the same semantics:

- A call's headers replace the same-named headers (any case) of the client
  defaults and of the operation. The operation covers parameters,
  credentials, content type and cookies, `Authorization` and `Cookie`
  included.
- A call's timeout replaces the client's timeout. It can also turn the
  timeout off.
- The option name is reserved (`opts`, `options`), so a spec parameter
  cannot collide with it.

The form differs per language:

- Swift `urlsession`: a trailing `options: RequestOptions =
  RequestOptions()`.
- Kotlin `okhttp`: the same, on a `suspend fun`. Its timeout is the OkHttp
  call timeout.
- Java `httpclient`: an overload with a trailing `RequestOptions options`.

### 8.1 The shared planner (`geirs_plugin::client`)

A transport decides what its client looks like before it renders anything.
That covers methods, response shapes, security schemes and class names. The
language-neutral part of the decision lives in `geirs_plugin::client`. It is
one module, re-exported flat from its submodules. Every transport uses it,
and a new transport must too.

The building blocks are:

- `request_contents` and `MethodNames` (`claim_op`, `content_words`,
  `with_words`): one method per request content. The first keeps the
  operation's name. The others get a media-type suffix.
- `payload_of` and `Payload`: what a response carries. JSON wins, else the
  first content. `value_type` folds a nullable JSON payload into a
  `TypeRef`. `status_rank` orders statuses (codes, ranges, `default`).
- `documented_responses` and `Responses`: the documented success and error
  responses of one method, without language words. `Responses::stream` is
  the stream the method returns, and `Responses::returns_struct` says
  whether it returns a struct. A transport that names its own response
  types (Rust, Python, TypeScript) plans from these.
- `plan_responses_with` and `ResponsePlan<S>`: the same responses with the
  language words added, and what the method returns. You pass the words
  (text and bytes types, a JSON type expression, the status words that name
  each case).
  You turn the neutral `ShapeKind` into your own `Shape`. `plan_client`
  calls it.
- `StatusTest::of`, `status_label`, `Payload::error_value` and
  `any_2xx_succeeds`: the rest of what a client does with a documented
  response. `StatusTest` is an exact code, an inclusive range or "outside
  2xx" for `default`; you spell the test. `status_label` writes `404` or
  `4XX` through your code markup, or `not documented`. `ErrorValue` is the
  untyped value an error carries (absent, text, or a lenient JSON decode).
  `any_2xx_succeeds` is true when nothing is documented for a 2xx status,
  so any 2xx status returns nothing. An operation whose only response is
  `default` documents no 2xx but still has a body: `documented_responses`
  files that `default` as a `2XX` success with the same payload, and keeps
  it among the errors for the non-2xx statuses. Beside a documented 2xx,
  `default` stays an error only, and an undocumented 2xx is an unexpected
  status.
- `param_shape` and `ParamShape`: how a parameter value is serialized
  (scalar, array, object, JSON).
- `param_encoding` and `ParamEncoding`: how a parameter goes on the wire.
  `ValueEncoding` is one text (`TextForm::Text` or `Json`), one text per
  array item, or key/value pairs. `WireArgs` holds only the `style`,
  `explode` and `allowReserved` arguments the runtime call for that
  location takes. `plan_client` stores it on `ParamPlan::encoding`; a
  transport with its own plan (Rust, Python) calls `param_encoding` directly.
- `plan_schemes` and `SchemeKind`: the security schemes that some operation
  uses. `used_schemes` is the set of scheme ids that a list of operations
  requires.
- `is_path_param`: whether a parameter fills a path segment `{name}`. A
  query or header parameter may share the wire name, so match the location
  too.
- `FixedNames::claim`: numbers your fixed class names against the names the
  models declare. It returns the collisions to report as
  `I-NAME-COLLISION`. `unique_number` is the numbering rule.
- `is_form_only_with_files`, `mentions_deprecated`, `has_bytes` and
  `part_item`: IR queries.
- `plan_body` (`BodyPlanner`), `claim_type_names`,
  `signature_uses_deprecated`, `body_uses_deprecated` and
  `stream_uses_deprecated`: the body argument, the type-name claim and the
  deprecation walk. `plan_client` and the Go and Java plans share them.

`plan_client` and `ClientSyntax` (`Plan`, `OpPlan`, `ParamPlan`,
`MethodPlan`, `BodyPlan`, `PartPlan`, `Holder`, `Shape`) make the whole
request plan. The plan runs from argument lists and methods per request
content to inline form structs and form parts. The Kotlin `okhttp` and Swift
`urlsession` transports use it.

Implement `ClientSyntax` with only what is your language's own:

- `unescape`;
- the tables `fixed_names`, `shadowing_types`, `client_members` and
  `reserved_args`;
- `claim_model_type`, which adds reserved names per model;
- `argument`, which gives the label and local name of a parameter, given
  the labels already taken;
- the words `bytes_ty`, `array_ty`, `none` and `status_words`.

The plan assumes `T?`, `Nullable<T>`, `String` and `FileUpload`.
Parameter, body and part types are `Code`, and so are the type hooks
(`optional_ty`, `optional_param_ty`, `nullable_ty`, `present_ty`,
`body_decl`, `array_ty`): build them with `Code::wrap` so model references
stay references.
`ParamPlan::label` equals `name` when the language has no argument labels.

If your plan differs more (pointers, params classes, unboxed types), keep
your own `plan.rs` and use the building blocks above.

Your `plan.rs` keeps these parts:

- the constant tables;
- your `ClientSyntax` implementation, or, without it, argument and method
  naming, type expressions and imports, the shape of your
  `Plan`/`OpPlan`/`ParamPlan`, and form-part planning.

Keep the plan the single source for both `codegen.rs` and the conformance
runner generator.

### 8.3 Streaming responses

Two transport features cover streaming responses:

- `event_stream_response`: a 2xx `text/event-stream` response, which is a
  stream of server-sent events (SSE).
- `json_lines_response`: a newline-delimited JSON response.

They map to `ResponseKind::EventStream` and `JsonLines`. `docs/ir.md` §11
has the wire rules and the runtime contract.

A transport that does not list them in `supports()` is rejected for a spec
that uses them (`E-CAPABILITY-MISSING`, naming the operation). List them
only when you implement **both**, for every `data` mode and every call
flavor you have (sync and async).

The planner (`geirs_plugin::client`, `client/stream.rs`) decides. You
render. The planner provides:

- `Payload::Stream(StreamPayload)` from `payload_of`. A stream beside the
  primary content is an alternative (see below). `StreamPayload` has:
  - `kind`: `StreamKind::Sse` or `Lines`.
  - `content_type`.
  - `data` (`geirs_core::EventData`): `Text` or `Json { ty, nullable }`.
    It is always `Json` for lines.
  - `events`: non-empty for by-event SSE. Then `data` is the named
    adjacently tagged union.
  - `item_type()`: the `TypeRef` of one item with nullability folded in.
    It returns `None` for text.
- `plan_responses_with` takes `ResponseTypes { event_stream, json_lines }`.
  These are the closures that wrap an item type (`EventStream<T>`,
  `JsonLines<T>`). The `ClientSyntax` methods `event_stream_ty` and
  `json_lines_ty` default to those names.
  - When the operation's one success response is a stream, the neutral
    decision is `ShapeKind::Stream { item_ty, value_ty, kind }`. In
    `plan_client` it is `Shape::Stream { value, item, kind }`.
  - Declared response headers are then not typed. The stream exposes the raw
    ones.
  - `ResponseItem::value_ty` is the wrapped type.
- **The `<op> stream` alternative** (`I-STREAM-ALTERNATIVE`, `docs/ir.md`
  §11). It applies to an operation whose single 2xx response offers JSON
  and a stream:
  - `stream_alternative(&Response)` and `op_stream_alternative(&Operation)`
    give the `StreamPayload`.
  - `stream_method_name(&Name)` gives the method name (`complete` becomes
    `complete stream`).
  - `plan_responses_with(op, types, shape, Alternative::Stream)` gives the
    responses of that method: 2xx is the stream, errors are unchanged.
    `documented_responses(op, Alternative::Stream)` gives them without
    language words.
  - `accept_header_of(op, Variant)` gives its `Accept` value.
  - With `plan_client`, it is `OpPlan::stream: Option<StreamAlternative {
    names, response, accept }>`. `names` is parallel to `OpPlan::methods`
    (same arguments and body per index). The planner assigns it after every
    primary method name, so a real operation `chat_stream` keeps its name.
  - Transports that do not stream ignore the alternative. A transport that
    lists the streaming features generates the stream methods too.
  - The own planners (Rust, Python, Go, TypeScript, Java) do the same
    two-pass naming.
  - `uses_event_stream`, `uses_json_lines` and `uses_event_union` count
    alternatives.
- **Stream handle.** Every stream exposes, in the language's idiom:
  - the status;
  - the raw, case-insensitive headers;
  - `last_event_id` and `retry` (SSE; `retry` is the last valid `retry:`
    line).

  The conformance runners report them (`docs/conformance.md`, "Streaming
  responses"). The client does not reconnect.
- `accept_header(op)` (also `OpPlan::accept`) gives the `Accept` value that
  a streaming call sends. It returns `None` for every other operation,
  whose requests must not change.
- `uses_event_stream(ir)`, `uses_json_lines(ir)` and `uses_event_union(ir)`
  tell you what to emit. Emit the stream decoder, its dependencies and the
  event table **only when true**. Then the output of specs without
  streaming stays byte-identical.
- `event_decl_table(events)` gives the `(event name, "json" | "text" |
  "none")` rows of a by-event stream.

You implement the following once per runtime. The runtime is inlined
([plugin-inlined-runtime](../adr/plugin-inlined-runtime.md)).

- The SSE decoder and the line decoder of `docs/ir.md` §11.
- The generic `SseEvent<T>` (`event`, `data`, `id`, `retry`), with the
  language's idiomatic stream type.
- Closing the connection when the consumer stops.
- Decoding through the model codec (`decode_json`, `decode_text`). For
  by-event streams, build the `{"event", "data"}` value and decode it with
  the union's codec.
- Status errors, raised before you return the stream.
- Per-item decode errors and transport errors, raised from the stream.

The corpus (`conformance/scenarios/streaming*.yaml`, `docs/conformance.md`)
pins all of this. When you list the features, switch your conformance and
compile tests to `Streaming::Include`.

### 8.2 Shared helpers

Before you write a planner or a doc-comment builder, use what
`geirs-plugin` already has. These shared helpers are internal:

| Module | What |
|---|---|
| `geirs_plugin::docs` | `paragraphs(doc, extra, sanitize)` (summary, description unless repeated, extra paragraphs), `trimmed_lines`, `prefixed`, `markdown_code`, `constraints_line(c, wrap)` |
| `geirs_plugin::client` | the planner of §8.1: `payload_of` / `Payload`, `documented_responses` / `Responses`, `plan_responses_with` / `ResponsePlan`, `param_shape` / `ParamShape`, `param_encoding` / `ParamEncoding`, `plan_schemes` / `SchemeKind`, `used_schemes`, `is_path_param`, `request_contents`, `MethodNames`, `content_words`, `FixedNames`, `unique_number`, `status_rank`, `StatusTest`, `status_label`, `ErrorValue`, `has_bytes`, `mentions_deprecated`, `is_form_only_with_files`, `part_item`, `plan_client` / `ClientSyntax`, streaming (§8.3): `stream_of`, `accept_header`, `accept_header_of`, `stream_alternative`, `op_stream_alternative`, `stream_method_name`, `plan_responses_with` / `Alternative`, `uses_event_stream`, `uses_json_lines` |
| `geirs_plugin::layout` | `partition(ir, ids)`: the split plan (cycles stay in one unit, private hoisted children join their parent); every model backend but Java (one class per file) writes one file per unit (ADR `plugin-models-split-per-unit`) |
| `geirs_plugin::client_name` / `api_name` | the default package name as words: the spec title with and without the suffix `client` (ADR `plugin-default-package-names`). The language applies its case and digit prefix |
| `geirs_plugin::json_kinds` | `json_kinds(ir, ty, binary, overridden)` / `EmitCtx::json_kinds(ty, binary)` and `JsonKinds`: the JSON kinds a value of a type can have, which an untagged union checks before it tries a variant. Go only uses it to see whether a required key can be `null`. Each model backend spells the set in its runtime's words |
| `geirs_plugin::untagged` | `EmitCtx::untagged_plan(u, options)`: the decode plan of an untagged union (each variant's kinds and shapes, and whether best fit applies), with `PlanOptions` for the binary kind, the key namespace and merged members. Every model backend spells it |
| `geirs_plugin::with_emit_ctx` | the `EmitCtx` the pipeline would build, for harness generators; codec tests use `geirs_testkit::generate::with_codec` |
| `geirs_testkit::generate::snapshot_fixtures` | the output-snapshot loop: insta settings, the fixture count and Acme checks; the language asserts each snapshot (§11) |
| `geirs_testkit::mock::start_mock` | `geirs-mock` as a child process for conformance runners |

## 9. Project files, headers, formatter

- `emit_project` runs **after** the backends. It sees their files
  (`out.paths()`) and dependencies (`out.dependencies()`). Rust
  (`src/project.rs`) writes `Cargo.toml` from `rust/Cargo.toml.jinja`. The
  name comes from the option `crate` (default `<title>-client`). It writes
  `src/lib.rs` declaring each `src/<name>.rs`.
- `comment_style(path)` returns how a file holds the header:
  `CommentStyle::Line("//")`, `Line("#")`, or `None` (JSON). The pipeline
  writes `Generated by geirs v<major>.` (`v0` today) and `Do not edit: …`.
- Write no timestamps and no absolute paths, anywhere.
- `format(cx, out)` calls `geirs_plugin::format_with(cx, out, &formatter,
  filter)`. A `Formatter` gives the tool's arguments twice:
  - `in_place`: rewrite the files it is given (`rustfmt --edition 2024`,
    `gofmt -w`). geirs formats a whole tree in one process this way.
  - `stdin`: read one file on stdin and print it (`rustfmt --emit stdout`,
    `ruff format -`). geirs uses it only to name the file a failing batch
    chokes on.
  - `keep_paths`: `true` when the tool needs the real tree (`rustfmt`
    resolves `mod` declarations). `false` gives each file a neutral name,
    for tools whose rules depend on it (ruff treats `__init__.py` apart).
  - A missing tool raises `W-FORMATTER-MISSING`.
  - A failing tool raises `W-FORMATTER-FAILED`.
  - Neither warning fails the run.

## 10. Templates and view models

- Write one template per file shape. Prefix its name with the owner id
  (`serde/struct.rs.jinja`). Embed it with `include_str!` in a
  `static TEMPLATES: &[Template]`.
- Start each template with `{# geirs:template <name> v<N> #}`. Follow it
  with a `{#- View: … -#}` comment that lists the keys the template
  receives. Bump `N` when the view changes.
- When other generated code relies on something the template defines (a
  runtime helper), bump `N` and add `min vN`:
  `{# geirs:template <name> v<N> min v<N> #}`. Older overrides then fail
  generation instead of producing broken code.
- Compute the view in Rust, as a `#[derive(Serialize)]` struct. It holds
  cased names, mapped types, finished attributes or decorators, and doc
  comment lines with their markers. Templates only loop and lay out.
  Undefined keys are errors.
- Users override a template with the target's `templates` directory (same
  relative path). They start from
  `geirs templates eject <lang> --models <id> <dir>`.

### 10.1 Filters and functions

The pipeline registers these for every template. There is no plugin hook:
language-specific escaping stays in Rust. Widths are in **bytes**
(`str::len`), the rule the Kotlin and Java generators use.

- `lines | indent_lines(prefix)` prefixes every non-empty line of a list
  with `prefix`. `prefix` is a string such as `"\t"`, or a count of spaces.
  Blank lines stay empty. The filter returns a list.
  - The builtin `indent(n, true)` works only on a string and only with
    spaces.
  - Use `lines | join("\n") | indent(4, true)` for a string block.
  - Use `indent_lines` for lists or tabs.
- `parts | wrap_call(open, close, width, indent="", part_indent=None,
  close_on_last=false)` returns a list of lines. You can also call it as
  `wrap_call(parts, open, close, width, ...)`.
  - When `indent + open + parts|join(", ") + close` is at most `width`
    bytes, or `parts` is empty, the result is that single line.
  - Otherwise the result is `indent + open`, then one
    `part_indent + part + ","` line per part, then `indent + close`.
    `part_indent` defaults to `indent` plus four spaces.
  - With `close_on_last=true`, the last part gets `close` appended instead
    of a comma, and there is no closing line (the Java record header).
  - Kotlin uses `width=120`. The Java record header uses `width=100,
    indent="", part_indent="        ", close_on_last=true`.
  - Rust callers use `geirs_plugin::wrap_parts`, which follows the same rule
    and gives the same results.
- There is no `join_lines`. `{{ lines | join("\n") }}` already emits a list
  of lines.

### 10.2 Macro files

A shared macro file is an ordinary template named
`<dir>/_macros.<ext>.jinja`. List it in `TEMPLATES` with its own version
line. Import it with `{% import "<dir>/_macros.<ext>.jinja" as m %}` or
`{% from "<dir>/_macros.<ext>.jinja" import name %}`.

The same loader loads it, so it behaves like any template:

- A user override of the macro file reaches every template that imports it.
- `geirs templates eject` writes it with the others.
- Its version line, `W-TEMPLATE-STALE` and `min vN` work as for any template.

An importer is not re-versioned when the macro file changes. If importers
rely on the change, bump the macro file's version and give it `min`.

### 10.3 Moving text between templates

When a construct's text moves out of template X into a new template, bump
X's version and give it `min v<new>`. An existing override of X then fails
loudly instead of silently no longer applying. Start the new template at
`v1` and document its view in its header comment.

### 10.4 Testing a view

Call `geirs_testkit::views::assert_view(&set, "<template>", &view,
&allow_unused)`. It fails in two cases:

- The template reads a top-level variable that the view lacks.
- The view has a top-level key that the template never reads, unless the
  key is in `allow_unused`.

Otherwise it renders under strict undefined and returns the text. Errors
name the template and the key.

Build the set with
`TemplateSet::new(TEMPLATES, None, &mut Diagnostics::default())`. The
example is `serde_backend::view_tests` in `geirs-lang-rust`.

### 10.5 Structs and their fields

A struct is a per-construct template (`<backend>/struct.<ext>.jinja`). Put
a field macro in `_macros.<ext>.jinja` where it helps. The template
receives one view per field. The view carries:

- Finished strings for what needs escaping or language knowledge:
  identifiers, type expressions, literals, doc lines and codec snippets.
- Booleans for choices the template can make: `optional`, `nullable`,
  `read_only`, `deprecated` and so on.

Naming, type mapping, the nullability holder, constraints and imports stay
in Rust.

Do width-sensitive layout with `wrap_call` in the template, or pass
pre-wrapped lines from Rust.

`geirs_plugin::view::field_notes(field, code, read_only_verb)` builds the
common doc notes of a field: constraints, default, read-only and
write-only. Each language passes its own code-span function and wording.

Test every such template with `assert_view` and a view that exercises
every flag.

## 11. Tests (all required)

Write every test in this table.

| Test | Rust file | What |
|---|---|---|
| naming table | `src/naming.rs` | keywords, digits, shadowing |
| output snapshots | `tests/generate.rs` `output_snapshots` | every usable fixture + Acme, through `snapshot_fixtures(&fixtures, min, \|f, ir\| insta::assert_snapshot!(snapshot_name(f), tree_snapshot(&out)))` |
| determinism | `tests/generate.rs` | two runs, identical trees |
| behavior | `tests/generate.rs` | per-target names/types overrides, template override + `W-TEMPLATE-STALE`, validation on/off, form-only types, read-only fields |
| codec | `tests/codec.rs` | every `CodecContract` snippet, through `generate::with_codec` |
| toolchain session | `tests/toolchain.rs` | one `geirs_testkit::session::Adapter` per lane; `run(&adapter, "<lang>-session")` builds every fixture + Acme on the option sets of `geirs_testkit::matrix` and runs the phases below |
| build | `Adapter::build` | every unit through the language's strictest common linters (Rust: `cargo clippy --all-targets -- -D warnings`) |
| round-trip | `Phase::RoundTrip` + `src/roundtrip.rs` | every case of `Unit::cases_json` passes: the generated cases, then a fixture's authored `cases.json` |
| behavior | `Phase::Behaviour` (transports) | the hand-written client tests, against a stub |
| conformance | `Phase::Conformance` + `src/conformance.rs` (transports) | every scenario of the corpus, through `geirs-mock`; the session checks the count |

Gate `src/roundtrip.rs` and `src/conformance.rs` behind a `test-support`
cargo feature, so that the `geirs` binary does not compile them. Enable the
feature for the crate's own tests with a self dev-dependency:
`geirs-lang-<x> = { path = ".", features = ["test-support"] }`.
Then `cargo test -p geirs-lang-<x>` needs no extra flags. Gate any item
that only these modules use too. Otherwise the production build warns about
dead code.

`crates/geirs-testkit` provides these helpers:

- `generate::usable_fixtures()`: every fixture without normalization
  errors, Acme included. `generate::with_operations` keeps the fixtures
  whose spec has operations, for a transport's snapshots.
- `generate::snapshot_fixtures(fixtures, min, snapshot)`: the output
  snapshot loop. It checks that there are at least `min` fixtures and that
  Acme is one, then calls `snapshot` for each under
  `generate::snapshot_settings()` (the `snapshots` directory beside the
  test file, no module prefix). `snapshot` generates and calls
  `insta::assert_snapshot!` itself, so the snapshot files stay beside the
  test. Use `snapshot_settings()` alone for a snapshot test that does not
  loop over fixtures.
- `generate::with_codec(language, ir, target, f)`: calls `f` with the
  `EmitCtx` that generation builds and its `CodecContract`, for codec
  tests.
- `generate::target`, `generate::package_name` and `generate::write_tree`.
- `generate::Scratch`: a directory outside the repository, kept between
  runs so the build tool reuses its output. Write every file through it,
  and call `prune` before the first build command. Use it for a harness
  whose tool builds incrementally (SwiftPM, Gradle, cargo).
- `generate::scratch_dir`: a directory outside the repository, emptied
  on every call.
- `generate::shared_target_dir`.
- `matrix::{Axis, option_sets, plan, EVERYWHERE}`: declare the options a
  check varies; build each fixture on one pairwise option set, and Acme and
  `EVERYWHERE` on every set.
- `generate::spec_ir(text)` and `generate::spec_ir_with(text, config)`:
  the IR of a spec held as text, such as a test-only edge spec.
  `KEEP_DEPRECATED` is the config that keeps deprecated operations.
- `toolchain::{CARGO, Language, Toolchain::ensure, run_in, run_ok}`.
  `run_ok` fails the test with the command, its directory and its output.
- `session::{Adapter, Spec, Plan, Unit, Phase, run}`: the toolchain
  session. The adapter declares its `Spec` and writes, builds and runs;
  the session does the rest, opt-in included.

Toolchain checks are opt-in:

1. Define your toolchain as a `Toolchain` constant (`go`, `swift`, `gradle`).
2. Add your language's variant and variable to `Language`.
3. Name both in your adapter's `Spec`: `session::run` checks them first.

The session skips unless `GEIRS_TOOLCHAIN_TESTS_<LANG>=1` or
`GEIRS_TOOLCHAIN_TESTS=1` is set. It skips with a message when a
toolchain is missing. It fails when `GEIRS_REQUIRE_TOOLCHAINS=1` is set. CI
always sets that variable, and it opts every language in.

Output snapshots are not toolchain checks. They always run.

**Round-trip runner.** Read the case file (format in
`crates/geirs-testkit/src/roundtrip.rs`). For each case:

1. Look the `type` (a `TypeId`) up in the IR to get its generated name.
2. Decode `json`.
3. Check the result against `expect`:
   - `roundtrip`: re-encode, and compare with `encoded` or `json`
     semantically.
   - `unknown_preserved`: the same, and the value decoded into the unknown
     variant.
   - `decode_error`: decoding fails.

Generate the dispatch (TypeId to type) from the IR, as
`geirs_lang_rust::roundtrip::harness` does.

A fixture may carry authored cases in a `cases.json` beside its spec, in
the same format. They pin the decoder's choice where the generator cannot
pick a value: a value two untagged variants fit, a missing or unknown key,
a tie. The session appends them to the generated cases of each type, so a
runner that reads `Unit::cases_json` checks them with no change. A case
that fails is a decoder bug: fix it, or name it in `Spec::case_skips`
(`<spec>/<type>/<case>`) next to the issue that tracks it.

Put many generated packages in **one** build where your toolchain allows
it. Rust uses one temporary cargo workspace with a shared target dir. This
keeps the full compile check of every fixture and option set fast.

## 12. Diagnostics

Plugins report through `cx.warn(code, pointer, message)` and
`cx.emit(Diagnostic)`. For a new code, add it to:

- `geirs_core::diag::codes`;
- `CODES`, with `layer: Layer::Generate` when only generation raises it;
- the table in `docs/ir.md` §16, by running
  `GEIRS_UPDATE_DOCS=1 cargo test -p geirs-core`;
- a test that raises it.

An error fails the target after emission. Prefer up-front errors
(capabilities) over emit-time errors.

## 13. Definition of done

A plugin is done when every item holds:

- [ ] Registered; `geirs plugins --json` lists it with options, capabilities, templates.
- [ ] Naming and type-mapping tables above filled in, in your crate docs.
- [ ] Every fixture and Acme: output snapshot, clean compile + strict lint,
      round-trip passes (unknown values preserved, authored `cases.json`
      included).
- [ ] Codec snippets tested. Transports: conformance corpus passes.
- [ ] `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
      `cargo test --workspace`, `cargo insta test --workspace --check`.
- [ ] Record any new architectural trade-off under the [ADR guidelines](../adr/AGENTS.md).
      Track known gaps and contract change requests in GitHub issues.
