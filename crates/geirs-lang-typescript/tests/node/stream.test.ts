// Behavior of the streaming responses of a generated fetch client
// (tests/node/stream-spec.yaml) with a mock `fetch`: resources are released
// when the consumer stops, status errors come before the stream, failures
// and pieces split anywhere are handled. Compiled with the generated package.

import assert from "node:assert/strict";
import { test } from "node:test";
import { ApiError, StreamDecodeError, createClient } from "../pkg/src/index.js";
import { events, lines } from "../pkg/src/operations/index.js";

interface Probe {
  cancelled: boolean;
  fetch: typeof fetch;
  accept: string | null;
}

/**
 * A `fetch` answering with `chunks` (strings or bytes); then the body ends,
 * errors with `failure`, or (`"open"`) stays open like a live connection.
 */
function probe(
  chunks: (string | Uint8Array)[],
  status = 200,
  failure?: Error | "open",
): Probe {
  const p: Probe = { cancelled: false, accept: null, fetch: fetch };
  const encoder = new TextEncoder();
  p.fetch = (_input, init) => {
    p.accept = new Headers(init?.headers).get("Accept");
    let i = 0;
    const body = new ReadableStream<Uint8Array>({
      pull(controller) {
        const chunk = chunks[i++];
        if (chunk !== undefined) {
          controller.enqueue(typeof chunk === "string" ? encoder.encode(chunk) : chunk);
          return undefined;
        }
        if (failure === undefined) {
          controller.close();
        } else if (failure === "open") {
          return new Promise<void>(() => undefined);
        } else {
          controller.error(failure);
        }
        return undefined;
      },
      cancel() {
        p.cancelled = true;
      },
    });
    return Promise.resolve(new Response(body, { status }));
  };
  return p;
}

/** Lets the cancellation of a body (which runs asynchronously) happen. */
const settle = (): Promise<void> => new Promise((resolve) => setImmediate(resolve));

const client = (p: Probe) => createClient({ baseUrl: "http://x", fetch: p.fetch });

test("events are decoded across pieces and the Accept header is sent", async () => {
  const bytes = new TextEncoder().encode("id: 7\r\ndata: héllo ☃\r\n\r\n");
  const pieces = Array.from(bytes, (b) => new Uint8Array([b]));
  const p = probe(pieces);
  const got = [];
  for await (const e of await events(client(p))) {
    got.push(e);
  }
  assert.deepEqual(got, [{ event: "message", data: "héllo ☃", id: "7", retry: undefined }]);
  assert.equal(p.accept, "text/event-stream");
  assert.equal(p.cancelled, false);
});

test("leaving the loop early cancels the body", async () => {
  const p = probe(["data: a\n\n", "data: b\n\n", "data: c\n\n"]);
  for await (const e of await events(client(p))) {
    assert.equal(e.data, "a");
    break;
  }
  await settle();
  assert.equal(p.cancelled, true);
});

test("close() releases a stream that was never iterated, and is idempotent", async () => {
  const p = probe(["data: a\n\n"]);
  const stream = await events(client(p));
  stream.close();
  stream.close();
  await settle();
  assert.equal(p.cancelled, true);
});

test("a status error is thrown before any stream", async () => {
  const p = probe(["nope"], 404);
  await assert.rejects(events(client(p)), (e: unknown) => e instanceof ApiError && e.status === 404);
});

test("JSON lines: final line without a break, CRLF, blanks and a record separator", async () => {
  const p = probe(["1\r\n\r\n", "\u001e2\n3"]);
  const got: number[] = [];
  for await (const n of await lines(client(p))) {
    got.push(n);
  }
  assert.deepEqual(got, [1, 2, 3]);
});

test("a line that does not decode fails the iteration after the good ones", async () => {
  const p = probe(["1\nx\n2\n"], 200, "open");
  const got: number[] = [];
  await assert.rejects(
    (async () => {
      for await (const n of await lines(client(p))) {
        got.push(n);
      }
    })(),
    (e: unknown) => e instanceof StreamDecodeError && e.text === "x",
  );
  assert.deepEqual(got, [1]);
  await settle();
  assert.equal(p.cancelled, true);
});

test("a failing connection surfaces from the iteration", async () => {
  const p = probe(["data: a\n\n"], 200, new Error("reset"));
  const got: string[] = [];
  await assert.rejects(
    (async () => {
      for await (const e of await events(client(p))) {
        got.push(e.data);
      }
    })(),
    /reset/,
  );
  assert.deepEqual(got, ["a"]);
});
