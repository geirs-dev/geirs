# Conformance scenarios

A **scenario** is a language-neutral test of a generated client. It calls one
operation with given inputs and checks the exact HTTP request the client sends.
It then feeds the client a canned response and checks what the call returns.
The same corpus runs against every transport (the code that sends requests)
through `geirs-mock`, the mock HTTP server of this repository.

| What | Where |
|---|---|
| The corpus | `conformance/scenarios/<spec>.yaml` (one file per fixture spec with operations, plus `acme.yaml`) |
| The format (source of truth) | `crates/geirs-testkit/src/scenario.rs` |
| Corpus checks | `crates/geirs-testkit/tests/scenarios.rs` (valid against the IR; every fixture operation covered; every Acme operation shape covered) |
| The mock server | `crates/geirs-mock` (binary `geirs-mock`) |
| Mock tests | `crates/geirs-mock/tests/mock.rs` (hand-written HTTP client; every scenario accepts its own request) |

## 1. Format

```yaml
spec: params-styles              # fixtures/specs/<spec>/openapi.* ; the file is named <spec>.yaml
scenarios:
  - name: every_style            # unique in the file; the id is "<spec>/<name>"
    description: optional text
    operation: get_item          # the operationId
    input:                       # how to call the client
      params: {id: 7, tags: [a, "b c"], X-Request-Id: "…"}   # by WIRE name, JSON values
      body: {json: {name: box}}  # see "Bodies"
      content_type: application/json   # pick one of several declared request contents
      auth: {bearer: jwt1}       # security scheme id → credential
    request:                     # what the client must send
      method: GET
      path: /items/7.json
      query: [[tags, a], [tags, b c]]
      headers: {X-Request-Id: "…"}
      cookies: {session: s1}
      body: {json: {name: box}}  # absent: no body
    response:                    # what the mock answers
      status: 200
      headers: {X-Rate-Limit: "10"}
      body: {json: {id: 1}}      # absent: empty body
      chunk_size: 3              # optional: serve the body in 3-byte pieces
    expect:                      # what the client call returns
      ok: {json: {id: 1}}        # or `ok: null`, or `error: {...}`
```

### Bodies

Exactly one key:

| Key | Value | Compared |
|---|---|---|
| `json` | any JSON | semantically: key order ignored, numbers by value (`1` = `1.0`) |
| `text` | string | exactly |
| `bytes_base64` | standard base64 | exactly (decoded) |
| `form` | `[[key, value], …]` | as query pairs (below) |
| `multipart` | `[{name, text | json | bytes_base64, file_name?, content_type?}, …]` | parts grouped by name, order kept within a name; `file_name` and `content_type` checked only when given |
| `events` | `[{event, data: {json | text}, id?, retry?}, …]` | **only under `expect.ok`**, for a `text/event-stream` response: the collected stream, in order; every field compared (a missing `id` or `retry` means none), `data` as a body |
| `lines` | `[<json>, …]` | **only under `expect.ok`**, for a JSON-lines response: the collected items, in order, each semantically |

### Inputs

- `params` are keyed by **wire name** (`X-Request-Id`, `self`), whatever the
  client calls them. Values are JSON. The runner converts them to the
  client's types: an enum by wire value, a date-time from RFC 3339, a uuid
  from text, a deepObject struct from an object. The runner does not pass
  absent optional parameters.
- `body` is the value to send. For JSON, the runner decodes it into the
  operation's body model. The client then drops read-only fields on the way
  out, and `request.body` checks the result. For multipart, each part becomes
  the form model's field (`bytes_base64` becomes the file type, with
  `file_name`).
- `auth` is keyed by **security scheme id**:
  - Bearer and OAuth2/OpenID Connect take a token. The client sends it as
    `Authorization: Bearer <token>`.
  - API keys take the key. The client sends it in the header, query or cookie
    that the scheme names.
  - HTTP basic takes `user:password`.
  - When `auth` is absent, the runner builds the client without credentials.

### Requests

- `path` is relative to the base URL the runner gives the client (the mock's
  root). It does **not** include a `servers` path prefix. The mock compares it
  segment by segment after percent-decoding (`/attachments/a%201%2F2` becomes
  `a 1/2`).
- `query` lists **every** pair, decoded. Pairs with different keys may come
  in any order. Pairs with the same key keep the listed order. Extra pairs
  are mismatches. The corpus pins down these encodings:
  - A form-exploded array repeats the key.
  - `pipeDelimited` joins values with `|`.
  - `deepObject` is `name[key]=value`.
  - An exploded `form` object sends one pair per property, **without** the
    parameter name (`flat: {m: 3, n: z}` becomes `m=3&n=z`).
  - A non-exploded `form` object is `name=k,v,k,v`.
  - Booleans are `true` or `false`.
  - Date-times use RFC 3339.
- The corpus check accepts a `query` key in three cases:
  - The key is a query parameter's wire name (or `name[…]`).
  - The scenario gives `auth`.
  - The key is a property of an exploded `form` object parameter that the
    scenario gives in `input.params`. For a struct, the key is a property
    wire name. For a map, or a struct with `additionalProperties`, any key
    is valid.
- `headers` and `cookies` list only what must be present. Header names are
  case-insensitive. The mock ignores other headers and cookies.

### Expectations

- `ok: <body>` means success. For a JSON response, the runner re-encodes the
  returned value with the model codec and compares it semantically, so
  read-only and unknown fields follow the model's rules. Text and bytes are
  compared exactly. `ok: null` means no value (`204`, or a 2xx without
  content).
- `error: {kind: status, status: N, body?}` means the call failed because of
  a status the operation does not treat as success: a non-2xx status, or a
  2xx the operation does not document beside a `default`. `body` is the
  decoded error body when the status declares a JSON body, and the raw body
  otherwise (an undocumented 2xx included).
- `error: {kind: decode}` means a 2xx response whose body does not decode as
  declared. For a stream, it means some item or event failed to decode. The
  call reports the error, and the items before it are not part of the result.

Each transport chooses how a client exposes errors, for example a typed error
enum or an exception class. The runner maps the error to `kind`, `status` and
`body`.

### Coverage rules

`crates/geirs-testkit/tests/scenarios.rs` enforces three rules:

- Every operation of every fixture spec has at least one scenario.
- Scenarios exercise every **Acme operation shape**. Acme is the synthetic
  acceptance spec in `fixtures/specs/acme/`. The test derives a list of shape features
  from the IR for each Acme operation:
  - `method:<m>`
  - `param:<location>:<style>:<type>`, where the type is a primitive with its
    format, `enum`, `struct`, `map` or `array<…>`
  - `body:<kind>`
  - `response:<2xx|error>:<json|text|bytes|empty>` for each documented status
  - `response:several_2xx`
  - `auth:<scheme>` or `auth:anonymous`
  - `response:undeclared`

  A scenario exercises the features of the parameters it passes, its body,
  the response its status selects and the auth it gives. When you change the
  Acme spec and it gains a new kind of operation, the test fails until
  `acme.yaml` has a scenario for it.
- One representative Acme operation (`confirm_delivery`) has a scenario for
  every documented status.

### Streaming responses

The mock serves a streaming response as **wire text**. Set `body: {text: …}`,
and put the streaming `Content-Type` (`text/event-stream`,
`application/x-ndjson`, …) in `response.headers`. `chunk_size` is optional. It
is at least 1, and you can set it on any response. With `chunk_size`, the mock
writes the body in pieces of that many bytes. It flushes each piece and pauses
after it. A client then sees lines, CRLF pairs and multi-byte UTF-8 characters
split across reads.

A streaming call sends `Accept: <the streaming content type>`. Scenarios pin
it with `request.headers`.

The result of a stream call is the **collected stream**. The runner reads the
stream to the end and reports:

- SSE (server-sent events):
  `{"events": [{"event", "data": {"json": …} | {"text": …}, "id"?, "retry"?}]}`,
  with one entry per `SseEvent<T>`.
  - For JSON, `data` is re-encoded with the model codec.
  - For a by-event stream, `data` is the union value, that is
    `{"event": name, "data": …}`.
  - An event that the spec does not name is the union's `Unknown` variant.
    It re-encodes the object the runtime built, with the raw data string.
- JSON lines: `{"lines": [item, …]}`, with each item re-encoded.
- A decode error on any item: `{"error": {"kind": "decode"}}`, as for any other
  decode failure. A non-2xx status is a `status` error before any item. The
  client never returns the stream in that case.
- A broken connection while reading (`response.abort: true`):
  `{"error": {"kind": "transport"}}`. Like a decode error, it reports none of
  the items before it.

A stream result also reports the stream handle's metadata next to the items:
`{"events"|"lines": […], "status": 200, "headers": {"<lowercased name>":
"<value>"}, "last_event_id"?: "7", "retry"?: 3000}`.

- `last_event_id` and `retry` apply to SSE only. They are absent when the
  stream sets none.
- A `transport` error carries them at the top level too:
  `{"error": {"kind": "transport"}, "last_event_id"?, "retry"?}`.
- The runner always compares `status` with `response.status`.
- `geirs_testkit::scenario::check_stream_meta(outcome, scenario)` compares the
  rest with the scenario's `stream` field (`headers`, `last_event_id`,
  `retry`). It checks each one only when the scenario sets it.
- `last_event_id` is the WHATWG *last event ID buffer*. It holds the value
  after the last block that a blank line ended, even when that block had no
  `data` and so produced no event. An incomplete trailing block does not count.
- `retry` is the latest valid `retry:` line.
- The client never reconnects.

Scenario fields for streams:

- `input.stream: true` calls the **stream alternative** `<operation> stream`
  (`I-STREAM-ALTERNATIVE`, `docs/ir.md` §11) of an operation whose response
  offers JSON and a stream. Without it, the operation returns the JSON. The
  expectation of a stream call is `events`, `lines` or an error. The client
  must not set a `stream: true` field in the body. The scenario's `input.body`
  sets it, and `request.body` shows that the client sent it.
- `input.headers` are request headers that the runner passes through the
  client's per-request header option. Pin each one in `request.headers` too
  (`sse_resume_header` resumes with `Last-Event-ID`).
- `response.abort: true` serves the body (in `chunk_size` pieces) and then
  breaks the connection without the final chunk. The expectation must be
  `error: {kind: transport}`, and the two always go together.
- `stream: {headers, last_event_id, retry}` works as described above. Use it
  only with an `events` or `lines` expectation, or a `transport` error. Use
  `last_event_id` and `retry` only for SSE.

`geirs_testkit::scenario::stream_body_equal(got, want)` compares a runner's
result with an `events` or `lines` expectation. The scenarios cover:

- dispatch rules: comments, multi-line `data`, CRLF, a block without `data`
  (not dispatched), a bare `data:` line (dispatches empty data), unknown
  fields
- `id` persistence and `retry` per block
- named events: JSON, text, no data, unknown and `message`
- JSON in several `data` lines
- an incomplete last event, which the client drops
- NDJSON with blank lines, CRLF and no final newline
- JSON text sequences (`\x1E`)
- 3-byte and 1-byte pieces
- empty streams
- a status error before the stream
- bad items
- the `Accept` header
- response status and headers on the stream
- the last event ID after a block without data, and the latest `retry`
- dropped connections, for SSE and JSON lines
- resuming with a request header
- the JSON-or-stream alternative (`stream_or_json_*`, `complete_*`)

#### Opting in per transport

A transport opts in to streaming. Specs that use streaming (`streaming`,
`streaming-3.0`, and any fixture whose IR has `event_stream_response` or
`json_lines_response`) stay out of a language's runs until its transport
opts in. Every transport except Swift's `urlsession` opts in today.

- `geirs_testkit::generate::usable_fixtures()` returns the fixtures **without**
  streaming (`usable_fixtures_with(Streaming::Skip)`).
  `geirs_testkit::scenario::load_runnable(dir, Streaming::Skip)` drops the
  scenario files of streaming specs. A transport that rejects those specs with
  `E-CAPABILITY-MISSING` never has to build them.
- A transport that lists the two features in `supports()` switches **both**
  calls to `Streaming::Include` in its conformance, compile and generate
  tests. Its runner then collects streams as described above and runs the
  whole corpus. `corpus_total` then counts the streaming scenarios.
- `load_runnable` also drops the scenarios that need the stream handle.
  `Scenario::needs_stream_extras` identifies them: `input.stream`,
  `input.headers`, `stream`, `response.abort` and a `transport` error. A
  runner that implements the stream alternative, request headers, the
  metadata above and transport errors opts in with
  `load_runnable_with(dir, Streaming::Include, StreamExtras::Include)`.
  Until then, it runs the rest of the corpus. `complete_json` and
  `stream_or_json_json` call the JSON method, which every transport generates.
- `geirs-mock` and the corpus checks (`tests/scenarios.rs`) always load all
  files.

## 2. The mock

```bash
cargo run -p geirs-mock -- --exit-on-stdin-close     # --scenarios DIR, --host, --port
# geirs-mock listening on http://127.0.0.1:41234
```

The first stdout line carries the address. The mock has these endpoints:

| Request | Effect |
|---|---|
| `POST /__geirs/arm` `{"scenario": "<spec>/<name>"}` | arms a scenario and resets the report; answers `204`, or `404` for an unknown id |
| any other request | compared with the armed scenario's `request`; answered with its `response`, also on a mismatch |
| `GET /__geirs/report` | `{"scenario": id, "requests": n, "mismatches": ["…"]}` |
| `GET /__geirs/scenarios` | every loaded id |

The mock writes a response with `chunk_size` in pieces of that size. It writes
a response with `abort` the same way (one piece when there is no `chunk_size`)
and then fails, so the connection drops without the final chunk.

A request with nothing armed gets a `500` and a mismatch. A second request
for one arming is also a mismatch. With `--exit-on-stdin-close`, the mock
exits when its stdin closes, so it stops when the runner stops.

## 3. Writing a runner (per language)

A runner is a program generated by the language crate's
`src/conformance.rs`. The crate's toolchain session
(`crates/geirs-lang-<x>/tests/toolchain.rs`, `geirs_testkit::session`)
builds it and runs it:

1. The session generates the client of each spec in the corpus, once, and
   hands the scenario file to the adapter, which writes and builds the
   runners. It runs only when the language is opted in
   (`GEIRS_TOOLCHAIN_TESTS[_<LANG>]`), and skips or fails on a missing tool
   as `GEIRS_REQUIRE_TOOLCHAINS` says.
2. The session starts `geirs-mock --exit-on-stdin-close` and passes its
   address to the adapter, which starts each runner with it.
3. For each scenario:
   - Arm it.
   - Build a client with the mock's address as base URL and the scenario's
     `auth`.
   - Call `operation` with `input`.
   - Record the result: the value re-encoded as JSON, or the error's kind,
     status and body.
   - Fetch the report.
4. Pass the scenario when `requests == 1`, `mismatches` is empty and the
   result equals `expect`. Compare JSON semantically with
   `geirs_testkit::roundtrip::json_equal`.
5. Print one line per failure (`FAIL <id>: …`), then a last line
   `<label>: N passed, M failed`, and exit non-zero when a scenario failed.
   The adapter returns the passed count, and the session checks it against
   the corpus.

Write the client call itself in the target language. Generate a small program
that reads the scenario inputs as JSON and calls the matching client method.
The Rust round-trip runner in `geirs_lang_rust::roundtrip` shows the pattern:
it generates one dispatch arm per item from the IR. To map `input.params` wire
names to method parameters, use the IR (`Param.wire_name` to
`Naming::param_name`).

## 4. Adding scenarios

- Give every operation of every fixture spec at least one scenario. The
  corpus test fails otherwise. A new fixture with operations needs a new
  `<spec>.yaml`.
- Use one shape per scenario, and say what it shows in `description`.
- Keep payloads minimal but valid for the declared types. Avoid raw bytes
  inside JSON, because no portable encoding exists (`W-BYTES-IN-JSON`).
- Run `cargo test -p geirs-testkit --test scenarios` and
  `cargo test -p geirs-mock`. The second command encodes each scenario's
  request canonically and checks that the mock accepts it.

The scenario format is a **contract**. You can add scenarios freely. To change
the shape of the format, open a contract change request: a GitHub issue titled
`Contract change: …`.
