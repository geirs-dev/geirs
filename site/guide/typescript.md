---
title: "TypeScript client from OpenAPI"
description: "Generate a typed TypeScript client from an OpenAPI 3.0 or 3.1 spec with geirs: fetch calls, with optional Zod or Valibot schemas."
---

# TypeScript client from OpenAPI

geirs generates an ESM npm package with typed models and one function per
operation on the standard `fetch`. With the default `plain` models, it has no
runtime dependency. It targets ES2022 and Node 18 or later, or a browser.

<div class="page-note">

Every example on this page comes from the small starbase spec of the
[playground](/playground?lang=typescript). To follow along,
[install geirs](./getting-started#install-geirs) and save
[the spec](https://github.com/geirs-dev/geirs/blob/main/fixtures/specs/playground/openapi.yaml)
as `openapi.yaml`.

</div>

## Generate the client

```bash
geirs generate openapi.yaml -l typescript -o clients/typescript
```

The package is named after the title of the spec, `Starbase`, plus `client`:
you import `starbase-client`. To choose another name, add
`--option package=<name>`.

geirs formats the output with Biome when `biome` is on your `PATH`, and warns
when it is not.

To regenerate it when the spec changes, describe the target in `geirs.toml`
and run `geirs generate`:

```toml
input = "openapi.yaml"

[[targets]]
language  = "typescript"
models    = "plain"        # or "zod", "valibot"
transport = "fetch"
out       = "clients/typescript"

[targets.options]
package  = "starbase-client"   # the default, from the spec title
datetime = "string"             # or "date"
```

`target`, `version` and `schema_names` are also options. See
[TypeScript options](/docs/config#typescript-options).

## What you get

```text
clients/typescript/
├── package.json
├── tsconfig.json
└── src/
    ├── index.ts           # models and runtime types
    ├── client.ts          # createApiClient: every operation
    ├── models/            # one module per schema
    ├── operations/        # one module per operation
    ├── runtime/
    └── security.ts
```

The package also has ESLint and Biome configs. geirs owns these files. Do not
edit them: the next run overwrites them.

## Add it to your project

The package exports its compiled `dist/`, so build it first. Then install it
from its directory:

```bash
npm --prefix clients/typescript install
npm --prefix clients/typescript run build
npm install ./clients/typescript
```

Build it again after you regenerate. In a monorepo, you can add the directory
to your workspaces instead.

## Make a call

`createApiClient` binds every operation to a base URL. An operation takes an
object of its parameters and body:

```ts
import { StarshipStatus } from "starbase-client";
import { createApiClient } from "starbase-client/client";

const api = createApiClient({
  baseUrl: "https://api.example.com",
  headers: { Authorization: "Bearer my-token" },
  timeout: 10_000,
});

const ships = await api.listStarships({ status: StarshipStatus.Docked });
console.log(`${ships.length} starships`);

const ship = await api.dockStarship({ body: { name: "Aurora", bay: "B4" } });
console.log(`docked starship ${ship.id}`);
```

`createApiClient` imports every operation. In front-end code, import only the
ones you call, so your bundle holds nothing else:

```ts
import { createClient } from "starbase-client";
import { getStarship } from "starbase-client/operations/getStarship";

const client = createClient({ baseUrl: "https://api.example.com" });
const found = await getStarship(client, { starshipId: 1 });
```

A last argument sets `headers`, `timeout` or an `AbortSignal` for one call. The
client's `fetch` option replaces the global `fetch`.

### Authentication

The starbase spec declares no security scheme, so the example sends a header.
When a spec declares schemes, pass credentials in `auth`, as values or as
functions. For a bearer scheme `bearerAuth` and an API key scheme `apiKey`:

```ts
const api = createApiClient({
  baseUrl: "https://api.example.com",
  auth: { bearerAuth: "my-token", apiKey: async () => "my-key" },
});
```

A call to an operation that needs a credential you did not give throws
`RequestError`, and sends nothing.

## Handle errors

A status that is not a success throws `ApiError`. For a documented status,
`body` is the decoded error. `getStarship` documents a 404 with the `Error` schema:

```ts
import { ApiError, DecodeError } from "starbase-client";
import type { GetStarshipErrorBody } from "starbase-client/operations/getStarship";

try {
  await api.getStarship({ starshipId: 999 });
} catch (error) {
  if (error instanceof ApiError) {
    const body = error.body as GetStarshipErrorBody;
    console.log(error.status, body?.message);
  } else if (error instanceof DecodeError) {
    console.log(error.message); // a success body did not match the spec
  } else {
    throw error; // RequestError, a network error or an abort
  }
}
```

## Types

| In the spec | In TypeScript |
|---|---|
| required | `name: string` |
| optional (`bay`) | `bay?: string` |
| required and nullable (`captain`) | `captain: string \| null` |
| optional and nullable (`note`) | `note?: string \| null` |

`StarshipStatus` is a union of string literals, with a constant object of the same
name. `Owner` is a union you narrow on `kind`:

```ts
import type { Starship } from "starbase-client";

function owner(ship: Starship): string {
  switch (ship.owner?.kind) {
    case "pilot":
      return `owned by ${ship.owner.name}`;
    case "fleet":
      return `in ${ship.owner.sector}`;
    default:
      return "no owner";
  }
}
```

Decoding fails when the API sends an enum value or a union member that the
spec does not list. To keep unknown values instead, add `x-geirs-open: true`
to the enum or the `oneOf` in the spec. An open enum also accepts any string, and `isKnownStarshipStatus` tells
them apart. An open union adds a `{ $unknown }` member, with `kind` undefined.

The starbase spec has no dates. A `date-time` is a `string` by default, or a `Date`
with `datetime = "date"`. A `date` is a `string`.

## Choose a backend

| Setting | Gives you |
|---|---|
| `models = "plain"` | types with decode and encode functions, no dependency |
| `models = "zod"` | the same, plus a Zod 4 schema per type |
| `models = "valibot"` | the same, plus a Valibot 1 schema per type |
| `transport = "none"` | models only |

With `zod` or `valibot`, the schema has the name of its type, and the package
root exports it:

```ts
import { Starship } from "starbase-client";

const input: unknown = { id: 1, name: "Aurora", status: "docked", captain: null };
const result = Starship.safeParse(input); // Zod; with Valibot: v.safeParse(Starship, input)
```

## Next steps

- [Read the generated code in the playground](/playground?lang=typescript)
- [TanStack Query and Pinia Colada helpers](/extensions/)
- [What TypeScript supports](/docs/languages)
- [All TypeScript options](/docs/config#typescript-options)
- [Streaming responses](./streaming)
