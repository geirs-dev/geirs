//! The `reqwest` transport backend (`transport = "reqwest"`): an async
//! client on top of `reqwest`, written to `src/client.rs`.
//!
//! # Generated API
//!
//! ```text
//! let client = Client::builder("https://api.example.com")
//!     .auth_bearer("token")            // one setter per security scheme in use
//!     .timeout(Duration::from_secs(10))
//!     .default_header("X-Trace", "1")
//!     .http_client(my_reqwest_client)  // optional injection
//!     .build()?;
//! let page = client.list_things(ListThingsParams { limit: Some(10), ..Default::default() }).await?;
//! // Settings for one call: they win over the client's.
//! let options = RequestOptions::new().header("Authorization", "Bearer other").no_timeout();
//! let page = client.with_options(options).list_things(ListThingsParams::default()).await?;
//! ```
//!
//! | Part | Generated |
//! |---|---|
//! | operation | `async fn <operation_name>(&self, <required params>, <body>, [<Op>Params]) -> ApiResult<T, <Op>Error>` |
//! | per-call settings | `client.with_options(RequestOptions)` returns a copy of the client (shared pool) whose calls use them: `.header(name, value)` replaces the client's, the operation's and the credentials' headers of the same name (case-insensitive); `.timeout(d)` replaces the client's, `.no_timeout()` turns it off. The client's own are `ClientBuilder::default_header` / `timeout`. Reserved: the method `with_options`, the type `RequestOptions` |
//! | required params | arguments (path, and required query/header/cookie) |
//! | optional params | fields of `<Op>Params` (`Default`) |
//! | JSON body | `&T` (`Option<&T>` when optional) through `CodecContract::encode_json` |
//! | text / bytes body | `&str` / `bytes::Bytes` |
//! | multipart / form body | the form model by reference, or one argument per part when the schema is inline |
//! | several request contents | one method per content: `login`, `login_json`, ... |
//! | success | the typed body; no body: `()`; text: `String`; other: `bytes::Bytes`; several 2xx: enum `<Op>Response`; declared headers: `Response<T>` |
//! | streaming success | `text/event-stream`: `EventStream<T>` (`futures_core::Stream` of `Result<SseEvent<T>, StreamError>`, `T` is `String` for text data, the model for JSON, the union of events for named events); JSON lines: `JsonLines<T>` (stream of `Result<T, StreamError>`). The call sends `Accept`, answers a status error before returning the stream, and dropping the stream closes the connection. Needs reqwest's `stream` feature and `futures-core`, added to `Cargo.toml` only for such specs |
//! | documented error status | `Error::Api(ApiError { status, headers, body: <Op>Error })` |
//! | other status | `Error::UnexpectedStatus` with the raw body |
//! | transport failure | `Error::Transport(reqwest::Error)` |
//!
//! Authentication follows the operation's security requirements: the first
//! alternative whose schemes all have credentials is applied (all schemes of
//! one alternative together); an alternative that allows anonymous access is
//! the fallback; with none left the call fails with
//! `Error::MissingCredentials` before anything is sent. OAuth2 and OpenID
//! Connect take a ready access token and send it as a bearer token.
//!
//! Options: `tls = "rustls" | "native-tls"` (the `reqwest` feature written to
//! `Cargo.toml`), `blocking = false` (`true` is not supported yet).

mod codegen;
pub mod plan;

use geirs_core::Feature;
use geirs_plugin::{EmitCtx, ModelCap, Output, PluginError, Result, Template, TransportBackend};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The `reqwest` transport.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReqwestBackend;

/// Options of `transport = "reqwest"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ReqwestOptions {
    /// The TLS backend, set as the `reqwest` feature in the generated
    /// `Cargo.toml`. `rustls` needs no system library. `native-tls` uses the
    /// platform's. Default: `rustls`.
    pub tls: Tls,
    /// Generate a blocking client. Not supported yet: `true` is an error.
    pub blocking: bool,
}

impl Default for ReqwestOptions {
    fn default() -> Self {
        Self {
            tls: Tls::Rustls,
            blocking: false,
        }
    }
}

/// The TLS backend of `reqwest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Tls {
    #[serde(rename = "rustls")]
    Rustls,
    #[serde(rename = "native-tls")]
    NativeTls,
}

impl Tls {
    /// The `reqwest` cargo feature.
    pub fn feature(self) -> &'static str {
        match self {
            Self::Rustls => "rustls-tls",
            Self::NativeTls => "native-tls",
        }
    }
}

static TEMPLATES: &[Template] = &[
    Template {
        name: "reqwest/client.rs.jinja",
        source: include_str!("../../../templates/reqwest/client.rs.jinja"),
    },
    Template {
        name: "reqwest/rt.rs.jinja",
        source: include_str!("../../../templates/reqwest/rt.rs.jinja"),
    },
    Template {
        name: "reqwest/operation.rs.jinja",
        source: include_str!("../../../templates/reqwest/operation.rs.jinja"),
    },
    Template {
        name: "reqwest/params.rs.jinja",
        source: include_str!("../../../templates/reqwest/params.rs.jinja"),
    },
    Template {
        name: "reqwest/enum.rs.jinja",
        source: include_str!("../../../templates/reqwest/enum.rs.jinja"),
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

impl TransportBackend for ReqwestBackend {
    fn id(&self) -> &'static str {
        "reqwest"
    }

    fn description(&self) -> &'static str {
        "Async client on reqwest (src/client.rs) with typed errors, per-operation auth and multipart"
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
        Some(schemars::schema_for!(ReqwestOptions))
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_client(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let options: ReqwestOptions = cx.options()?;
        if options.blocking {
            return Err(PluginError::Other(
                "transport `reqwest`: `blocking = true` is not supported yet (the generated client is async)"
                    .to_owned(),
            ));
        }
        codegen::emit(cx, &options, out)
    }
}
