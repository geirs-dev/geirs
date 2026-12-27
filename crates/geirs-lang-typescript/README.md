# geirs-lang-typescript

The TypeScript language plugin of [geirs](https://github.com/geirs-dev/geirs)
(`language = "typescript"`). It generates an ESM npm package with
tree-shakeable modules, a strict `tsconfig.json` and ESLint and Biome
configs. The code is formatted the way Biome writes it.

The `plain` models have no runtime dependency. The `zod` and `valibot` models
add one: the schema library.

| Selection | Generates |
|---|---|
| `models = "plain"` | interfaces and types with per-type decode/encode functions (`JSON.parse`/`JSON.stringify` only), one module per unit |
| `models = "zod"` | the `plain` models plus a Zod 4 schema per type. The schema describes the TypeScript value and has the type's own name: `Pet` is the type and its schema (`schema_names = "prefixed"`: `zPet`). `validation = "on"` adds the spec's constraints, and the client checks request bodies before sending. |
| `models = "valibot"` | the same with Valibot 1 (`Pet`, or `vPet` when prefixed) |
| `transport = "fetch"` | standard `fetch` (browsers, Node >= 18): one module per operation, typed errors, per-call options, an opt-in aggregate client |
| `transport = "none"` | models only |

Generated layout:

```text
package.json            ESM only, "sideEffects": false
tsconfig.json           strict, noUncheckedIndexedAccess, exactOptionalPropertyTypes, …
eslint.config.js        typescript-eslint strictTypeChecked + stylisticTypeChecked
biome.json              formatter settings
src/index.ts            models + runtime API
src/models/<unit>.ts    types and codecs
src/schemas/<unit>.ts   zod / valibot models: each type, its schema (same name) and its codecs
src/runtime/*.ts        codecs, base64, files; http, errors, auth, params, form (client)
src/operations/<op>.ts  one function per operation (client)
src/client.ts           createApiClient: every operation bound to one client
```

```toml
[[targets]]
language  = "typescript"
models    = "plain"
transport = "fetch"
out       = "clients/typescript"
[targets.options]
package  = "@acme/client"  # the npm name; default: the spec title plus `-client`
version  = "0.1.0"
target   = "ES2022"        # ES2020 to ES2024, or ESNext
datetime = "string"        # or "date"
```

With schemas:

```toml
models = "zod"                 # or "valibot"
[targets.options]
package      = "@acme/client"
validation   = "on"            # constraints in the schemas; request bodies checked
schema_names = "unified"       # default; "prefixed" keeps hey-api's zPet / vPet
```

```ts
import { Color, CreatePagePayload, createClient } from "@acme/client";

const payload: CreatePagePayload = CreatePagePayload.parse(form); // type and schema, one name
Color.Red;                                                         // enum members ride on the schema
```

This plugin is compiled into the `geirs` command-line tool. Use it through `geirs.toml`, not as a library. Its API can change between versions.
