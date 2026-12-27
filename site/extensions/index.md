---
description: "Extensions add files to a generated client, such as TanStack Query or Pinia Colada helpers. How to turn them on and set their options."
---

# Extensions

Extensions add files to a target's output on top of its models and client. To
turn one on, add a `[targets.extensions.<id>]` table to the target. The table
holds the extension's options. An empty table enables it with the defaults:

```toml
[[targets]]
language = "typescript"
models = "plain"
transport = "fetch"
out = "src/api"
[targets.options]
package = "@acme/client"

[targets.extensions.tanstack-query]
framework = "vue"
```

`geirs plugins <language>` lists a language's extensions and their options.

| Extension | Language | Writes |
|---|---|---|
| [TanStack Query](/extensions/tanstack-query) | TypeScript (`fetch`) | query, mutation and infinite query options for TanStack Query v5 (React, Vue, Solid) |
| [Pinia Colada](/extensions/pinia-colada) | TypeScript (`fetch`) | query, mutation and infinite query options for Pinia Colada 1.x |

## Query extensions

The TanStack Query and Pinia Colada extensions follow the same rules. Their
helpers are modules of the package, next to `operations`:
`@acme/client/tanstack-query/<operation>` (or `@acme/client/tanstack-query`
for all of them), and the same under `pinia-colada`. The query library is an
optional peer dependency of the package.

### Which helpers an operation gets

| Operation | Helpers |
|---|---|
| `GET`, `HEAD`, or listed in `query_operations` | a query key and query options |
| any other method | mutation options |
| streaming response | none |
| a page parameter (see [Pagination](#pagination)) | an infinite query key and infinite query options too |

An operation with several request contents gets one set per function
(`login`, `loginJson`). A deprecated operation's helpers carry `@deprecated`.
The helpers return plain options objects, which you pass to the library's own
`useQuery`, `useMutation` and `useInfiniteQuery`. There are no `useXxxQuery`
hooks.

### Keys and errors

A query key is the cache key the query library uses. For a query, it is
`[functionName, baseUrl, args]`, with `args` copied into plain JSON: a `Date`
becomes its ISO string, a `bigint` becomes its decimal string, and
`undefined` properties are dropped. As a result, `listPetsQueryKey(client)`
equals `listPetsQueryKey(client, {})`, and invalidating `["listPets"]`
matches every call of the operation. A mutation's key is
`[functionName, baseUrl]`.

Errors are typed `QueryError<ErrorBody>`. That is an `ApiError` (with the
operation's decoded error body), a `DecodeError` or a `RequestError`. The
query function passes the library's `signal` to the request, so canceling a
query aborts it.

### Pagination

A query operation gets infinite helpers when it has a page parameter.
geirs finds that parameter automatically, or you declare it.

- **Automatically** (`pagination = "auto"`, the default):
  - geirs looks for a string, integer or number query parameter named
    `cursor`, `pageCursor`, `pageToken`, `after`, `startingAfter`,
    `continuationToken`, `offset`, `page` or `start`. It uses the first
    match. It always accepts `cursor`, `pageCursor`, `pageToken`,
    `startingAfter` and `continuationToken`. `after`, `offset`, `page` and
    `start` are ordinary words, so geirs accepts them only when the success
    body has a next field (below) or the operation also takes a page size:
    `limit`, `pageSize`, `perPage`, `size`, `count`, `maxResults` or
    `first`.
  - The next page comes from the success body, when that body is one JSON
    object with a property named `nextCursor`, `nextPageToken`, `nextPage` or
    `nextOffset`. Otherwise you pass `getNextPageParam` yourself.
- **Declared**, for anything else. A declared entry wins over automatic
  detection, and it also applies with `pagination = "off"`:

```toml
[targets.extensions.tanstack-query]   # or pinia-colada
pagination = "auto"                  # or "off"

[[targets.extensions.tanstack-query.paginate]]
operation = "searchPets"           # operation id
param = "cursor"                   # a query parameter, by its name in the spec
next = "meta.next_cursor"          # optional: property path in the success body
```

Generation fails when an entry does not match anything: an unknown operation,
parameter or path, or an operation that is not a query.

The infinite key is the operation's key without the page parameter, followed
by `"infinite"`. geirs does not support pagination from a response header or
a request body field, or previous-page parameters.
