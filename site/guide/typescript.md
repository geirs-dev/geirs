---
title: "TypeScript client from OpenAPI"
description: "Generate a typed TypeScript client from an OpenAPI 3.0 or 3.1 spec with geirs: fetch calls, with optional Zod or Valibot schemas."
---

# TypeScript client from OpenAPI

geirs generates an ESM npm package with typed models and one function per
operation on the standard `fetch`. With the default `plain` models, it has no
runtime dependency. It targets ES2022 and Node 18 or later, or a browser.

<div class="page-note">

Every example on this page comes from the small pet store spec of the
[playground](/playground?lang=typescript). To follow along,
[install geirs](./getting-started#install-geirs) and save
[the spec](https://github.com/geirs-dev/geirs/blob/main/fixtures/specs/playground/openapi.yaml)
as `openapi.yaml`.

</div>

## Generate the client

```bash
geirs generate openapi.yaml -l typescript -o clients/typescript
```

The package is named after the title of the spec, `Pet Store`, plus `client`:
you import `pet-store-client`. To choose another name, add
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
package  = "pet-store-client"   # the default, from the spec title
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
import { PetStatus } from "pet-store-client";
import { createApiClient } from "pet-store-client/client";

const api = createApiClient({
  baseUrl: "https://api.example.com",
  headers: { Authorization: "Bearer my-token" },
  timeout: 10_000,
});

const pets = await api.listPets({ status: PetStatus.Available });
console.log(`${pets.length} pets`);

const pet = await api.createPet({ body: { name: "Rex", tag: "dog" } });
console.log(`created pet ${pet.id}`);
```

`createApiClient` imports every operation. In front-end code, import only the
ones you call, so your bundle holds nothing else:

```ts
import { createClient } from "pet-store-client";
import { getPet } from "pet-store-client/operations/getPet";

const client = createClient({ baseUrl: "https://api.example.com" });
const found = await getPet(client, { petId: 1 });
```

A last argument sets `headers`, `timeout` or an `AbortSignal` for one call. The
client's `fetch` option replaces the global `fetch`.

### Authentication

The pet store spec declares no security scheme, so the example sends a header.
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
`body` is the decoded error. `getPet` documents a 404 with the `Error` schema:

```ts
import { ApiError, DecodeError } from "pet-store-client";
import type { GetPetErrorBody } from "pet-store-client/operations/getPet";

try {
  await api.getPet({ petId: 999 });
} catch (error) {
  if (error instanceof ApiError) {
    const body = error.body as GetPetErrorBody;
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
| optional (`tag`) | `tag?: string` |
| required and nullable (`nickname`) | `nickname: string \| null` |
| optional and nullable (`note`) | `note?: string \| null` |

`PetStatus` is a union of string literals, with a constant object of the same
name. `Owner` is a union you narrow on `kind`:

```ts
import type { Pet } from "pet-store-client";

function owner(pet: Pet): string {
  switch (pet.owner?.kind) {
    case "person":
      return `owned by ${pet.owner.name}`;
    case "shelter":
      return `in ${pet.owner.city}`;
    default:
      return "no owner";
  }
}
```

Decoding fails when the API sends an enum value or a union member that the
spec does not list. To keep unknown values instead, add `x-geirs-open: true`
to the enum or the `oneOf` in the spec. An open enum also accepts any string, and `isKnownPetStatus` tells
them apart. An open union adds a `{ $unknown }` member, with `kind` undefined.

The pet store has no dates. A `date-time` is a `string` by default, or a `Date`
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
import { Pet } from "pet-store-client";

const input: unknown = { id: 1, name: "Rex", status: "available", nickname: null };
const result = Pet.safeParse(input); // Zod; with Valibot: v.safeParse(Pet, input)
```

## Next steps

- [Read the generated code in the playground](/playground?lang=typescript)
- [TanStack Query and Pinia Colada helpers](/extensions/)
- [What TypeScript supports](/docs/languages)
- [All TypeScript options](/docs/config#typescript-options)
- [Streaming responses](./streaming)
