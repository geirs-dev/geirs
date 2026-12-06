//! The TypeScript round-trip runner: a generated `roundtrip/run.test.ts`
//! next to a generated package's `src/`, reading the round-trip cases
//! (`geirs_testkit::roundtrip` format, saved as `roundtrip/cases.json`) and
//! checking each one as a `node:test` test.
//!
//! ```text
//! <pkg>/roundtrip/run.test.ts   one dispatch entry per type: TypeId → decode, encode, unknown check
//! <pkg>/roundtrip/cases.json    the cases
//! tsc (test config) && node --test-reporter=tap <entry importing every run.test.js>
//! ```
//!
//! Each case's JSON is decoded from JSON text (as a client receives it),
//! re-encoded, and compared semantically with `encoded` (or `json`): key
//! order ignored, numbers by value. `unknown_preserved` cases must decode
//! into the open type's unknown value (`!isKnownX(v)` for enums,
//! `$unknown` for unions). With `datetime = "date"` two date-time strings
//! compare by instant (a `Date` re-encodes in UTC).
//!
//! For the schema backends ([`harness_with_schemas`]) every decoded value
//! must also satisfy its type's schema (`zX` / `vX`): with `validation =
//! "off"` a schema accepts exactly what the decoders produce.

use std::collections::BTreeSet;

use geirs_core::{Ir, TypeId, TypeKind};
use geirs_plugin::Naming;

use crate::TsNaming;
use crate::naming::quote;
use crate::schema::{Dialect, SchemaNames, schema_name_in};

const HEAD: &str = r#"import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import * as m from "__INDEX__";

interface Case {
  name: string;
  json: unknown;
  expect: "roundtrip" | "decode_error" | "unknown_preserved";
  encoded?: unknown;
}

interface TypeCases {
  type: string;
  cases: Case[];
}

interface Entry {
  decode: (value: unknown) => unknown;
  encode: (value: unknown) => unknown;
  unknown?: (value: unknown) => boolean;
  /** The schema's verdict on a decoded value: `undefined` when it accepts it. */
  check?: (value: unknown) => string | undefined;
}

const DATE_TIME = /^\d{4}-\d{2}-\d{2}[Tt ]\d{2}:\d{2}:\d{2}(\.\d+)?([Zz]|[+-]\d{2}:\d{2})$/;

function jsonEqual(a: unknown, b: unknown): boolean {
  if (typeof a === "number" && typeof b === "number") {
    return a === b;
  }
  if (DATES && typeof a === "string" && typeof b === "string") {
    if (DATE_TIME.test(a) && DATE_TIME.test(b)) {
      return Date.parse(a) === Date.parse(b);
    }
  }
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((x: unknown, i) => jsonEqual(x, b[i]));
  }
  if (
    typeof a === "object" && a !== null && typeof b === "object" && b !== null &&
    !Array.isArray(a) && !Array.isArray(b)
  ) {
    const x = a as Record<string, unknown>;
    const y = b as Record<string, unknown>;
    const kx = Object.keys(x);
    return kx.length === Object.keys(y).length && kx.every((k) => k in y && jsonEqual(x[k], y[k]));
  }
  return a === b;
}

export function isUnknownVariant(value: unknown): boolean {
  return typeof value === "object" && value !== null && "$unknown" in value;
}
"#;

const TAIL: &str = r#"
const all = JSON.parse(readFileSync(new URL("./cases.json", import.meta.url), "utf8")) as TypeCases[];
let count = 0;
for (const tc of all) {
  const entry = entries[tc.type];
  for (const c of tc.cases) {
    count++;
    test(`${tc.type}/${c.name}`, () => {
      if (entry === undefined) {
        assert.fail(`no model for the type ${tc.type}`);
      }
      const parsed: unknown = JSON.parse(JSON.stringify(c.json));
      if (c.expect === "decode_error") {
        assert.throws(() => entry.decode(parsed), m.DecodeError);
        return;
      }
      const value = entry.decode(parsed);
      const problem = entry.check?.(value);
      assert.equal(problem, undefined, `the schema rejects the decoded value: ${String(problem)}`);
      if (c.expect === "unknown_preserved") {
        assert.ok(entry.unknown?.(value) === true, "expected the unknown value of an open type");
      }
      const back: unknown = JSON.parse(JSON.stringify(entry.encode(value)));
      const want = c.encoded ?? c.json;
      assert.ok(
        jsonEqual(back, want),
        `re-encoded as ${JSON.stringify(back)}, expected ${JSON.stringify(want)}`,
      );
    });
  }
}
test("cases ran", () => {
  assert.ok(count > 0 || all.length === 0, "no case ran");
});
"#;

/// The text of `run.test.ts` for the types of `type_ids` (the case file's
/// types). `index` is the module specifier of the package's root module
/// from the runner (`../../pkg/src/index.js`); `dates` is `true` for
/// `datetime = "date"`.
pub fn harness(ir: &Ir, type_ids: &BTreeSet<String>, index: &str, dates: bool) -> String {
    build(ir, type_ids, index, dates, None)
}

/// [`harness`] for the `zod` / `valibot` models: `schemas` is the module
/// specifier of the package's `src/schemas/index.js` from the runner.
pub fn harness_with_schemas(
    ir: &Ir,
    type_ids: &BTreeSet<String>,
    index: &str,
    schemas: &str,
    dates: bool,
    dialect: Dialect,
    names: SchemaNames,
) -> String {
    build(ir, type_ids, index, dates, Some((schemas, dialect, names)))
}

fn build(
    ir: &Ir,
    type_ids: &BTreeSet<String>,
    index: &str,
    dates: bool,
    schemas: Option<(&str, Dialect, SchemaNames)>,
) -> String {
    let naming = TsNaming;
    let mut entries = String::new();
    for id in type_ids {
        let Some(def) = ir.types.get(&TypeId::new(id.as_str())) else {
            continue;
        };
        let name = naming.type_name(&def.name);
        let unknown = match &def.kind {
            TypeKind::Enum(e) if e.open => {
                format!("unknown: (v) => !m.isKnown{name}(v as m.{name}), ")
            }
            TypeKind::TaggedUnion(u) if u.open => "unknown: isUnknownVariant, ".to_owned(),
            _ => String::new(),
        };
        let check = match schemas {
            None => String::new(),
            Some((_, d, names)) => format!(
                "check: (v) => problem(s.{}, v), ",
                schema_name_in(d, names, &name)
            ),
        };
        entries.push_str(&format!(
            "  {}: {{ decode: (v) => m.decode{name}(v), encode: (v) => m.encode{name}(v as m.{name}), {unknown}{check}}},\n",
            quote(id)
        ));
    }
    let mut head = HEAD.replace("__INDEX__", index);
    if let Some((spec, d, _)) = schemas {
        head.push_str(&format!("import * as s from \"{spec}\";\n"));
        head.push_str(match d {
            Dialect::Zod => {
                "import type * as z from \"zod\";\n\nfunction problem(schema: z.ZodType, value: unknown): string | undefined {\n  const r = schema.safeParse(value);\n  return r.success ? undefined : JSON.stringify(r.error.issues);\n}\n"
            }
            Dialect::Valibot => {
                "import * as v from \"valibot\";\n\nfunction problem(schema: v.GenericSchema, value: unknown): string | undefined {\n  const r = v.safeParse(schema, value);\n  return r.success ? undefined : JSON.stringify(r.issues.map((i) => [i.path?.map((p) => p.key), i.message]));\n}\n"
            }
        });
    }
    format!(
        "// Round-trip runner (generated for tests).\n{head}\nconst DATES: boolean = {dates};\n\nconst entries: Record<string, Entry> = {{\n{entries}}};\n{TAIL}"
    )
}
