//! The `okhttp` transport backend (`transport = "okhttp"`): a client on
//! OkHttp with `suspend` methods (kotlinx.coroutines), written to
//! `src/main/kotlin/<package>/Client.kt` in the models' package.
//!
//! # Generated API
//!
//! ```text
//! val client = Client(
//!     baseUrl = "https://api.example.com",
//!     httpClient = okHttpClient,                       // share one OkHttpClient
//!     defaultHeaders = mapOf("User-Agent" to "app/1.0"),
//!     timeout = 10.seconds,                            // the call timeout of every call
//!     credentials = Credentials(bearerToken = token),  // one field per kind of scheme in use
//! )
//! val page = client.listThings(limit = 10)
//! val other = client.listThings(
//!     limit = 10,
//!     options = RequestOptions(headers = mapOf("Authorization" to "Bearer other"), timeout = Duration.INFINITE),
//! )
//! try { ... } catch (e: ApiException) { e.statusCode; e.parsed }
//! ```
//!
//! | Part | Generated |
//! |---|---|
//! | operation | `public suspend fun <operation>(<params>, body: <T>, options: RequestOptions = RequestOptions()): <R>` |
//! | per-call settings | `options = RequestOptions(headers, timeout)`: `headers` replace the header of that name (case-insensitive) the client's defaults, the operation or its credentials would send (`Authorization`, `Cookie`, `Content-Type` included); `timeout` replaces the client's call timeout (zero, negative or `Duration.INFINITE` turn it off). Canceling the coroutine cancels the call |
//! | params | arguments in IR order, optional ones `T? = null` (`null` sends nothing); a required nullable parameter is `T?` without a default |
//! | JSON body | `body: T` (`T? = null` when optional) through `CodecContract::encode_json` |
//! | text / bytes body | `String` / `ByteArray` |
//! | multipart / form body | the form model (`form: UploadForm`), or `<Method>Body` with one property per part for an inline schema; files are `FileUpload` |
//! | several request contents | one method per content: `login`, `loginJson`, ... |
//! | success | one 2xx: the typed value (JSON), `String` (text), `ByteArray` (anything else), `Unit` without content; several 2xx or declared headers: `<Operation>Response(statusCode, headers, body: <Operation>ResponseBody)` (a sealed interface with one variant per documented status) |
//! | streaming success | `text/event-stream`: `Flow<SseEvent<T>>` (`SseEvent` has `event`, `data: T`, `id: String?`, `retry: Long?` in ms; `T` is `String` for text data, the model for JSON, the union of events for named events); JSON lines: `Flow<T>`. The method suspends until the status is known (a status error is thrown before the flow is returned), sends `Accept`, the flow is cold and must be collected once on the IO dispatcher; completing, failing or canceling it closes the response (canceling also cancels the call). An item that does not decode ends the flow with a `DecodeException`, a read failure with the `java.io.IOException`. The decoders are written only for specs that stream |
//! | error status | `ApiException(statusCode, headers, body, parsed)` for a documented non-2xx status (`parsed`: the body decoded as documented, else `null`); `UnexpectedStatusException` for any other status; both are `ResponseException`s |
//! | 2xx body that does not decode | `DecodeException(statusCode, headers, body, cause)` |
//! | anything else | thrown as it is (`java.io.IOException` from OkHttp, `CancellationException`, `SerializationException`) |
//!
//! Every request sends `Accept` with the media types of the operation's
//! documented responses. Authentication follows the operation's security
//! requirements: the first alternative whose schemes all have credentials is
//! applied; an anonymous alternative (`{}`) is the fallback; with none left
//! the call fails with `MissingCredentialsException` before anything is
//! sent. Mutual TLS is configured on the `OkHttpClient` (its
//! `sslSocketFactory`).
//!
//! Options (`[targets.options]`): `okhttp` and `coroutines`, the versions of
//! `com.squareup.okhttp3:okhttp` and
//! `org.jetbrains.kotlinx:kotlinx-coroutines-core` written into
//! `build.gradle.kts` (both `api` dependencies: OkHttp types are in the
//! client's signatures, and the methods suspend).

mod codegen;
pub mod plan;

use geirs_core::Feature;
use geirs_plugin::{EmitCtx, ModelCap, Output, Result, Template, TransportBackend};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use codegen::DEPRECATED_OPERATION;

/// The `okhttp` transport.
#[derive(Debug, Clone, Copy, Default)]
pub struct OkhttpBackend;

/// The default OkHttp version (the latest stable 5.x on Maven Central).
pub const OKHTTP_VERSION: &str = "5.5.1";
/// The default kotlinx.coroutines version.
pub const COROUTINES_VERSION: &str = "1.11.0";

/// Options of `transport = "okhttp"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OkhttpOptions {
    /// Version of `com.squareup.okhttp3:okhttp`, written to
    /// `build.gradle.kts` as an `api` dependency. The client works with
    /// OkHttp 4.12 and 5.x.
    #[schemars(regex(pattern = r"^\d+\.\d+\.\d+([.-][A-Za-z0-9.-]+)?$"))]
    pub okhttp: String,
    /// Version of `org.jetbrains.kotlinx:kotlinx-coroutines-core`, written to
    /// `build.gradle.kts` as an `api` dependency, because the methods
    /// suspend.
    #[schemars(regex(pattern = r"^\d+\.\d+\.\d+([.-][A-Za-z0-9.-]+)?$"))]
    pub coroutines: String,
}

impl Default for OkhttpOptions {
    fn default() -> Self {
        Self {
            okhttp: OKHTTP_VERSION.into(),
            coroutines: COROUTINES_VERSION.into(),
        }
    }
}

static TEMPLATES: &[Template] = &[
    Template {
        name: "okhttp/client.kt.jinja",
        source: include_str!("../../templates/okhttp/client.kt.jinja"),
    },
    Template {
        name: "okhttp/transport_runtime.kt.jinja",
        source: include_str!("../../templates/okhttp/transport_runtime.kt.jinja"),
    },
    Template {
        name: "okhttp/operation.kt.jinja",
        source: include_str!("../../templates/okhttp/operation.kt.jinja"),
    },
    Template {
        name: "okhttp/block.kt.jinja",
        source: include_str!("../../templates/okhttp/block.kt.jinja"),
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

impl TransportBackend for OkhttpBackend {
    fn id(&self) -> &'static str {
        "okhttp"
    }

    fn description(&self) -> &'static str {
        "OkHttp client (Client.kt) with suspend functions that support coroutine cancellation, typed errors, per-call options and per-operation auth"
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
        Some(schemars::schema_for!(OkhttpOptions))
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_client(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        codegen::emit(cx, out)
    }
}
