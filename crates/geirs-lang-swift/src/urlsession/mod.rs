//! The `urlsession` transport backend (`transport = "urlsession"`): a client
//! on `URLSession` (Foundation only, `FoundationNetworking` on Linux),
//! written to `Sources/<Module>/Client.swift` in the models' module.
//!
//! # Generated API
//!
//! ```text
//! let client = Client(
//!     baseURL: URL(string: "https://api.example.com")!,
//!     session: .shared,                                  // any URLSession
//!     defaultHeaders: ["User-Agent": "app/1.0"],
//!     timeout: .seconds(10),
//!     credentials: Credentials(bearerToken: token)       // one field per kind of scheme in use
//! )
//! let page = try await client.listThings(limit: 10)
//! let other = try await client.listThings(
//!     limit: 10,
//!     options: RequestOptions(headers: ["Authorization": "Bearer other"], timeout: .disabled))
//! do { ... } catch let error as APIError { error.statusCode; error.parsed }
//! ```
//!
//! | Part | Generated |
//! |---|---|
//! | operation | `public func <operation>(<params>, body: <T>, options: RequestOptions = RequestOptions()) async throws -> <R>` |
//! | per-call settings | `options: RequestOptions(headers:, timeout:)`: `headers` replace the header of that name (case-insensitive) the client's defaults, the operation or its credentials would send (`Authorization`, `Cookie`, `Content-Type` included); `timeout` replaces the client's for the call (`.disabled` turns it off; it is `URLRequest.timeoutInterval`). Canceling the `Task` cancels the request |
//! | params | arguments in IR order, optional ones `T? = nil` (`nil` sends nothing); a required nullable parameter is `T?` without a default |
//! | JSON body | `body: T` (`T? = nil` when optional) through `CodecContract::encode_json` |
//! | text / bytes body | `String` / `Data` |
//! | multipart / form body | the form model (`form: UploadForm`), or `<Method>Body` with one property per part for an inline schema; files are `FileUpload` |
//! | several request contents | one method per content: `login`, `loginJSON`, ... |
//! | success | one 2xx: the typed value (JSON), `String` (text), `Data` (anything else), `Void` without content; several 2xx or declared headers: `<Operation>Response { statusCode, headers, body: <Operation>ResponseBody }` (an enum with one case per documented status) |
//! | streaming success | `text/event-stream`: `EventStream<T>`, an `AsyncSequence` of `SseEvent<T>` (`event`, `data: T`, `id: String?`, `retry: Int?` in ms; `T` is `String` for text data, the model for JSON, the union of events for named events) that also has `statusCode`, `headers`, `lastEventID` and `retry`; JSON lines: `JsonLines<T>`, an `AsyncSequence` of `T` with `statusCode` and `headers`. The method sends `Accept` and returns once the status is known (a status error is thrown before); the stream is iterated once, an item that does not decode throws `DecodeError`, a read failure the `URLError`; canceling the `Task` or dropping the stream cancels the request. The body arrives through a `URLSessionDataDelegate`: the task's on Apple platforms, a session made from the client session's configuration on Linux. The decoders are written only for specs that stream |
//! | error status | `APIError { statusCode, headers, body, parsed }` for a documented non-2xx status (`parsed`: the body decoded as documented, else `nil`); `UnexpectedStatusError { statusCode, headers, body }` for any other status |
//! | 2xx body that does not decode | `DecodeError { statusCode, headers, body, underlying }` |
//! | anything else | thrown as it is (`URLError`, `EncodingError`, ...) |
//!
//! Authentication follows the operation's security requirements: the first
//! alternative whose schemes all have credentials is applied; an anonymous
//! alternative (`{}`) is the fallback; with none left the call fails with
//! `MissingCredentialsError` before anything is sent. Mutual TLS is
//! configured on the `URLSession` (its configuration and delegate).
//!
//! The transport has no options of its own.

mod codegen;
pub mod plan;

use geirs_core::Feature;
use geirs_plugin::{EmitCtx, ModelCap, Output, Result, Template, TransportBackend};

/// The `urlsession` transport.
#[derive(Debug, Clone, Copy, Default)]
pub struct UrlsessionBackend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "urlsession/client.swift.jinja",
        source: include_str!("../../templates/urlsession/client.swift.jinja"),
    },
    Template {
        name: "urlsession/transport_runtime.swift.jinja",
        source: include_str!("../../templates/urlsession/transport_runtime.swift.jinja"),
    },
    Template {
        name: "urlsession/operation.swift.jinja",
        source: include_str!("../../templates/urlsession/operation.swift.jinja"),
    },
    Template {
        name: "urlsession/block.swift.jinja",
        source: include_str!("../../templates/urlsession/block.swift.jinja"),
    },
];

/// Every operation feature: bodies, responses, parameter locations and
/// styles, all security schemes.
static SUPPORTS: &[Feature] = &[
    Feature::JsonRequestBody,
    Feature::MultipartRequestBody,
    Feature::UrlEncodedRequestBody,
    Feature::BinaryRequestBody,
    Feature::TextRequestBody,
    Feature::JsonResponse,
    Feature::BinaryResponse,
    Feature::TextResponse,
    Feature::EventStreamResponse,
    Feature::JsonLinesResponse,
    Feature::ResponseHeaders,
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
    Feature::MutualTls,
    Feature::OptionalAuth,
];

impl TransportBackend for UrlsessionBackend {
    fn id(&self) -> &'static str {
        "urlsession"
    }

    fn description(&self) -> &'static str {
        "URLSession client (Client.swift) using only Foundation: async/await, Sendable, typed errors, per-call options and per-operation auth"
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
