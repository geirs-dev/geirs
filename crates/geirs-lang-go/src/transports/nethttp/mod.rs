//! The `nethttp` transport backend (`transport = "nethttp"`): a client on
//! `net/http` (standard library only), written to `client.go` in the
//! models' package.
//!
//! # Generated API
//!
//! ```text
//! c, err := api.NewClient("https://api.example.com",
//!     api.WithHTTPClient(&http.Client{Timeout: 10 * time.Second}),
//!     api.WithBearerToken(token),                  // one option per kind of scheme in use
//!     api.WithRequestEditor(func(ctx context.Context, req *http.Request) error { ... }),
//!     api.WithDefaults(api.WithHeader("User-Agent", "app/1.0"), api.WithTimeout(10*time.Second)),
//! )
//! page, err := c.ListThings(ctx, &api.ListThingsParams{Limit: &limit})
//! page, err = c.ListThings(ctx, nil, api.WithHeader("Authorization", "Bearer other"), api.WithTimeout(0))
//! var apiErr *api.APIError
//! if errors.As(err, &apiErr) { ... apiErr.StatusCode, apiErr.Parsed ... }
//! ```
//!
//! | Part | Generated |
//! |---|---|
//! | operation | `func (c *Client) <Operation>(ctx context.Context, <required params>, params *<Operation>Params, body <T>, opts ...RequestOption) (<R>, error)` |
//! | per-call settings | `opts ...RequestOption`: `WithHeader(name, value)` replaces the header of that name (case-insensitive) the client's defaults, the operation or its credentials would send (`Authorization`, `Cookie`, `Content-Type` included; request editors run after); `WithTimeout(d)` replaces the `*http.Client`'s `Timeout` for the call (`0` turns it off); the context's deadline still applies, the earlier one wins. `WithDefaults(opts...)` sets the client's own (default headers, which the operation's headers replace, and timeout) |
//! | required params | arguments (`T`; `*T` when nullable, `nil` is left out) |
//! | optional params | fields of `<Operation>Params` (`*T`, slices and maps as they are); `params` may be `nil` |
//! | JSON body | `T` (`*T` when optional: `nil` sends nothing) through `CodecContract::encode_json` |
//! | text / bytes body | `string` / `io.Reader` |
//! | multipart / form body | the form model (`FileUpload` for files), or `<Method>Body` with one field per part when the schema is inline |
//! | several request contents | one method per content: `Login`, `LoginJSON`, ... |
//! | success | one 2xx: the typed value (JSON), `string` (text), `io.ReadCloser` (anything else; the caller closes it), only `error` without content; several 2xx or declared headers: `*<Operation>Response` (`StatusCode`, `Header`, one field per status) |
//! | streaming success | `text/event-stream`: `*EventStream[T]` (`Next() bool`, `Current() SseEvent[T]`, `Err() error`, `Close() error`; `T` is `string` for text data, the model for JSON, the union of events for named events; `SseEvent` has `Event`, `Data`, `ID *string`, `Retry *uint64` in ms); JSON lines: `*JsonLines[T]` (`Next`, `Current() T`, `Err`, `Close`). The call sends `Accept`, answers a status error before returning the stream, and `Close` (or reading to the end) releases the connection; a read failure or an item that does not decode ends the stream and is reported by `Err` (`*DecodeError` for the latter). The stream types and their decoders are written only for specs that stream |
//! | error status | `*APIError{StatusCode, Header, Body, Parsed}` (`Parsed`: the body decoded as documented for that status, else `nil`); `errors.As` finds it |
//! | 2xx body that does not decode | `*DecodeError` (wraps the decoder's error) |
//! | anything else | the `net/http` or encoding error, wrapped with the operation id |
//!
//! Authentication follows the operation's security requirements: the first
//! alternative whose schemes all have credentials is applied; an anonymous
//! alternative (`{}`) is the fallback; with none left the call fails with
//! `ErrMissingCredentials` before anything is sent. Options:
//! `WithBearerToken` (HTTP bearer, OAuth 2.0 and OpenID Connect schemes),
//! `WithBasicAuth`, `WithAPIKey(scheme, key)` (header, query or cookie, as the
//! scheme says), `WithCookie` (any cookie, on every request). Mutual TLS is
//! configured on the `*http.Client` given to `WithHTTPClient`.
//!
//! The transport has no options of its own.

mod codegen;
pub mod plan;

use geirs_core::Feature;
use geirs_plugin::{EmitCtx, ModelCap, Output, Result, Template, TransportBackend};

/// The `nethttp` transport.
#[derive(Debug, Clone, Copy, Default)]
pub struct NethttpBackend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "nethttp/client.go.jinja",
        source: include_str!("../../../templates/nethttp/client.go.jinja"),
    },
    Template {
        name: "nethttp/transport_runtime.go.jinja",
        source: include_str!("../../../templates/nethttp/transport_runtime.go.jinja"),
    },
    Template {
        name: "nethttp/operation.go.jinja",
        source: include_str!("../../../templates/nethttp/operation.go.jinja"),
    },
    Template {
        name: "nethttp/struct.go.jinja",
        source: include_str!("../../../templates/nethttp/struct.go.jinja"),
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

impl TransportBackend for NethttpBackend {
    fn id(&self) -> &'static str {
        "nethttp"
    }

    fn description(&self) -> &'static str {
        "net/http client (client.go, standard library only) with typed errors, per-operation auth and multipart"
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
