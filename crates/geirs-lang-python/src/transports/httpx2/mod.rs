//! The `httpx2` transport backend (`transport = "httpx2"`): a blocking
//! `Client` and an `AsyncClient` on top of `httpx2` (the Pydantic team's
//! continuation of httpx), written to `src/<package>/client.py`.
//!
//! # Generated API
//!
//! ```text
//! with Client("https://api.example.com", bearer="token", timeout=10) as client:
//!     page = client.list_things(page=2)               # -> models.ThingPage
//! async with AsyncClient("https://api.example.com", bearer="token") as client:
//!     page = await client.list_things(page=2)
//! ```
//!
//! | Part | Generated |
//! |---|---|
//! | constructor | `Client(base_url, *, http_client=None, headers=None, timeout=None, **credentials)`; `http_client` is an injected `httpx2.Client` / `httpx2.AsyncClient` (not closed by the client); one credential keyword per security scheme in use (`Credentials`, a `TypedDict`) |
//! | operation | one method per operation (`snake_case`), the same in both classes; `async def` in `AsyncClient` |
//! | required inputs | positional-or-keyword (keyword-only for `bool`, ruff `FBT001`) |
//! | optional inputs | keyword-only, `None` default |
//! | per-call settings | every method takes a keyword-only `request_options: RequestOptions | None = None`: `headers` (replace the client's, the operation's and the credentials' headers of the same name, case-insensitive) and `timeout` (replaces the client's; `None` turns it off for the call). The client's own `headers` and `timeout` are constructor keywords |
//! | more than five inputs | the optional ones in `**params: Unpack[<Method>Params]`; when the required ones alone are more than five, all of them in `**args: Unpack[<Method>Args]` (ruff `PLR0913`; callers pass the same keywords) |
//! | JSON body | `body: T` through `CodecContract::encode_json` (and `validate` with `validation = "on"`) |
//! | text / bytes body | `body: str` / `body: bytes` |
//! | multipart / urlencoded body | the form model (`form: UploadForm`), or one argument per part for an inline schema; inline file parts are `FilePart` (`bytes`, a binary file, or `(file name, content, content type)`) |
//! | several request contents | one method per content: `login`, `login_json`, ... |
//! | success | the decoded body; no content: `None`; text: `str`; other: `bytes`; several 2xx: the union of their bodies; declared success headers: `ApiResponse[T]` (status, headers, body) |
//! | documented error status | raises `ApiError` (`status`, `headers`, `content`, `parsed`: the decoded body) |
//! | other status | raises `UnexpectedStatusError` (a subclass of `ApiError`, `parsed` is `None`) |
//! | streaming success | `text/event-stream`: `EventStream[T]` / `AsyncEventStream[T]` of `SseEvent[T]` (`event`, `data`, `id`, `retry`); newline-delimited JSON: `JsonLines[T]` / `AsyncJsonLines[T]` of `T`. Iterate (`for` / `async for`); `with` / `async with` or `close()` / `aclose()` stops early. An error status raises before the stream is returned; an item that does not decode raises `StreamDecodeError` from the iteration. Response headers are ignored |
//! | undecodable body | raises `DecodeError` (cause chained) |
//! | transport failure | `httpx2.HTTPError` subclasses, raised as they come |
//! | no usable credentials | raises `MissingCredentialsError` before sending |
//!
//! Authentication follows the operation's security requirements: the first
//! alternative whose schemes all have credentials is applied (all schemes of
//! one alternative together); an alternative that allows anonymous access is
//! the fallback. OAuth2 and OpenID Connect take a ready access token, sent as
//! a bearer token; HTTP basic takes `(user, password)`; mutual TLS is
//! configured on the injected HTTP client.
//!
//! Options: `sync = true` (`Client`), `async = true` (`AsyncClient`); at
//! least one must be on. httpx2 needs Python 3.11, which becomes the default
//! `python` of the target.

use geirs_core::Feature;
use geirs_plugin::{EmitCtx, ModelCap, Output, PluginError, Result, Template, TransportBackend};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::codegen::{ClassFlavor, Flavor, StreamIo};

/// The `httpx2` transport.
#[derive(Debug, Clone, Copy, Default)]
pub struct Httpx2Backend;

/// `httpx2>=2.16,<3`: the version this transport was written and tested
/// against (2.15 dropped Python 3.10).
pub const HTTPX2_REQUIREMENT: &str = "httpx2>=2.16,<3";

/// Options of `transport = "httpx2"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Httpx2Options {
    /// Generate the blocking `Client`.
    pub sync: bool,
    /// Generate the `AsyncClient`, which runs on asyncio or trio through
    /// `httpx2.AsyncClient`.
    #[serde(rename = "async")]
    pub asynchronous: bool,
}

impl Default for Httpx2Options {
    fn default() -> Self {
        Self {
            sync: true,
            asynchronous: true,
        }
    }
}

static TEMPLATES: &[Template] = &[
    Template {
        name: "httpx2/client.py.jinja",
        source: include_str!("../../../templates/httpx2/client.py.jinja"),
    },
    Template {
        name: "httpx2/_transport_runtime.py.jinja",
        source: include_str!("../../../templates/httpx2/_transport_runtime.py.jinja"),
    },
    Template {
        name: "httpx2/class.py.jinja",
        source: include_str!("../../../templates/httpx2/class.py.jinja"),
    },
    Template {
        name: "httpx2/operation.py.jinja",
        source: include_str!("../../../templates/httpx2/operation.py.jinja"),
    },
    Template {
        name: "httpx2/typed_dict.py.jinja",
        source: include_str!("../../../templates/httpx2/typed_dict.py.jinja"),
    },
];

/// Every operation feature: bodies, responses, parameter locations and
/// styles, all security schemes.
pub(super) static SUPPORTS: &[Feature] = &[
    Feature::JsonRequestBody,
    Feature::MultipartRequestBody,
    Feature::UrlEncodedRequestBody,
    Feature::BinaryRequestBody,
    Feature::TextRequestBody,
    Feature::JsonResponse,
    Feature::BinaryResponse,
    Feature::TextResponse,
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
    Feature::EventStreamResponse,
    Feature::JsonLinesResponse,
];

impl TransportBackend for Httpx2Backend {
    fn id(&self) -> &'static str {
        "httpx2"
    }

    fn description(&self) -> &'static str {
        "Sync and async clients on httpx2 (client.py), with per-operation auth, typed errors and multipart"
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

    fn options_schema(&self) -> Option<schemars::Schema> {
        Some(schemars::schema_for!(Httpx2Options))
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_client(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let options: Httpx2Options = cx.options()?;
        if !options.sync && !options.asynchronous {
            return Err(PluginError::Other(
                "transport `httpx2`: `sync` and `async` are both false; enable at least one"
                    .to_owned(),
            ));
        }
        let class = |is_async, name, how| ClassFlavor {
            is_async,
            name,
            how,
            usage: [
                "One method per operation. Use it as a context manager, or close it, to release its",
                "connections; build one per server and reuse it.",
            ],
        };
        let mut classes = Vec::new();
        if options.sync {
            classes.push(class(false, "Client", "blocking, on `httpx2.Client`"));
        }
        if options.asynchronous {
            classes.push(class(
                true,
                "AsyncClient",
                "with `async` methods, on `httpx2.AsyncClient`",
            ));
        }
        let flavor = Flavor {
            templates: "httpx2",
            client_import: "import httpx2",
            runtime_imports: &[],
            classes,
            module_with: "with httpx2.",
            failures: "transport failures `httpx2.HTTPError`s.",
            dependencies: &[("httpx2", HTTPX2_REQUIREMENT)],
            stream_io: StreamIo {
                chunks: "response.iter_bytes()",
                close: "response.close",
                achunks: "response.aiter_bytes()",
                aclose: "response.aclose",
                acheck: "_acheck",
                status: "status_code",
            },
        };
        super::codegen::emit(cx, &flavor, out)
    }
}
