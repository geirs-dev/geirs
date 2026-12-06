// Behavior of the generated query helpers (fixtures/specs/query-helpers), with
// a mock `fetch`: TanStack Query's `QueryClient` and `MutationObserver`, and
// Pinia Colada's query cache. Compiled with the generated package.

import assert from "node:assert/strict";
import { test } from "node:test";
import { PiniaColada, useInfiniteQuery, useQueryCache } from "@pinia/colada";
import { InfiniteQueryObserver, MutationObserver, QueryClient } from "@tanstack/react-query";
import { createPinia } from "pinia";
import { createApp } from "vue";
import { ApiError, createClient } from "../pkg/src/index.js";
import {
  createPetMutation,
  getPetOptions,
  listOrdersInfiniteOptions,
  listOrdersQueryKey,
  listPetsInfiniteOptions,
  listPetsInfiniteQueryKey,
  listPetsOptions,
  listPetsQueryKey,
  type QueryError,
} from "../pkg/src/tanstack-query/index.js";
import { listPetsInfiniteQuery, listPetsQuery } from "../pkg/src/pinia-colada/index.js";

interface Seen {
  url: string;
  method: string;
  body: string;
  signal: AbortSignal | undefined;
}

function mock(respond: (seen: Seen) => Response | Promise<Response>): {
  fetch: typeof fetch;
  seen: Seen[];
} {
  const seen: Seen[] = [];
  const f: typeof fetch = async (input, init) => {
    const s: Seen = {
      url: String(input),
      method: init?.method ?? "GET",
      body: typeof init?.body === "string" ? init.body : "",
      signal: init?.signal ?? undefined,
    };
    seen.push(s);
    return respond(s);
  };
  return { fetch: f, seen };
}

function json(value: unknown, status = 200): Response {
  return new Response(JSON.stringify(value), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

/** A client whose cache entries never schedule a garbage collection timer (it would keep `node` alive). */
function newClient(): QueryClient {
  return new QueryClient({ defaultOptions: { queries: { gcTime: Infinity }, mutations: { gcTime: Infinity } } });
}

const BASE = "https://api.example.test";
const PAGE = { items: [{ id: "p1", name: "Rex" }], nextCursor: "c2" };

test("fetchQuery returns the decoded body and sends the arguments", async () => {
  const m = mock(() => json(PAGE));
  const client = createClient({ baseUrl: BASE, fetch: m.fetch });
  const qc = newClient();
  const page = await qc.fetchQuery(listPetsOptions(client, { limit: 2 }));
  assert.deepEqual(page, PAGE);
  assert.equal(m.seen.length, 1);
  assert.equal(m.seen[0]?.url, `${BASE}/pets?limit=2`);
});

test("the key is [operation, baseUrl, args] and no arguments equal {}", () => {
  const client = createClient({ baseUrl: `${BASE}/` });
  assert.deepEqual(listPetsQueryKey(client, { limit: 2 }), ["listPets", BASE, { limit: 2 }]);
  assert.deepEqual(listPetsQueryKey(client), listPetsQueryKey(client, {}));
  assert.deepEqual(listPetsOptions(client).queryKey, ["listPets", BASE, {}]);
});

test("a key holds dates as text and drops undefined", () => {
  const client = createClient({ baseUrl: BASE });
  const key = listOrdersQueryKey(client, { page: undefined, since: new Date(0) });
  assert.deepEqual(key, ["listOrders", BASE, { since: "1970-01-01T00:00:00.000Z" }]);
  assert.equal(JSON.stringify(key), JSON.stringify(["listOrders", BASE, { since: "1970-01-01T00:00:00.000Z" }]));
});

test("an error status rejects with the ApiError and its decoded body", async () => {
  const m = mock(() => json({ message: "no such pet" }, 404));
  const client = createClient({ baseUrl: BASE, fetch: m.fetch });
  const qc = newClient();
  await assert.rejects(qc.fetchQuery(getPetOptions(client, { petId: "x" })), (e: unknown) => {
    assert.ok(e instanceof ApiError);
    assert.equal(e.status, 404);
    assert.deepEqual(e.body, { message: "no such pet" });
    return true;
  });
});

test("cancelling a query aborts the request", async () => {
  const m = mock(
    (s) =>
      new Promise<Response>((_resolve, reject) => {
        s.signal?.addEventListener("abort", () => {
          reject(new Error("aborted"));
        });
      }),
  );
  const client = createClient({ baseUrl: BASE, fetch: m.fetch });
  const qc = newClient();
  const pending = qc.fetchQuery(listPetsOptions(client)).catch((e: unknown) => e);
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(m.seen[0]?.signal?.aborted, false);
  await qc.cancelQueries({ queryKey: ["listPets"] });
  await pending;
  assert.equal(m.seen[0]?.signal?.aborted, true);
});

test("a mutation sends its arguments", async () => {
  const m = mock(() => json({ id: "p2", name: "Tom" }, 201));
  const client = createClient({ baseUrl: BASE, fetch: m.fetch });
  const observer = new MutationObserver(newClient(), createPetMutation(client));
  const pet = await observer.mutate({ body: { id: "p2", name: "Tom" } });
  assert.deepEqual(pet, { id: "p2", name: "Tom" });
  assert.equal(m.seen[0]?.method, "POST");
  assert.equal(m.seen[0]?.url, `${BASE}/pets`);
  assert.deepEqual(JSON.parse(m.seen[0]?.body ?? ""), { id: "p2", name: "Tom" });
});

test("Pinia Colada fetches a defined query", async () => {
  const m = mock(() => json(PAGE));
  const client = createClient({ baseUrl: BASE, fetch: m.fetch });
  const app = createApp({});
  app.use(createPinia());
  app.use(PiniaColada, { queryOptions: { gcTime: false }, mutationOptions: { gcTime: false } });
  const cache = app.runWithContext(() => useQueryCache());
  const entry = cache.ensure(listPetsQuery(client, { limit: 2 }));
  const state = await cache.fetch(entry);
  assert.equal(state.status, "success");
  assert.deepEqual(state.data, PAGE);
  assert.equal(m.seen[0]?.url, `${BASE}/pets?limit=2`);
});

test("an infinite query follows nextCursor and the key leaves the page parameter out", async () => {
  const m = mock((s) =>
    s.url.includes("cursor=c2")
      ? json({ items: [{ id: "p2", name: "Tom" }] })
      : json({ items: [{ id: "p1", name: "Rex" }], nextCursor: "c2" }),
  );
  const client = createClient({ baseUrl: BASE, fetch: m.fetch });
  const qc = newClient();
  const data = await qc.fetchInfiniteQuery({
    ...listPetsInfiniteOptions(client, { limit: 1 }),
    pages: 2,
  });
  assert.equal(data.pages.length, 2);
  assert.deepEqual(
    data.pages.map((p) => p.items.map((i) => i.id)),
    [["p1"], ["p2"]],
  );
  assert.deepEqual(
    m.seen.map((s) => s.url),
    [`${BASE}/pets?limit=1`, `${BASE}/pets?cursor=c2&limit=1`],
  );
  assert.deepEqual(listPetsInfiniteQueryKey(createClient({ baseUrl: BASE }), { limit: 1, cursor: "x" }), [
    "listPets",
    BASE,
    { limit: 1 },
    "infinite",
  ]);
});

test("the caller gives getNextPageParam when the next page is not in the body", async () => {
  const m = mock((s) => json(s.url.includes("page=2") ? [] : [{ id: "o1", placedAt: "2024-05-01T10:00:00Z" }]));
  const client = createClient({ baseUrl: BASE, fetch: m.fetch });
  const qc = newClient();
  const data = await qc.fetchInfiniteQuery({
    ...listOrdersInfiniteOptions(client, {}, {
      getNextPageParam: (last, _all, page) => (last.length > 0 ? (page ?? 1) + 1 : undefined),
    }),
    pages: 3,
  });
  assert.equal(data.pages.length, 2);
  assert.deepEqual(
    m.seen.map((s) => s.url),
    [`${BASE}/orders`, `${BASE}/orders?page=2`],
  );
});

/** Type-checked only: Pinia Colada accepts the infinite helper. */
export function infiniteQueryTypeChecks(): unknown {
  const client = createClient({ baseUrl: BASE });
  return useInfiniteQuery(() => listPetsInfiniteQuery(client, { limit: 1 }));
}

type Equal<A, B> =
  (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false;

/** Type-checked only: the error of a TanStack infinite query is a `QueryError`. */
export function infiniteErrorIsQueryError(): true {
  const client = createClient({ baseUrl: BASE });
  const observer = new InfiniteQueryObserver(newClient(), listPetsInfiniteOptions(client));
  const error = observer.getCurrentResult().error;
  const same: Equal<typeof error, QueryError | null> = true;
  return same;
}
