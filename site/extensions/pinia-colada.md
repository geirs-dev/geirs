---
description: "Generate Pinia Colada helpers for a TypeScript client from an OpenAPI spec with the geirs pinia-colada extension."
---

# Pinia Colada

The `pinia-colada` extension writes helpers for
[Pinia Colada](https://pinia-colada.esm.dev) 1.x for a TypeScript target with
the `fetch` transport.

```toml
[[targets]]
language = "typescript"
transport = "fetch"
out = "src/api"
[targets.options]
package = "@acme/client"

[targets.extensions.pinia-colada]
query_operations = ["searchStarships"]  # POST operations to treat as queries
pagination = "auto"                     # or "off"
```

The package declares `@pinia/colada` (`^1.2.0`) as an optional peer
dependency. For the key, error and pagination rules, see
[Extensions](/extensions/#query-extensions).

## Helpers

| Operation | Helpers |
|---|---|
| query | `<fn>QueryKey(client, args)`, `<fn>Query(client, args)` |
| mutation | `<fn>Mutation(client)` |
| with a page parameter | `<fn>InfiniteQueryKey(client, args)`, `<fn>InfiniteQuery(client, args, pages?)` |

`<fn>Query` returns `defineQueryOptions(...)` and `<fn>InfiniteQuery` returns
`defineInfiniteQueryOptions(...)`, so the data and error types reach Pinia
Colada's own functions, such as `useQuery`. `<fn>Mutation` returns `UseMutationOptions` with a `key` and a
`mutation`.

## Usage

Pinia Colada is built on Vue and Pinia. Pass the options from a getter, so
the query follows its reactive inputs.

```ts
import { useInfiniteQuery, useMutation, useQuery, useQueryCache } from "@pinia/colada";
import { createClient } from "@acme/client";
import {
  dockStarshipMutation,
  listStarshipsInfiniteQuery,
  listStarshipsQuery,
} from "@acme/client/pinia-colada";

const client = createClient({ baseUrl: "https://api.example.com" });
const page = ref(1);

// Pass a getter, so the query follows `page`.
const ships = useQuery(() => listStarshipsQuery(client, { page: page.value }));

const queryCache = useQueryCache();
const dock = useMutation({
  ...dockStarshipMutation(client),
  onSettled: () => queryCache.invalidateQueries({ key: ["listStarships"] }),
});
dock.mutate({ body: { name: "Aurora" } });

const all = useInfiniteQuery(() => listStarshipsInfiniteQuery(client, { limit: 20 }));
```
