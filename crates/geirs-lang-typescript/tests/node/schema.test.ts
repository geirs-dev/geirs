// Behavior of the zod and valibot models (tests/node/schema-spec.yaml,
// `validation = "on"`, unified schema names): request bodies are checked
// before they are sent, errors name the offending path, and one import from
// the package root gives a type, its schema and its codecs. Compiled with
// both generated packages, run with `node` (no `--test`).

import assert from "node:assert/strict";
import { test } from "node:test";
import * as v from "valibot";
import * as z from "zod";
import * as valibotClient from "../valibot/src/index.js";
import * as valibotOps from "../valibot/src/operations/index.js";
import * as zodClient from "../zod/src/index.js";
import * as zodOps from "../zod/src/operations/index.js";

type Thing = zodClient.Thing;

/** A mock `fetch` that records each request body and answers 204. */
function mock(): { fetch: typeof fetch; bodies: unknown[] } {
  const bodies: unknown[] = [];
  const f: typeof fetch = (_input, init) => {
    bodies.push(init?.body);
    return Promise.resolve(new Response(null, { status: 204 }));
  };
  return { fetch: f, bodies };
}

const good: Thing = {
  displayName: "Disc",
  code: "ABC",
  count: 3,
  tags: ["a", "b"],
  shape: { kind: "circle", radius: 1 },
  color: zodClient.Color.Red,
};

const flavours = [
  { name: "zod", m: zodClient, ops: zodOps },
  { name: "valibot", m: valibotClient, ops: valibotOps },
] as const;

/** The `ValidationError` of a rejected call (and nothing was sent). */
async function rejected(
  m: typeof zodClient | typeof valibotClient,
  call: () => Promise<unknown>,
  sent: unknown[],
): Promise<zodClient.ValidationError> {
  try {
    await call();
  } catch (e) {
    assert.ok(e instanceof m.ValidationError, `expected a ValidationError, got ${String(e)}`);
    assert.ok(e instanceof Error);
    assert.equal(sent.length, 0, "nothing is sent");
    return e;
  }
  assert.fail("the call was not rejected");
}

for (const { name, m, ops } of flavours) {
  test(`${name}: a valid body is sent as JSON`, async () => {
    const { fetch, bodies } = mock();
    const client = m.createClient({ baseUrl: "https://api.test", fetch });
    await ops.createThing(client, { body: good });
    assert.equal(bodies.length, 1);
    assert.deepEqual(JSON.parse(String(bodies[0])), {
      display_name: "Disc",
      code: "ABC",
      count: 3,
      tags: ["a", "b"],
      shape: { kind: "circle", radius: 1 },
      color: "red",
    });
  });

  test(`${name}: string, integer and array constraints are checked`, async () => {
    const cases: [Thing, string][] = [
      [{ ...good, displayName: "D" }, "$.displayName"],
      [{ ...good, code: "abc" }, "$.code"],
      [{ ...good, count: 11 }, "$.count"],
      [{ ...good, count: 2.5 }, "$.count"],
      [{ ...good, tags: ["a", "B1"] }, "$.tags[1]"],
      [{ ...good, tags: ["a", "a"] }, "$.tags"],
    ];
    for (const [body, path] of cases) {
      const { fetch, bodies } = mock();
      const client = m.createClient({ baseUrl: "https://api.test", fetch });
      const e = await rejected(m, () => ops.createThing(client, { body }), bodies);
      assert.deepEqual(
        e.issues.map((i) => i.path),
        [path],
        `${JSON.stringify(body)}: ${e.message}`,
      );
      assert.ok(e.message.startsWith(`${path}: `), e.message);
    }
  });

  test(`${name}: a union reports the variant the value is for`, async () => {
    const { fetch, bodies } = mock();
    const client = m.createClient({ baseUrl: "https://api.test", fetch });
    const body: Thing = { ...good, shape: { kind: "square", side: 0 } };
    const e = await rejected(m, () => ops.createThing(client, { body }), bodies);
    assert.deepEqual(
      e.issues.map((i) => i.path),
      ["$.shape.side"],
      e.message,
    );
  });

  test(`${name}: several problems are all listed`, async () => {
    const { fetch, bodies } = mock();
    const client = m.createClient({ baseUrl: "https://api.test", fetch });
    const body: Thing = { ...good, displayName: "", code: "x" };
    const e = await rejected(m, () => ops.createThing(client, { body }), bodies);
    assert.ok(e.issues.length >= 2, e.message);
    assert.match(e.message, /\(and \d+ more\)$/);
  });

  test(`${name}: an optional body is checked only when given`, async () => {
    const { fetch, bodies } = mock();
    const client = m.createClient({ baseUrl: "https://api.test", fetch });
    await ops.putThing(client);
    assert.equal(bodies.length, 1);
    assert.equal(bodies[0], undefined);
    const again = mock();
    const c2 = m.createClient({ baseUrl: "https://api.test", fetch: again.fetch });
    await rejected(m, () => ops.putThing(c2, { body: { ...good, displayName: "" } }), again.bodies);
  });

  test(`${name}: array bodies check their items`, async () => {
    const { fetch, bodies } = mock();
    const client = m.createClient({ baseUrl: "https://api.test", fetch });
    const e = await rejected(
      m,
      () => ops.createThings(client, { body: [good, { ...good, code: "no" }] }),
      bodies,
    );
    assert.deepEqual(
      e.issues.map((i) => i.path),
      ["$[1].code"],
    );
    // The inline body's own `maxItems` is not in the IR (constraints live
    // on fields, parameters and named types): three items are sent.
    const again = mock();
    const c2 = m.createClient({ baseUrl: "https://api.test", fetch: again.fetch });
    await ops.createThings(c2, { body: [good, good, good] });
    assert.equal(again.bodies.length, 1);
  });

  test(`${name}: form bodies are checked before the form is built`, async () => {
    const { fetch, bodies } = mock();
    const client = m.createClient({ baseUrl: "https://api.test", fetch });
    const file = new Uint8Array([1, 2, 3]);
    await ops.upload(client, { body: { file, title: "x" } });
    assert.ok(bodies[0] instanceof FormData);
    const again = mock();
    const c2 = m.createClient({ baseUrl: "https://api.test", fetch: again.fetch });
    const e = await rejected(m, () => ops.upload(c2, { body: { file, title: "" } }), again.bodies);
    assert.deepEqual(
      e.issues.map((i) => i.path),
      ["$.title"],
    );
    // A value that is not a file is rejected too (JavaScript callers).
    const third = mock();
    const c3 = m.createClient({ baseUrl: "https://api.test", fetch: third.fetch });
    const notAFile = 42 as unknown as Uint8Array;
    await rejected(m, () => ops.upload(c3, { body: { file: notAFile, title: "x" } }), third.bodies);
  });
}

test("zod: one import gives the type, the schema and the codecs", () => {
  const { Color, Thing } = zodClient;
  const parsed: zodClient.Thing = Thing.parse(good);
  assert.deepEqual(parsed, good);
  assert.equal(Thing.safeParse({ ...good, displayName: 1 }).success, false);
  // `satisfies` keeps the object schema: its shape and methods are there.
  assert.ok("displayName" in Thing.shape);
  const partial = Thing.pick({ displayName: true });
  assert.deepEqual(partial.parse({ displayName: "ok", extra: 1 }), { displayName: "ok" });
  // An enum's schema carries its members.
  const green: zodClient.Color = Color.Green;
  assert.equal(green, "green");
  assert.equal(Color.parse("red"), Color.Red);
  // Open (the default): a value the API description does not list is kept.
  assert.equal(Color.safeParse("blue").success, true);
  assert.equal(zodClient.isKnownColor("blue"), false);
  // Decoded values satisfy their schema.
  const decoded = zodClient.decodeThing({
    display_name: "Disc",
    shape: { kind: "square", side: 2 },
  });
  assert.equal(Thing.safeParse(decoded).success, true);
});

test("valibot: one import gives the type, the schema and the codecs", () => {
  const { Color, Thing } = valibotClient;
  const parsed: valibotClient.Thing = v.parse(Thing, good);
  assert.deepEqual(parsed, good);
  assert.equal(v.safeParse(Thing, { ...good, displayName: 1 }).success, false);
  assert.ok("displayName" in Thing.entries);
  const partial = v.pick(Thing, ["displayName"]);
  assert.deepEqual(v.parse(partial, { displayName: "ok", extra: 1 }), { displayName: "ok" });
  const green: valibotClient.Color = Color.Green;
  assert.equal(green, "green");
  assert.equal(v.parse(Color, "red"), Color.Red);
  assert.equal(v.safeParse(Color, "blue").success, true);
  assert.equal(valibotClient.isKnownColor("blue"), false);
  const decoded = valibotClient.decodeThing({
    display_name: "Disc",
    shape: { kind: "square", side: 2 },
  });
  assert.equal(v.safeParse(Thing, decoded).success, true);
});

/** Union, the value to parse, and the part of it that stays. */
const unions: [name: UnionName, value: unknown, kept?: unknown][] = [
  ["Result", { totalCount: 1, emailCount: 2 }],
  ["Result", { totalCount: 1 }],
  ["Reversed", { totalCount: 1, emailCount: 2 }],
  ["Reversed", { totalCount: 1 }],
  ["SummaryOrMap", { totalCount: 1, other: 2 }],
  ["SummaryOrMap", {}],
  // The highest-scoring member rejects the value: the next one takes it.
  ["SummaryOrMap", { totalCount: 1, other: "x" }, { totalCount: 1 }],
  ["Holder", { result: { totalCount: 1, emailCount: 2 } }],
  ["Holder", { result: null }],
  ["NullableVariant", { totalCount: 1, emailCount: 2 }],
  ["NullableVariant", null],
  // A Summary of the nested union does not have the keys of its Zed.
  ["Nested", { totalCount: 1, emailCount: 2 }],
  ["Nested", { totalCount: 1, emailCount: 2, zed: 3 }],
  // Equal scores keep the order of the members.
  ["Tie", { id: 1, left: 2, right: 3 }, { id: 1, left: 2 }],
  ["ReversedTie", { id: 1, left: 2, right: 3 }, { id: 1, right: 3 }],
  ["TotalOrExtras", { totalCount: 1, additionalProperties: { other: 2 } }],
  ["KindOrShape", { kind: "circle", radius: 1 }],
  ["KindOrShape", { $unknown: { kind: "star", points: 5 } }],
  ["TagOrEvent", { tag: "Opened", value: "now" }],
];

type UnionName =
  | "Result"
  | "Reversed"
  | "SummaryOrMap"
  | "Holder"
  | "NullableVariant"
  | "Nested"
  | "Tie"
  | "ReversedTie"
  | "TotalOrExtras"
  | "KindOrShape"
  | "TagOrEvent";

test("zod: parse keeps the best fit of an untagged union", () => {
  for (const [name, value, kept = value] of unions) {
    const schema: z.ZodType = zodClient[name];
    assert.deepEqual(schema.parse(value), kept, name);
  }
});

test("valibot: parse keeps the best fit of an untagged union", () => {
  for (const [name, value, kept = value] of unions) {
    const schema: v.GenericSchema = valibotClient[name];
    assert.deepEqual(v.parse(schema, value), kept, name);
  }
});

test("zod: a best-fit union composes like any union", async () => {
  const { Result } = zodClient;
  const value = { totalCount: 1, emailCount: 2 };
  const inferred: z.infer<typeof Result> = value;
  assert.equal(Result.options.length, 2);
  // Methods that clone the schema keep its rule.
  assert.deepEqual(Result.refine(() => true).parse(inferred), value);
  assert.deepEqual(Result.meta({ title: "Result" }).parse(value), value);
  assert.deepEqual(z.array(Result).parse([value]), [value]);
  assert.deepEqual(await Result.parseAsync(value), value);
  assert.deepEqual(Result["~standard"].validate(value), { value });
  const json = z.toJSONSchema(Result);
  assert.equal(json.anyOf?.length, 2);
  const failed = Result.safeParse({ totalCount: "x" });
  assert.equal(failed.error?.issues[0]?.code, "invalid_union");
});

test("valibot: a best-fit union composes like any union", () => {
  const { Result } = valibotClient;
  const value = { totalCount: 1, emailCount: 2 };
  const inferred: v.InferOutput<typeof Result> = value;
  assert.equal(Result.options.length, 2);
  const checked = v.pipe(
    Result,
    v.check(() => true),
  );
  assert.deepEqual(v.parse(checked, inferred), value);
  assert.deepEqual(v.parse(v.array(Result), [value]), [value]);
  assert.deepEqual(v.parse(v.config(Result, { abortEarly: true }), value), value);
  assert.deepEqual(Result["~standard"].validate(value), { typed: true, value });
  const failed = v.safeParse(Result, { totalCount: "x" });
  assert.equal(failed.issues?.[0].type, "union");
});

for (const { name, m, ops } of flavours) {
  test(`${name}: a best-fit union body is checked before it is sent`, async () => {
    const { fetch, bodies } = mock();
    const client = m.createClient({ baseUrl: "https://api.test", fetch });
    await ops.createResult(client, { body: { totalCount: 1, emailCount: 2 } });
    assert.deepEqual(JSON.parse(String(bodies[0])), { total_count: 1, email_count: 2 });
    const again = mock();
    const c2 = m.createClient({ baseUrl: "https://api.test", fetch: again.fetch });
    const e = await rejected(
      m,
      () => ops.createResult(c2, { body: { totalCount: -1, emailCount: -1 } }),
      again.bodies,
    );
    assert.ok(e.issues.length > 0 && e.issues.every((i) => i.path.startsWith("$")), e.message);
  });
}
