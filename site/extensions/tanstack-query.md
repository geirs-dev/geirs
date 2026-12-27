---
description: "Generate TanStack Query v5 helpers for React, Vue or Solid from an OpenAPI spec with the geirs tanstack-query extension."
---

# TanStack Query

The `tanstack-query` extension writes helpers for
[TanStack Query](https://tanstack.com/query) v5 for a TypeScript target with
the `fetch` transport. It supports React, Vue and Solid. It does not support
Svelte Query or Angular.

```toml
[[targets]]
language = "typescript"
transport = "fetch"
out = "src/api"
[targets.options]
package = "@acme/client"

[targets.extensions.tanstack-query]
framework = "vue"                       # "react" (default), "vue" or "solid"
query_operations = ["searchStarships"]  # POST operations to treat as queries
pagination = "auto"                     # or "off"
```

The package declares `@tanstack/<framework>-query` as an optional peer
dependency. The versions are `^5.90.0` for React, `^5.91.0` for Solid and
`^5.99.0` for Vue. These are the first releases that export
`mutationOptions`. For the key, error and pagination rules, see
[Extensions](/extensions/#query-extensions).

## Helpers

| Operation | Helpers |
|---|---|
| query | `<fn>QueryKey(client, args)`, `<fn>Options(client, args)` |
| mutation | `<fn>Mutation(client)` |
| with a page parameter | `<fn>InfiniteQueryKey(client, args)`, `<fn>InfiniteOptions(client, args, pages?)` |

`<fn>Options` returns `queryOptions(...)`, `<fn>Mutation` returns
`mutationOptions(...)` and `<fn>InfiniteOptions` returns
`infiniteQueryOptions(...)`, all imported from the framework's package. So
the data and error types reach `useQuery` and `queryClient.getQueryData`.

## Usage

Set `framework` to the framework you use. The helpers are the same for every
framework, and only their import changes. In Vue and Solid, pass the options
from a function, so the query follows its reactive inputs.

<GLangTabs kind="framework">
<template #vue>

```ts
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/vue-query";
import { createClient } from "@acme/client";
import {
  dockStarshipMutation,
  listMissionsInfiniteOptions,
  listStarshipsInfiniteOptions,
  listStarshipsOptions,
} from "@acme/client/tanstack-query";

const client = createClient({ baseUrl: "https://api.example.com" });
const page = ref(1);

const ships = useQuery(() => listStarshipsOptions(client, { page: page.value }));

const queryClient = useQueryClient();
const dock = useMutation({
  ...dockStarshipMutation(client),
  onSuccess: () => queryClient.invalidateQueries({ queryKey: ["listStarships"] }),
});
dock.mutate({ body: { name: "Aurora" } });

// The next cursor is in the body (`nextCursor`), so nothing more is needed.
const all = useInfiniteQuery(() => listStarshipsInfiniteOptions(client, { limit: 20 }));

// The next page is not in the body, so say how to find it.
const missions = useInfiniteQuery(() =>
  listMissionsInfiniteOptions(client, {}, {
    getNextPageParam: (last, _all, page) => (last.length > 0 ? (page ?? 1) + 1 : undefined),
  }),
);
```

</template>
<template #react>

```tsx
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createClient } from "@acme/client";
import {
  dockStarshipMutation,
  listMissionsInfiniteOptions,
  listStarshipsInfiniteOptions,
  listStarshipsOptions,
} from "@acme/client/tanstack-query";

const client = createClient({ baseUrl: "https://api.example.com" });

function Starships({ page }: { page: number }) {
  const ships = useQuery(listStarshipsOptions(client, { page }));

  const queryClient = useQueryClient();
  const dock = useMutation({
    ...dockStarshipMutation(client),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["listStarships"] }),
  });

  // The next cursor is in the body (`nextCursor`), so nothing more is needed.
  const all = useInfiniteQuery(listStarshipsInfiniteOptions(client, { limit: 20 }));

  // The next page is not in the body, so say how to find it.
  const missions = useInfiniteQuery(
    listMissionsInfiniteOptions(client, {}, {
      getNextPageParam: (last, _all, page) => (last.length > 0 ? (page ?? 1) + 1 : undefined),
    }),
  );

  return <button onClick={() => dock.mutate({ body: { name: "Aurora" } })}>Dock</button>;
}
```

</template>
<template #solid>

```tsx
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/solid-query";
import { createSignal } from "solid-js";
import { createClient } from "@acme/client";
import {
  dockStarshipMutation,
  listMissionsInfiniteOptions,
  listStarshipsInfiniteOptions,
  listStarshipsOptions,
} from "@acme/client/tanstack-query";

const client = createClient({ baseUrl: "https://api.example.com" });
const [page, setPage] = createSignal(1);

const ships = useQuery(() => listStarshipsOptions(client, { page: page() }));

const queryClient = useQueryClient();
const dock = useMutation(() => ({
  ...dockStarshipMutation(client),
  onSuccess: () => queryClient.invalidateQueries({ queryKey: ["listStarships"] }),
}));
dock.mutate({ body: { name: "Aurora" } });

// The next cursor is in the body (`nextCursor`), so nothing more is needed.
const all = useInfiniteQuery(() => listStarshipsInfiniteOptions(client, { limit: 20 }));

// The next page is not in the body, so say how to find it.
const missions = useInfiniteQuery(() =>
  listMissionsInfiniteOptions(client, {}, {
    getNextPageParam: (last, _all, page) => (last.length > 0 ? (page ?? 1) + 1 : undefined),
  }),
);
```

</template>
</GLangTabs>
