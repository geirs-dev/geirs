---
description: "Configure geirs in one geirs.toml file, with completion and checks in your editor from its JSON Schema."
---

# Configuration

You configure geirs in one `geirs.toml` file. This page explains each table.
The [`geirs.toml` reference](/docs/config) lists every key with its type and
default.

You can also name the file `.geirs.toml`, to keep it out of sight. If a
directory has both, geirs reads `geirs.toml`. An unknown key is an error.

<details class="custom-block tip collapsible-tip">
<summary><svg class="tip-icon" aria-hidden="true" width="16" height="16" viewBox="0 0 16 16"><path fill="currentColor" d="M8 1.5c-2.363 0-4 1.69-4 3.75 0 .984.424 1.625.984 2.304l.214.253c.223.264.47.556.673.848.284.411.537.896.621 1.49a.75.75 0 0 1-1.484.211c-.04-.282-.163-.547-.37-.847a8.456 8.456 0 0 0-.542-.68c-.084-.1-.173-.205-.268-.32C3.201 7.75 2.5 6.766 2.5 5.25 2.5 2.31 4.863 0 8 0s5.5 2.31 5.5 5.25c0 1.516-.701 2.5-1.328 3.259-.095.115-.184.22-.268.319-.207.245-.383.453-.541.681-.208.3-.33.565-.37.847a.751.751 0 0 1-1.485-.212c.084-.593.337-1.078.621-1.489.203-.292.45-.584.673-.848.075-.088.147-.173.213-.253.561-.679.985-1.32.985-2.304 0-2.06-1.637-3.75-4-3.75ZM5.75 12h4.5a.75.75 0 0 1 0 1.5h-4.5a.75.75 0 0 1 0-1.5ZM6 15.25a.75.75 0 0 1 .75-.75h2.5a.75.75 0 0 1 0 1.5h-2.5a.75.75 0 0 1-.75-.75Z"/></svg>Editor completion</summary>

`geirs config schema` prints the JSON Schema of `geirs.toml`. To get
completion and checks in editors that read TOML schemas, such as Taplo and
Even Better TOML, save the schema and name it on the first line of
`geirs.toml`:

```bash
geirs config schema > geirs.schema.json
```

```toml
#:schema ./geirs.schema.json
input = "openapi.json"
```

</details>

## `input`

The spec, in JSON or YAML. The path is relative to `geirs.toml`.

```toml
input = "openapi.json"
```

If the API serves the spec and your repository doesn't hold a copy, pass
`--url <URL>` to `geirs generate` or `geirs check`. geirs then fetches the
spec over HTTP(S) and ignores `input`.

## `[[targets]]`

Add one `[[targets]]` entry for each client to generate.

```toml
[[targets]]
language = "rust"
models = "serde"                    # transport left out: the default, `reqwest`
out = "clients/rust"

[[targets]]
language = "python"
models = "pydantic2"
transport = "none"                  # models only
out = "clients/python-models"
templates = "templates/python"
options = { package = "acme_models" }
```

| Key | Meaning |
|---|---|
| `language` | Language ID: `rust`, `python`, `go`, `typescript`, `swift`, `kotlin` or `java` |
| `models` | Model backend ID, such as `serde`, `pydantic2` or `dataclasses` |
| `transport` | Transport ID, such as `reqwest` or `httpx2`. Defaults to the language's default transport. Set `"none"` for models only |
| `out` | Output directory, relative to `geirs.toml` |
| `templates` | Directory of template overrides ([Templates](/docs/templates)) |
| `options` | The language's and backends' options ([Language options](#language-options)) |
| `types` | Type overrides for this target |
| `names` | Renames for this target only, applied after the top-level `[names]` |
| `streaming` | What to do with streaming responses when the transport can't stream them: `"warn"` (default), `"skip"` or `"error"` ([Streaming responses](./streaming)) |
| `extensions` | Extensions to run for this target, one `[targets.extensions.<id>]` table each ([Extensions](/extensions/)) |

For the model and transport IDs of each language, and what each one
supports, see [Languages](/docs/languages).

## `[normalize]`

Choose how geirs reads the spec, for every target.

```toml
[normalize]
unsigned_from_minimum = false
```

| Key | What it does |
|---|---|
| `unsigned_from_minimum` | `true` (default): an integer with `minimum: 0` or more is unsigned. `false`: only the formats `uint8` to `uint64` are. Use `false` when your spec sets `minimum: 0` on signed values |

## `[filter]`

Choose which operations and types every target keeps.

```toml
[filter]
include_tags = ["public"]
include_paths = ["/documents/**"]
standalone = "drop"
deprecated_operations = "keep"
```

By default, geirs **leaves deprecated operations out** of every client and
keeps everything else.

| Key | Meaning |
|---|---|
| `include_tags`, `exclude_tags` | Keep only, or drop, the operations with these tags |
| `include_operations`, `exclude_operations` | Keep only, or drop, these operations, by `operationId` |
| `include_paths` | Keep only the operations on these paths. `*` matches within a segment, `**` across segments |
| `deprecated_operations` | Operations marked `deprecated: true`: `"drop"` (default) or `"keep"`. geirs always keeps an operation named in `include_operations` |
| `standalone` | Schemas that no operation uses: `"keep"` (default), `"drop"`, or the list of those to keep |
| `keep_types` | Types to keep even when nothing uses them |

## `[names]`

geirs takes names from the spec and converts them to each language's naming
style (`list_starships`, `listStarships`, `ListStarships`). To rename
something, write the new name as words, such as `launch date`. geirs splits and converts it like a
name from the spec.

| Key | Renames |
|---|---|
| `"type:<TypeId>"` | a type |
| `"field:<TypeId>.<wire_name>"` | a field (the JSON key stays the same) |
| `"field:<TypeId>.<index>"` | a tuple position, counted from 0 (`"field:Point.0" = "x"`) |
| `"variant:<TypeId>.<tag or enum value>"` | an enum member or union variant (the JSON value stays the same) |
| `"param:<operationId>.<wire_name>"` | a parameter |
| `"operation:<operationId>"` | an operation (method or function) |

```toml
[names]
"type:Starship" = "Vessel"
"field:Starship.built" = "launch_date"
"operation:list_starships" = "starships"
```

To rename for one target only, use a `[targets.names]` table. It applies after
the top-level renames. geirs reports an error when two names end up equal
(`E-NAME-COLLISION`) or when a key names nothing (`E-RENAME-UNKNOWN`).

You can also rename in the spec itself, with
[`x-geirs-name`](#settings-in-the-spec).

## `[targets.types]`

Replace a type that geirs generates with your own. The key selects what to
replace:

| Key | Replaces |
|---|---|
| `"<type>:<format>"` (`"string:date-time"`, `"integer:int32"`) or `"<type>"` | every schema of that type and format |
| `"<TypeId>"` (`"Starship"`) | a component schema: geirs **doesn't generate** it, and every use points to your type |
| a JSON pointer (`"#/components/schemas/Starship/properties/built"`) | one field or parameter |

The value is the type expression in the target language and the imports it
needs, written the way that language writes them:

| Language | `import` |
|---|---|
| Python | a statement: `"import pendulum"`, `"from decimal import Decimal"` |
| Rust | a `use` path: `"my_ints::Small"` |
| Go | an import path: `"example.com/small"`. `"encoding/json"` is an error: use a type from `encoding/json/v2` or `encoding/json/jsontext` |
| TypeScript | `"[type ]<name> from <specifier>"`: `"type Custom from custom-lib"` |

```toml
[targets.types]
"string:date-time" = { type = "pendulum.DateTime", import = "import pendulum" }
```

Your type must read and write the same JSON as the schema it replaces.
Pydantic validates it. The `dataclasses` backend decodes it with `T(value)`
and encodes it with `str(value)` or the value's `to_json_value()`.

## Settings in the spec

You can also add these keys to the spec:

| Key | Add it to | Effect |
|---|---|---|
| `x-geirs-name` | a schema, property, `oneOf` member, `prefixItems` entry (a tuple position), operation or parameter | Renames it. A `[names]` entry wins over it |
| `x-geirs-open: true` | an enum or a `oneOf` | Keeps the values the spec does not list, instead of failing to decode |
| `x-geirs-inherit: false` | a schema with a `discriminator` that others extend with `allOf` | Keeps it a plain struct |

### Schemas that extend a base with `allOf`

When a schema has a `discriminator` and no `oneOf`, geirs turns it into a union
of the schemas that extend it with `allOf`. The members of the union stay
structs that you can build and send on their own:

- geirs fixes their tag property, so you don't pass it. For example,
  `Cruiser(name: "Aurora")` sends `"shipClass": "cruiser"`.
- If two unions give a struct different tags, the tag stays an ordinary field.

The same applies to the schemas listed in a `oneOf` with a `discriminator`.

To keep the base an ordinary struct, add `x-geirs-inherit: false`. geirs then
ignores the `discriminator`, and the schemas that extend the base are plain
structs too:

```yaml
Shape:
  type: object
  x-geirs-inherit: false
  properties: {kind: {type: string}}
  discriminator: {propertyName: kind}
```

## Language options

`[targets.options]` holds the options of the target's language, model
backend and transport. To list the options your installed version supports, run
`geirs plugins <language>`. For each option's values and default, see the
[reference](/docs/config#targets-options).

geirs formats the Rust, Python, Go and TypeScript code with the formatter named
below. If it is not on your `PATH`, geirs warns and leaves the code
unformatted.

### Rust

A Rust 2021/2024 crate (`Cargo.toml`, `src/lib.rs`), formatted with rustfmt.

```toml
[targets.options]
crate    = "acme-client"   # default: the spec title in kebab case plus `-client`
edition  = "2024"          # or "2021"
datetime = "chrono"        # "chrono-utc", "time" or "string"
```

See [all options](/docs/config#rust-options).

### Python

A Python 3.11+ package (`pyproject.toml` with hatchling, src layout,
`py.typed`), formatted with ruff.

```toml
[targets.options]
package = "acme_client"    # default: the spec title in snake_case plus `_client`
python  = "3.11"           # the minimum version: 3.11 to 3.13
```

See [all options](/docs/config#python-options).

### Go

A Go module (`go.mod`, models in the root package), formatted with gofmt.

```toml
[targets.options]
module   = "github.com/acme/acme-go"   # default: the spec title plus `-client`; `go get` needs a real path
nullable = "pointer"                   # or "generic"
```

See [all options](/docs/config#go-options).

### TypeScript

An ESM (ES module) npm package with tree-shakeable modules, a strict
`tsconfig.json`, and ESLint and Biome configs, formatted with Biome.

```toml
[targets.options]
package = "@acme/client"   # default: the spec title in kebab-case plus `-client`
target  = "ES2022"         # the tsconfig target and lib
```

See [all options](/docs/config#typescript-options), and [Extensions](/extensions/) for
TanStack Query or Pinia Colada helpers.

### Swift

A Swift 6 package (`Package.swift`, `Sources/<Module>`) with strict
concurrency.

```toml
[targets.options]
package = "AcmeClient"     # default: the spec title in UpperCamelCase plus `Client`
access  = "public"         # or "internal"
```

See [all options](/docs/config#swift-options).

### Kotlin

A Kotlin/JVM Gradle module (`build.gradle.kts`,
`src/main/kotlin/<package>`) for an Android app or any JVM project. Public
declarations compile in Kotlin's explicit API mode.

```toml
[targets.options]
package = "com.acme.client"
gradle  = "standalone"     # "module" to `include` it in an Android build, or "none"
```

See [all options](/docs/config#kotlin-options).

### Java

A Maven project (`pom.xml`, `src/main/java/<package>`) for Java 17 or later.
It compiles without warnings under `javac -Xlint:all -Werror` and doclint.

```toml
[targets.options]
package = "com.acme.client"   # default: the spec title plus `.client`
java    = "17"                # or "21"
build   = "maven"             # or "none": sources only
```

See [all options](/docs/config#java-options).
