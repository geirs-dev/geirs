//! The `fetch` transport (`transport = "fetch"`): standard `fetch`, no
//! dependency, browsers and Node >= 18. Lazy by construction: one module
//! per operation, a plain client object, an opt-in aggregate.
//!
//! # Generated API
//!
//! ```ts
//! import { createClient } from "acme-client";
//! import { createPage } from "acme-client/operations/createPage";
//!
//! const client = createClient({ baseUrl: "https://api.acme.example", credentials: "include" });
//! const page = await createPage(client, { documentId, body: { title: "Notes" } }, { timeout: 5000 });
//! ```
//!
//! | Part | Generated |
//! |---|---|
//! | operation | `src/operations/<name>.ts`: `async function <name>(client, args, options?)`; no inputs: `(client, options?)`; no required input: `args = {}` |
//! | inputs | `<Op>Args`: parameters by `camelCase` name (optional ones `?: T \| undefined`, nullable ones `\| null`, both treated as absent), `body` |
//! | several request contents | one function per content in the same module: `login`, `loginJson` |
//! | JSON body | through `CodecContract::encode_json` (the declared content type) |
//! | text / bytes body | `string` / `Uint8Array \| Blob` |
//! | multipart / urlencoded | the form model (or `<Op>Body` for an inline schema); files are `FileUpload` (`Blob`, bytes, or `{ data, fileName, contentType }`) |
//! | success | the decoded value (`void`, `string`, `Uint8Array` for no, text, other content); several 2xx or declared headers: `<Op>Result`, `{ status, headers, body }` variants |
//! | streaming success (`text/event-stream`, newline-delimited JSON) | `EventStream<T>` / `JsonLines<T>`: `AsyncIterable`s of `SseEvent<T>` / `T` with `close()`, `status` and `headers` (and for SSE `lastEventId`, `retry`); a JSON operation that also offers a stream gets `<op>Stream`; `src/runtime/stream.ts` only when used; `Accept` sent; a status error is thrown before the stream, a bad item throws `StreamDecodeError` from the iteration |
//! | error status (documented or not, undocumented 2xx included) | throws `ApiError` (`status`, `headers`, `rawBody`, `body` decoded per the documented response) |
//! | 2xx body that does not decode | throws `DecodeError` |
//! | missing credentials | throws `RequestError` before sending |
//! | per call | `RequestOptions`: `headers` (replace by name, case-insensitive, credentials included), `timeout` (`null`: off), `signal` |
//! | client | `createClient({ baseUrl, headers, timeout, fetch, credentials, auth })`: a frozen plain object |
//! | aggregate | `src/client.ts`: `createApiClient(config)` binds every operation (imports them all) |
//!
//! Mutual TLS is not supported: a spec whose kept operations use a
//! `mutualTLS` scheme is rejected (`E-CAPABILITY-MISSING`); a scheme that is
//! only declared is ignored (the IR raises no feature for it).

mod codegen;
pub mod plan;

pub use codegen::{SchemeNames, plans, scheme_names};

use geirs_core::Feature;
use geirs_plugin::{EmitCtx, ModelCap, Output, Result, Template, TransportBackend};

/// The `fetch` transport.
#[derive(Debug, Clone, Copy, Default)]
pub struct FetchBackend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "fetch/operation.ts.jinja",
        source: include_str!("../../templates/fetch/operation.ts.jinja"),
    },
    Template {
        name: "fetch/index.ts.jinja",
        source: include_str!("../../templates/fetch/index.ts.jinja"),
    },
    Template {
        name: "fetch/security.ts.jinja",
        source: include_str!("../../templates/fetch/security.ts.jinja"),
    },
    Template {
        name: "fetch/client.ts.jinja",
        source: include_str!("../../templates/fetch/client.ts.jinja"),
    },
    Template {
        name: "fetch/runtime/http.ts.jinja",
        source: include_str!("../../templates/fetch/runtime/http.ts.jinja"),
    },
    Template {
        name: "fetch/runtime/errors.ts.jinja",
        source: include_str!("../../templates/fetch/runtime/errors.ts.jinja"),
    },
    Template {
        name: "fetch/runtime/stream.ts.jinja",
        source: include_str!("../../templates/fetch/runtime/stream.ts.jinja"),
    },
    Template {
        name: "fetch/runtime/auth.ts.jinja",
        source: include_str!("../../templates/fetch/runtime/auth.ts.jinja"),
    },
    Template {
        name: "fetch/runtime/params.ts.jinja",
        source: include_str!("../../templates/fetch/runtime/params.ts.jinja"),
    },
    Template {
        name: "fetch/runtime/form.ts.jinja",
        source: include_str!("../../templates/fetch/runtime/form.ts.jinja"),
    },
];

/// Every operation feature (mutual TLS as "configured outside the client").
static SUPPORTS: &[Feature] = &[
    Feature::JsonRequestBody,
    Feature::MultipartRequestBody,
    Feature::UrlEncodedRequestBody,
    Feature::BinaryRequestBody,
    Feature::TextRequestBody,
    Feature::JsonResponse,
    Feature::BinaryResponse,
    Feature::TextResponse,
    Feature::ResponseHeaders,
    Feature::EventStreamResponse,
    Feature::JsonLinesResponse,
    Feature::PathParams,
    Feature::QueryParams,
    Feature::HeaderParams,
    Feature::CookieParams,
    Feature::DeepObjectParams,
    Feature::ArrayParams,
    Feature::ObjectParams,
    Feature::UncommonParamStyles,
    Feature::ApiKeyHeader,
    Feature::ApiKeyQuery,
    Feature::ApiKeyCookie,
    Feature::HttpBearer,
    Feature::HttpBasic,
    Feature::OAuth2,
    Feature::OpenIdConnect,
    Feature::OptionalAuth,
];

impl TransportBackend for FetchBackend {
    fn id(&self) -> &'static str {
        "fetch"
    }

    fn description(&self) -> &'static str {
        "Standard fetch (browsers, Node >= 18) with no dependency: one module per operation, typed errors, per-call options and an opt-in aggregate client"
    }

    fn requires(&self) -> &'static [ModelCap] {
        &[
            ModelCap::JsonCodec,
            ModelCap::TextCodec,
            ModelCap::FormModels,
        ]
    }

    fn supports(&self) -> &'static [Feature] {
        SUPPORTS
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_client(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        codegen::emit(cx, out)
    }
}
