//! The TypeScript conformance runner (`docs/conformance.md` §3): a
//! generated `conformance/run.ts` next to a generated `fetch` package's
//! `src/`. It reads a scenario file (as JSON), and for each scenario arms
//! `geirs-mock`, calls the operation through the generated client (inputs
//! converted with the model codecs), fetches the mock's report, and prints
//! one JSON line:
//!
//! ```text
//! {"id": "<spec>/<name>", "requests": 1, "mismatches": [], "outcome": <outcome>}
//! outcome: {"ok": null} | {"ok": {"json": …} | {"text": …} | {"bytes_base64": …}}
//!        | {"ok": {"events": […], "status", "headers", "last_event_id"?, "retry"?}}
//!        | {"ok": {"lines": […], "status", "headers"}}   (a collected stream)
//!        | {"error": {"kind": "transport"}, "last_event_id"?, "retry"?}
//!        | {"status": 404, "body": {"json": …} | {"text": …} | {"raw_base64": …} | null}
//!        | {"decode": "<message>"} | {"failure": "<message>"}
//! ```
//!
//! The Rust test compares the lines with the scenarios' expectations
//! (`tests/conformance.rs`). The calls are generated from the same plan as
//! the client ([`crate::fetch::plans`]), so the two cannot drift apart.

use geirs_core::{BodyKind, FormPart, Primitive, StatusCode, TypeRef};
use geirs_plugin::EmitCtx;
use geirs_plugin::client::{StreamKind, StreamPayload};

use crate::fetch::plan::{FnPlan, OpPlan, Payload, ResponsePlan};
use crate::fetch::{plans, scheme_names};
use crate::imports::Imports;
use crate::naming::quote;

const HEAD: &str = r#"
interface Part {
  name: string;
  text?: string;
  json?: unknown;
  bytes_base64?: string;
  file_name?: string;
  content_type?: string;
}

interface Input {
  params?: Record<string, unknown>;
  body?: {
    json?: unknown;
    text?: string;
    bytes_base64?: string;
    multipart?: Part[];
    form?: [string, string][];
  };
  content_type?: string;
  auth?: Record<string, string>;
  stream?: boolean;
  headers?: Record<string, string>;
}

interface Scenario {
  name: string;
  operation: string;
  input?: Input;
}

type Body = { json: unknown } | { text: string } | { bytes_base64: string } | { raw_base64: string };

interface StreamMeta {
  status: number;
  headers: Record<string, string>;
  last_event_id?: string;
  retry?: number;
}

type Outcome =
  | { ok: Body | ({ events: unknown[] } & StreamMeta) | ({ lines: unknown[] } & StreamMeta) | null }
  | { error: { kind: "transport" }; last_event_id?: string; retry?: number }
  | { status: number; body: Body | null }
  | { decode: string }
  | { failure: string };

/**
 * The Fetch standard forbids a body on GET and HEAD, which an API
 * description may still declare (`refs/refs_everywhere`). Such a request
 * goes through this `node:http` fetch, injected with the client's `fetch`
 * option (the way a user sends one); everything else uses the global fetch.
 */
const injectedFetch: typeof fetch = async (input, init) => {
  const method = init?.method ?? "GET";
  if (init?.body === undefined || init.body === null || (method !== "GET" && method !== "HEAD")) {
    return fetch(input, init);
  }
  const url = new URL(input instanceof Request ? input.url : String(input));
  const headers: Record<string, string> = {};
  new Headers(init.headers).forEach((v, k) => {
    headers[k] = v;
  });
  const body = init.body as string | Uint8Array;
  headers["content-length"] = String(Buffer.byteLength(body));
  return new Promise<Response>((resolve, reject) => {
    const req = httpRequest(url, { method, headers }, (res) => {
      const chunks: Buffer[] = [];
      res.on("data", (c: Buffer) => chunks.push(c));
      res.on("end", () => {
        const h = new Headers();
        for (const [k, v] of Object.entries(res.headers)) {
          if (typeof v === "string") {
            h.set(k, v);
          }
        }
        resolve(new Response(Buffer.concat(chunks), { status: res.statusCode ?? 0, headers: h }));
      });
    });
    req.on("error", reject);
    req.end(body);
  });
};

function b64(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) {
    s += String.fromCharCode(b);
  }
  return btoa(s);
}

function unb64(text: string): Uint8Array {
  const s = atob(text);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) {
    out[i] = s.charCodeAt(i);
  }
  return out;
}

function meta(r: { status: number; headers: Headers }): StreamMeta {
  const headers: Record<string, string> = {};
  r.headers.forEach((v, k) => {
    headers[k.toLowerCase()] = v;
  });
  return { status: r.status, headers };
}

function json(value: unknown): Body {
  return { json: JSON.parse(value as string) as unknown };
}

function partsNamed(input: Input, name: string): Part[] {
  const out: Part[] = [];
  for (const p of input.body?.multipart ?? []) {
    if (p.name === name) {
      out.push(p);
    }
  }
  for (const [k, v] of input.body?.form ?? []) {
    if (k === name) {
      out.push({ name: k, text: v });
    }
  }
  return out;
}

function file(p: Part): { data: Uint8Array; fileName?: string; contentType?: string } {
  const f: { data: Uint8Array; fileName?: string; contentType?: string } = {
    data: unb64(p.bytes_base64 ?? ""),
  };
  if (p.file_name !== undefined) {
    f.fileName = p.file_name;
  }
  if (p.content_type !== undefined) {
    f.contentType = p.content_type;
  }
  return f;
}

/** A text part as the JSON value it stands for (`3`, `true`, or the text). */
function textValue(p: Part): unknown {
  if (p.json !== undefined) {
    return p.json;
  }
  const t = p.text ?? "";
  try {
    const v: unknown = JSON.parse(t);
    return typeof v === "number" || typeof v === "boolean" ? v : t;
  } catch {
    return t;
  }
}
"#;

const TAIL: &str = r#"
async function main(): Promise<void> {
  const [path, mock] = process.argv.slice(2);
  if (path === undefined || mock === undefined) {
    throw new Error("usage: run.js <scenarios.json> <mock base url>");
  }
  const file = JSON.parse(readFileSync(path, "utf8")) as { spec: string; scenarios: Scenario[] };
  for (const s of file.scenarios) {
    const id = `${file.spec}/${s.name}`;
    const arm = await fetch(`${mock}/__geirs/arm`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ scenario: id }),
    });
    if (arm.status !== 204) {
      throw new Error(`arming ${id} failed: ${String(arm.status)}`);
    }
    let outcome: Outcome;
    try {
      outcome = await call(mock, s);
    } catch (e) {
      outcome = caught(s.operation, e);
    }
    const report = (await (await fetch(`${mock}/__geirs/report`)).json()) as {
      requests: number;
      mismatches: string[];
    };
    console.log(JSON.stringify({ id, requests: report.requests, mismatches: report.mismatches, outcome }));
  }
}

await main();
"#;

/// The text of `conformance/run.ts` for the client generated with `cx`
/// (its target must use the `fetch` transport). The runner lives at
/// `conformance/run.ts` next to the package's `src/`.
pub fn harness(cx: &EmitCtx) -> String {
    let plans = plans(cx);
    let layout = crate::layout::layout(cx);
    let schemes = scheme_names(cx.ir);
    let mut imp = Imports::new();
    imp.value("createClient", "@src:runtime/http");
    imp.value("ApiError", "@src:runtime/errors");
    imp.value("DecodeError", "@src:runtime/codec");
    imp.value("parseJson", "@src:runtime/codec");
    let streams = geirs_plugin::client::uses_event_stream(cx.ir)
        || geirs_plugin::client::uses_json_lines(cx.ir);
    if streams {
        imp.value("StreamDecodeError", "@src:runtime/stream");
    }
    let stream_error = if streams {
        "  if (e instanceof StreamDecodeError) {\n    return { decode: e.message };\n  }\n"
    } else {
        ""
    };
    let mut calls = String::new();
    let mut errors = String::new();
    for p in &plans {
        for (i, f) in p.functions.iter().enumerate() {
            calls.push_str(&call_arm(cx, p, f, &f.name, &p.response, false, &mut imp));
            if let Some(v) = &p.stream {
                calls.push_str(&call_arm(
                    cx,
                    p,
                    f,
                    &v.names[i],
                    &v.response,
                    true,
                    &mut imp,
                ));
            }
        }
        errors.push_str(&error_arm(cx, p, &mut imp));
    }
    let mut auth = String::new();
    for (id, n) in &schemes {
        auth.push_str(&format!(
            "    if (k === {}) {{\n      auth.{} = v;\n    }}\n",
            quote(id),
            n.key
        ));
    }
    let imports = imp.render("conformance/run.ts", &|id| layout.module_of(id));
    format!(
        "// Conformance runner (generated for tests).\nimport {{ readFileSync }} from \"node:fs\";\nimport {{ request as httpRequest }} from \"node:http\";\n{imports}{HEAD}
async function call(mock: string, s: Scenario): Promise<Outcome> {{
  const input: Input = s.input ?? {{}};
  const params = input.params ?? {{}};
  const auth: Record<string, string> = {{}};
  for (const [k, v] of Object.entries(input.auth ?? {{}})) {{
{auth}  }}
  const client = createClient({{ baseUrl: mock, fetch: injectedFetch, auth: auth as Parameters<typeof createClient>[0][\"auth\"] }});
  void params;
  void client;
  void input.headers;
  const key = `${{s.operation}} ${{input.content_type ?? \"\"}}${{input.stream === true ? \" stream\" : \"\"}}`;
  const options = input.headers === undefined ? undefined : {{ headers: input.headers }};
{calls}  return {{ failure: `no client function for ${{key}}` }};
}}

function caught(operation: string, e: unknown): Outcome {{
  if (e instanceof ApiError) {{
{errors}    return {{ status: e.status, body: e.rawBody.length > 0 ? {{ raw_base64: b64(e.rawBody) }} : null }};
  }}
  if (e instanceof DecodeError) {{
    return {{ decode: e.message }};
  }}
{stream_error}  return {{ failure: e instanceof Error ? `${{e.name}}: ${{e.message}}` : String(e) }};
}}
{TAIL}"
    )
}

fn body_kind_of<'a>(f: &FnPlan<'a>) -> Option<&'a BodyKind> {
    f.content.map(|c| &c.kind)
}

/// The TypeScript expression converting the JSON input `v` (an
/// expression of type `unknown`) into a value of `ty`.
fn from_json(cx: &EmitCtx, ty: &TypeRef, v: &str, imp: &mut Imports) -> String {
    let s = cx
        .codec()
        .decode_json(cx, ty, &format!("JSON.stringify({v})"));
    imp.extend(&s.imports);
    s.code.to_string()
}

/// The JSON text of a value of `ty`.
fn to_json(cx: &EmitCtx, ty: &TypeRef, v: &str, imp: &mut Imports) -> String {
    let s = cx.codec().encode_json(cx, ty, v);
    imp.extend(&s.imports);
    s.code.to_string()
}

fn call_arm(
    cx: &EmitCtx,
    p: &OpPlan,
    f: &FnPlan,
    name: &str,
    response: &ResponsePlan,
    stream_alt: bool,
    imp: &mut Imports,
) -> String {
    let op = p.op;
    imp.value(name, &format!("@src:operations/{}", p.module));
    let tail = if stream_alt { " stream" } else { "" };
    let ct = match f.content {
        Some(c) if p.functions.len() > 1 => c.content_type.clone(),
        _ => String::new(),
    };
    let mut out = String::new();
    // The first function also answers when no content type is given.
    let mut keys = vec![format!("{} {ct}{tail}", op.id)];
    if p.functions.first().is_some_and(|x| x.name == f.name) && !ct.is_empty() {
        keys.push(format!("{} {tail}", op.id));
    }
    let cond = keys
        .iter()
        .map(|k| format!("key === {}", quote(k)))
        .collect::<Vec<_>>()
        .join(" || ");
    out.push_str(&format!("  if ({cond}) {{\n"));
    let mut fields = Vec::new();
    for pp in &p.params {
        let param = pp.param;
        let mut ty = param.ty.clone();
        if param.nullable {
            ty = TypeRef::nullable(ty);
        }
        let value = format!("params[{}]", quote(&param.wire_name));
        let conv = from_json(cx, &ty, &value, imp);
        if param.presence.is_required() {
            fields.push(format!("      {}: {conv},\n", pp.key));
        } else {
            fields.push(format!(
                "      ...({value} === undefined || {value} === null ? {{}} : {{ {}: {conv} }}),\n",
                pp.key
            ));
        }
    }
    if let Some(kind) = body_kind_of(f) {
        let required = p.body_required();
        let body = match kind {
            BodyKind::Json { ty, nullable } => {
                let ty = if *nullable {
                    TypeRef::nullable(ty.clone())
                } else {
                    ty.clone()
                };
                Some((
                    "input.body?.json".to_owned(),
                    from_json(cx, &ty, "input.body?.json", imp),
                ))
            }
            BodyKind::Text => Some((
                "input.body?.text".to_owned(),
                "input.body?.text ?? \"\"".to_owned(),
            )),
            BodyKind::Binary => Some((
                "input.body?.bytes_base64".to_owned(),
                "unb64(input.body?.bytes_base64 ?? \"\")".to_owned(),
            )),
            BodyKind::Multipart { id, parts } | BodyKind::FormUrlEncoded { id, parts } => {
                let mut obj = String::from("{ ");
                for (i, part) in parts.iter().enumerate() {
                    let key = match id {
                        Some(id) => cx
                            .codec()
                            .form_field(cx, id, part, "")
                            .code
                            .to_string()
                            .trim_start_matches('.')
                            .to_owned(),
                        None => f
                            .inline_body
                            .as_ref()
                            .and_then(|(_, k)| k.get(i))
                            .map_or_else(|| crate::naming::camel(&part.name), |k| k.key.clone()),
                    };
                    obj.push_str(&form_value(cx, part, &key, imp));
                }
                obj.push('}');
                Some((
                    "(input.body?.multipart ?? input.body?.form)".to_owned(),
                    obj,
                ))
            }
        };
        if let Some((present, value)) = body {
            if required {
                fields.push(format!("      body: {value},\n"));
            } else {
                fields.push(format!(
                    "      ...({present} === undefined ? {{}} : {{ body: {value} }}),\n"
                ));
            }
        }
    }
    let call = if f.args_type.is_some() {
        out.push_str("    const args = {\n");
        for fl in &fields {
            out.push_str(fl);
        }
        out.push_str("    };\n");
        format!("{name}(client, args, options)")
    } else {
        format!("{name}(client, options)")
    };
    out.push_str(&format!("    const r = await {call};\n"));
    out.push_str(&result(cx, response, imp));
    out.push_str("  }\n");
    out
}

/// Spread entries of one form field of the input body.
fn form_value(cx: &EmitCtx, part: &FormPart, key: &str, imp: &mut Imports) -> String {
    let name = quote(&part.wire_name);
    let array = matches!(part.ty, TypeRef::Array { .. });
    let item = geirs_plugin::client::part_item(part);
    let file = matches!(item, TypeRef::Primitive(Primitive::Binary));
    let one = if file {
        "file(x)".to_owned()
    } else {
        from_json(cx, item, "textValue(x)", imp)
    };
    let all = format!("partsNamed(input, {name}).map((x) => {one})");
    if array {
        if part.presence.is_required() {
            format!("{key}: {all}, ")
        } else {
            format!("...(partsNamed(input, {name}).length === 0 ? {{}} : {{ {key}: {all} }}), ")
        }
    } else if part.presence.is_required() {
        format!("{key}: {all}[0]!, ")
    } else {
        format!("...(partsNamed(input, {name}).length === 0 ? {{}} : {{ {key}: {all}[0]! }}), ")
    }
}

fn body_of(cx: &EmitCtx, payload: &Payload, v: &str, imp: &mut Imports) -> String {
    match payload {
        Payload::None => "null".to_owned(),
        Payload::Text => format!("{{ text: {v} as string }}"),
        Payload::Bytes | Payload::Stream(_) => {
            format!("{{ bytes_base64: b64({v} as Uint8Array) }}")
        }
        Payload::Json { ty, nullable } => {
            let ty = if *nullable {
                TypeRef::nullable((*ty).clone())
            } else {
                (*ty).clone()
            };
            let t = cx.type_expr(&ty);
            imp.extend(&t.imports);
            let typed = format!("({v} as {})", t.code);
            format!("json({})", to_json(cx, &ty, &typed, imp))
        }
    }
}

/// The loop collecting a stream into the report format.
fn collect_stream(cx: &EmitCtx, stream: &StreamPayload, imp: &mut Imports) -> String {
    let item = |value: &str, imp: &mut Imports| match stream.item_type() {
        None => format!("{{ text: {value} }}"),
        Some(ty) => format!("json({})", to_json(cx, &ty, value, imp)),
    };
    match stream.kind {
        StreamKind::Lines => {
            let enc = stream.item_type().map_or_else(
                || "null".to_owned(),
                |ty| format!("JSON.parse({}) as unknown", to_json(cx, &ty, "item", imp)),
            );
            format!(
                "    const lines: unknown[] = [];\n    try {{\n      for await (const item of r) {{\n        lines.push({enc});\n      }}\n    }} catch (e) {{\n      if (e instanceof StreamDecodeError) {{\n        throw e;\n      }}\n      return {{ error: {{ kind: \"transport\" }} }};\n    }}\n    return {{ ok: {{ lines, ...meta(r) }} }};\n"
            )
        }
        StreamKind::Sse => {
            let enc = item("e.data", imp);
            let ids = "...(r.lastEventId === undefined ? {} : { last_event_id: r.lastEventId }),\n        ...(r.retry === undefined ? {} : { retry: r.retry }),";
            format!(
                "    const events: unknown[] = [];\n    try {{\n      for await (const e of r) {{\n        events.push({{\n          event: e.event,\n          data: {enc},\n          ...(e.id === undefined ? {{}} : {{ id: e.id }}),\n          ...(e.retry === undefined ? {{}} : {{ retry: e.retry }}),\n        }});\n      }}\n    }} catch (e) {{\n      if (e instanceof StreamDecodeError) {{\n        throw e;\n      }}\n      return {{\n        error: {{ kind: \"transport\" }},\n        {ids}\n      }};\n    }}\n    return {{\n      ok: {{\n        events,\n        ...meta(r),\n        {ids}\n      }},\n    }};\n"
            )
        }
    }
}

fn result(cx: &EmitCtx, r: &ResponsePlan, imp: &mut Imports) -> String {
    if let Some(stream) = &r.stream {
        return collect_stream(cx, stream, imp);
    }
    if r.result_type.is_some() {
        let mut out = String::new();
        for s in &r.success {
            let cond = match s.status {
                StatusCode::Code { code } => format!("r.status === {code}"),
                _ => "true".to_owned(),
            };
            out.push_str(&format!(
                "    if ({cond}) {{\n      return {{ ok: {} }};\n    }}\n",
                body_of(cx, &s.payload, "r.body", imp)
            ));
        }
        out.push_str("    return { failure: \"no documented status\" };\n");
        return out;
    }
    match r.success.first().map(|s| &s.payload) {
        None | Some(Payload::None) => "    void r;\n    return { ok: null };\n".to_owned(),
        Some(payload) => format!("    return {{ ok: {} }};\n", body_of(cx, payload, "r", imp)),
    }
}

/// How the runner reports an `ApiError` of this operation.
fn error_arm(cx: &EmitCtx, p: &OpPlan, imp: &mut Imports) -> String {
    let mut out = String::new();
    for e in &p.response.errors {
        let cond = match e.status {
            StatusCode::Code { code } => format!("e.status === {code}"),
            StatusCode::Range { first_digit: class } => {
                format!("Math.floor(e.status / 100) === {class}")
            }
            StatusCode::Default => "true".to_owned(),
        };
        let body = match &e.payload {
            Payload::None | Payload::Bytes | Payload::Stream(_) => continue,
            other => body_of(cx, other, "e.body", imp),
        };
        out.push_str(&format!(
            "    if (operation === {} && ({cond}) && e.body !== undefined) {{\n      return {{ status: e.status, body: {body} }};\n    }}\n",
            quote(p.op.id.as_str())
        ));
    }
    out
}
