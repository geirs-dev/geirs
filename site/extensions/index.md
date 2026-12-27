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

A key identifies an entry in the library's cache:

| Helper | Key |
|---|---|
| query | `[functionName, baseUrl, args]` |
| infinite query | the query key without the page parameter, then `"infinite"` |
| mutation | `[functionName, baseUrl]` |

To invalidate every call of an operation, use its name: `["listStarships"]`.

`args` is plain JSON. A `Date` becomes its ISO string, a `bigint` becomes its
decimal string, and `undefined` properties are dropped. So
`listStarshipsQueryKey(client)` equals `listStarshipsQueryKey(client, {})`.

Errors have the type `QueryError<ErrorBody>`: an `ApiError` with the decoded
error body, a `DecodeError` or a `RequestError`. Canceling a query aborts its
request.

### Pagination

A query operation gets infinite helpers when it has a page parameter. geirs
finds that parameter by its name, or you declare it.

#### By name

This is the default (`pagination = "auto"`). geirs looks for a string, integer
or number query parameter, and uses the first match:

| Parameter name | Accepted |
|---|---|
| `cursor`, `pageCursor`, `pageToken`, `startingAfter`, `continuationToken` | always |
| `after`, `offset`, `page`, `start` | when the response has a next field, or the operation takes a page size |

- **Next field:** `nextCursor`, `nextPageToken`, `nextPage` or `nextOffset`, in
  a success body that is one JSON object. geirs reads the next page from it.
  Without one, you pass `getNextPageParam` yourself.
- **Page size:** a parameter named `limit`, `pageSize`, `perPage`, `size`,
  `count`, `maxResults` or `first`.

#### Declared

For any other name, declare the operation. A declared entry wins over the
names, and it also applies with `pagination = "off"`:

```toml
[targets.extensions.tanstack-query]   # or pinia-colada
pagination = "auto"                  # or "off"

[[targets.extensions.tanstack-query.paginate]]
operation = "searchStarships"      # operation id
param = "cursor"                   # a query parameter, by its name in the spec
next = "meta.next_cursor"          # optional: property path in the success body
```

Generation fails when an entry does not match anything: an unknown operation,
parameter or path, or an operation that is not a query.

geirs does not support pagination from a response header or a request body
field, or previous-page parameters.
