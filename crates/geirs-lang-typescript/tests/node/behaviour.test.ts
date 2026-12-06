// Behavior of a generated fetch client (tests/node/behaviour-spec.yaml),
// with a mock `fetch`: per-call options, client defaults, auth, errors and
// decoding. Compiled with the generated package, run with `node` (no `--test`).

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ApiError,
  type Client,
  type ClientConfig,
  DecodeError,
  RequestError,
  createClient,
  decodeReport,
  decodeThing,
  decodeTree,
  encodeReport,
  encodeThing,
  isKnownColor,
  type Thing,
} from "../pkg/src/index.js";
import { createApiClient } from "../pkg/src/client.js";
import { createThing, getPublic, getThing } from "../pkg/src/operations/index.js";

interface Seen {
  url: string;
  method: string;
  headers: Headers;
  body: string;
  credentials: RequestCredentials | undefined;
  signal: AbortSignal | undefined;
}

/** A mock `fetch` answering with `respond`; records each request. */
function mock(respond: (seen: Seen) => Response | Promise<Response>): {
  fetch: typeof fetch;
  seen: Seen[];
} {
  const seen: Seen[] = [];
  const f: typeof fetch = async (input, init) => {
    const s: Seen = {
      url: String(input),
      method: init?.method ?? "GET",
      headers: new Headers(init?.headers),
      body: typeof init?.body === "string" ? init.body : "",
      credentials: init?.credentials,
      signal: init?.signal ?? undefined,
    };
    seen.push(s);
    return respond(s);
  };
  return { fetch: f, seen };
}

function json(value: unknown, status = 200, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(value), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

/** A fetch that answers only when its signal aborts (or after `ms`). */
function slow(ms: number): typeof fetch {
  return (_input, init) =>
    new Promise<Response>((resolve, reject) => {
      if (init?.signal?.aborted === true) {
        reject(init.signal.reason as Error);
        return;
      }
      const timer = setTimeout(() => {
        resolve(json({ id: "a", count: 1 }));
      }, ms);
      init?.signal?.addEventListener("abort", () => {
        clearTimeout(timer);
        reject(init.signal?.reason as Error);
      });
    });
}

const thing = { id: "a", count: 1 };

function client(extra: Partial<ClientConfig> & { fetch: typeof fetch }): Client {
  return createClient({ baseUrl: "https://api.test/v1/", auth: { bearer: "tok" }, ...extra });
}

test("the client is a frozen plain object without a trailing slash", () => {
  const c = createClient({ baseUrl: "https://api.test/v1///" });
  assert.equal(c.baseUrl, "https://api.test/v1");
  assert.ok(Object.isFrozen(c));
});

test("client headers are sent; a call's headers replace them by name, case-insensitively", async () => {
  const m = mock(() => json(thing));
  const c = client({ fetch: m.fetch, headers: { "X-Trace": "client", "X-Other": "o" } });
  await getThing(c, { id: "a" });
  await getThing(c, { id: "a", xTrace: "param" });
  await getThing(c, { id: "a", xTrace: "param" }, { headers: { "x-trace": "call" } });
  assert.equal(m.seen[0]?.headers.get("X-Trace"), "client");
  assert.equal(m.seen[1]?.headers.get("X-Trace"), "param");
  assert.equal(m.seen[2]?.headers.get("X-Trace"), "call");
  assert.equal(m.seen[2]?.headers.get("X-Other"), "o");
  assert.equal(m.seen[0]?.url, "https://api.test/v1/things/a");
});

test("a call's Authorization replaces the credential's", async () => {
  const m = mock(() => json(thing));
  const c = client({ fetch: m.fetch });
  await getThing(c, { id: "a" });
  await getThing(c, { id: "a" }, { headers: { authorization: "Bearer other" } });
  assert.equal(m.seen[0]?.headers.get("Authorization"), "Bearer tok");
  assert.equal(m.seen[1]?.headers.get("Authorization"), "Bearer other");
});

test("a credential may be an async provider, called per request", async () => {
  const m = mock(() => json(thing));
  let n = 0;
  const c = createClient({
    baseUrl: "https://api.test",
    fetch: m.fetch,
    auth: {
      bearer: () => {
        n++;
        return Promise.resolve(`t${String(n)}`);
      },
    },
  });
  await getThing(c, { id: "a" });
  await getThing(c, { id: "a" });
  assert.equal(m.seen[1]?.headers.get("Authorization"), "Bearer t2");
});

test("missing credentials fail before sending; operations without security send none", async () => {
  const m = mock(() => new Response(null, { status: 204 }));
  const c = createClient({ baseUrl: "https://api.test", fetch: m.fetch });
  await assert.rejects(getThing(c, { id: "a" }), RequestError);
  assert.equal(m.seen.length, 0);
  await getPublic(c);
  assert.equal(m.seen[0]?.headers.get("Authorization"), null);
});

test("cookie credentials go in Cookie, which a call's Cookie replaces", async () => {
  const m = mock(() => json(thing));
  const c = createClient({ baseUrl: "https://api.test", fetch: m.fetch, auth: { session: "s1" } });
  await createThing(c, { body: thing });
  await createThing(c, { body: thing }, { headers: { Cookie: "sid=s2" } });
  assert.equal(m.seen[0]?.headers.get("Cookie"), "sid=s1");
  assert.equal(m.seen[1]?.headers.get("Cookie"), "sid=s2");
});

test("credentials: include satisfies a cookie API key (browser cookies)", async () => {
  const m = mock(() => json(thing));
  const c = createClient({ baseUrl: "https://api.test", fetch: m.fetch, credentials: "include" });
  await createThing(c, { body: thing });
  assert.equal(m.seen[0]?.credentials, "include");
  assert.equal(m.seen[0]?.headers.get("Cookie"), null);
});

test("the client timeout aborts; a call's timeout replaces it; null turns it off", async () => {
  const c = client({ fetch: slow(200), timeout: 20 });
  await assert.rejects(getThing(c, { id: "a" }), (e: unknown) => {
    assert.ok(e instanceof DOMException);
    assert.equal(e.name, "TimeoutError");
    return true;
  });
  const r = await getThing(c, { id: "a" }, { timeout: null });
  assert.equal(r.id, "a");
  const fast = client({ fetch: slow(200) });
  await assert.rejects(getThing(fast, { id: "a" }, { timeout: 10 }), DOMException);
});

test("a caller's signal aborts the call, together with the timeout", async () => {
  const c = client({ fetch: slow(500), timeout: 1000 });
  const controller = new AbortController();
  const call = getThing(c, { id: "a" }, { signal: controller.signal });
  controller.abort(new Error("stop"));
  await assert.rejects(call, /stop/);
});

test("a documented JSON error status is an ApiError with the decoded body", async () => {
  const m = mock(() => json({ title: "missing" }, 404, { "X-Req": "r1" }));
  const c = client({ fetch: m.fetch });
  await assert.rejects(getThing(c, { id: "a" }), (e: unknown) => {
    assert.ok(e instanceof ApiError);
    assert.equal(e.status, 404);
    assert.equal(e.operationId, "get_thing");
    assert.deepEqual(e.body, { title: "missing" });
    assert.equal(e.headers.get("X-Req"), "r1");
    assert.equal(e.text(), '{"title":"missing"}');
    return true;
  });
});

test("a text error is a string body; an undocumented status has no body but the raw one", async () => {
  const text = client({ fetch: mock(() => new Response("busy", { status: 500 })).fetch });
  await assert.rejects(getThing(text, { id: "a" }), (e: unknown) => {
    assert.ok(e instanceof ApiError);
    assert.equal(e.body, "busy");
    return true;
  });
  const odd = client({ fetch: mock(() => new Response("teapot", { status: 418 })).fetch });
  await assert.rejects(getThing(odd, { id: "a" }), (e: unknown) => {
    assert.ok(e instanceof ApiError);
    assert.equal(e.body, undefined);
    assert.equal(new TextDecoder().decode(e.rawBody), "teapot");
    return true;
  });
  // An undocumented 2xx is an error too.
  const created = client({ fetch: mock(() => json(thing, 201)).fetch });
  await assert.rejects(getThing(created, { id: "a" }), ApiError);
});

test("a success body that does not decode is a DecodeError with a path", async () => {
  const bad = client({ fetch: mock(() => json({ id: "a", count: "1" })).fetch });
  await assert.rejects(getThing(bad, { id: "a" }), (e: unknown) => {
    assert.ok(e instanceof DecodeError);
    assert.equal(e.path, "$.count");
    return true;
  });
  const notJson = client({ fetch: mock(() => new Response("{", { status: 200 })).fetch });
  await assert.rejects(getThing(notJson, { id: "a" }), (e: unknown) => {
    assert.ok(e instanceof DecodeError);
    assert.equal(e.path, "$");
    return true;
  });
});

test("an int64 beyond 2^53 is a DecodeError, never a rounded number", () => {
  assert.throws(() => decodeThing(JSON.parse('{"id": "a", "count": 9007199254740993}')), DecodeError);
  assert.equal(decodeThing({ id: "a", count: 9007199254740991 }).count, 9007199254740991);
});

test("several success responses: the status, headers and body", async () => {
  const m = mock((s) =>
    s.body.includes("accept") ? new Response(null, { status: 202 }) : json(thing, 200, { "X-Id": "i1" }),
  );
  const c = createClient({ baseUrl: "https://api.test", fetch: m.fetch, auth: { session: "s" } });
  const r = await createThing(c, { body: thing });
  assert.equal(r.status, 200);
  if (r.status === 200) {
    assert.equal(r.body.id, "a");
    assert.equal(r.headers.get("X-Id"), "i1");
  }
  const a = await createThing(c, { body: { id: "accept", count: 2 } });
  assert.equal(a.status, 202);
  assert.equal(a.body, undefined);
});

test("read-only properties are not sent; unknown enum values and union tags survive", async () => {
  const m = mock((s) => json(JSON.parse(s.body)));
  const c = createClient({ baseUrl: "https://api.test", fetch: m.fetch, auth: { session: "s" } });
  const sent: Thing = { id: "a", count: 1, createdAt: "2024-01-02T03:04:05+02:00" };
  await createThing(c, { body: sent });
  assert.deepEqual(JSON.parse(m.seen[0]?.body ?? ""), { id: "a", count: 1 });
  const t = decodeThing({ id: "a", count: 1, color: "blue", shape: { kind: "star", n: 5 } });
  assert.equal(t.color, "blue");
  assert.equal(t.color !== undefined && isKnownColor(t.color), false);
  assert.ok(t.shape !== undefined && "$unknown" in t.shape);
  assert.deepEqual(encodeThing(t), { id: "a", count: 1, color: "blue", shape: { kind: "star", n: 5 } });
});

test("an untagged union keeps the variant that knows the most keys", () => {
  const full = { total_count: 1, email_count: 2, sms_count: 3 };
  assert.deepEqual(decodeReport(full), { totalCount: 1, emailCount: 2, smsCount: 3 });
  assert.deepEqual(encodeReport(decodeReport(full)), full);
  assert.deepEqual(decodeReport({ ...full, added_later: true }), decodeReport(full));
  assert.deepEqual(decodeReport({ total_count: 1 }), { totalCount: 1 });
  assert.deepEqual(decodeReport({ total_count: 1, sms_count: 3 }), { totalCount: 1 });
  assert.throws(() => decodeReport({ email_count: 2 }), DecodeError);
});

test("a deep recursive union decodes each level once", () => {
  let tree: object = { v: 1, w: 2 };
  for (let i = 0; i < 23; i++) {
    tree = { v: 1, w: 2, next: tree };
  }
  const start = performance.now();
  assert.deepEqual(decodeTree(tree), tree);
  assert.ok(performance.now() - start < 500, "decoding took exponential time");
});

test("the aggregate binds every operation to one client", async () => {
  const m = mock(() => json(thing));
  const api = createApiClient({ baseUrl: "https://api.test", fetch: m.fetch, auth: { bearer: "t" } });
  const r = await api.getThing({ id: "z" });
  assert.equal(r.id, "a");
  assert.equal(m.seen[0]?.url, "https://api.test/things/z");
});
