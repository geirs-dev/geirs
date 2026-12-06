//! The `aiohttp` transport backend (`transport = "aiohttp"`, stage 06): an
//! `AsyncClient` on `aiohttp.ClientSession`, written to
//! `src/<package>/client.py`.
//!
//! It is the second Python transport, written to prove that the transport
//! seam holds: the models are the unchanged `pydantic2` or `dataclasses`
//! backend and the `CodecContract`, the plan and the code generator
//! (`transports::plan`, `transports::codegen`) are shared with `httpx2`
//! (only the templates and a `Flavor` differ), and the generated client has the same shape as `httpx2`'s
//! `AsyncClient`.
//!
//! ```text
//! async with AsyncClient("https://api.example.com", bearer="token", timeout=10) as client:
//!     page = await client.list_things(page=2)         # -> models.ThingPage
//! ```
//!
//! Differences from `httpx2`:
//!
//! | Part | `aiohttp` |
//! |---|---|
//! | clients | `AsyncClient` only; no blocking `Client` |
//! | constructor | `http_client` is an injected `aiohttp.ClientSession` (not closed by the client); an owned session is created on the first request, inside the running loop |
//! | `timeout` | seconds for the whole request, or an `aiohttp.ClientTimeout`; `None` per call (`request_options`) turns it off |
//! | redirects | not followed (like `httpx2`) |
//! | `ApiError` | no `response` attribute (the response is read and released at once); `status`, `headers`, `content`, `parsed` |
//! | transport failure | `aiohttp.ClientError` subclasses and `asyncio.TimeoutError`, raised as they come |
//! | Python | 3.11 (the language default) |

use geirs_core::Feature;
use geirs_plugin::{EmitCtx, ModelCap, Output, Result, Template, TransportBackend};

use super::codegen::{ClassFlavor, Flavor, StreamIo};

/// The `aiohttp` transport.
#[derive(Debug, Clone, Copy, Default)]
pub struct AiohttpBackend;

/// `aiohttp>=3.10,<4`: `FormData(default_to_multipart=True)` needs 3.10.
pub const AIOHTTP_REQUIREMENT: &str = "aiohttp>=3.10,<4";

/// `yarl>=1.9,<2`: the client builds `yarl.URL`s (already encoded) itself;
/// `aiohttp` depends on it.
pub const YARL_REQUIREMENT: &str = "yarl>=1.9,<2";

static TEMPLATES: &[Template] = &[
    Template {
        name: "aiohttp/client.py.jinja",
        source: include_str!("../../../templates/aiohttp/client.py.jinja"),
    },
    Template {
        name: "aiohttp/_transport_runtime.py.jinja",
        source: include_str!("../../../templates/aiohttp/_transport_runtime.py.jinja"),
    },
    Template {
        name: "aiohttp/class.py.jinja",
        source: include_str!("../../../templates/aiohttp/class.py.jinja"),
    },
    Template {
        name: "aiohttp/operation.py.jinja",
        source: include_str!("../../../templates/aiohttp/operation.py.jinja"),
    },
    Template {
        name: "aiohttp/typed_dict.py.jinja",
        source: include_str!("../../../templates/aiohttp/typed_dict.py.jinja"),
    },
];

impl TransportBackend for AiohttpBackend {
    fn id(&self) -> &'static str {
        "aiohttp"
    }

    fn description(&self) -> &'static str {
        "Async client on aiohttp (client.py), with per-operation auth, typed errors and multipart"
    }

    fn requires(&self) -> &'static [ModelCap] {
        &[
            ModelCap::JsonCodec,
            ModelCap::TextCodec,
            ModelCap::FormModels,
        ]
    }

    fn supports(&self) -> &'static [Feature] {
        // The same operation features as `httpx2`: multipart and binary
        // bodies cost little with `aiohttp.FormData`.
        super::httpx2::SUPPORTS
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_client(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let flavor = Flavor {
            templates: "aiohttp",
            client_import: "import aiohttp",
            runtime_imports: &["import http", "import yarl"],
            classes: vec![ClassFlavor {
                is_async: true,
                name: "AsyncClient",
                how: "`async` methods, on `aiohttp.ClientSession`",
                usage: [
                    "One method per operation. Use it as an async context manager, or close it, to release",
                    "its connections; build one per server and reuse it.",
                ],
            }],
            module_with: "with aiohttp.",
            failures: "transport failures `aiohttp.ClientError`s (or `asyncio.TimeoutError`).",
            dependencies: &[("aiohttp", AIOHTTP_REQUIREMENT), ("yarl", YARL_REQUIREMENT)],
            stream_io: StreamIo {
                chunks: "",
                close: "",
                achunks: "response.content.iter_any()",
                aclose: "lambda: _aclose(response)",
                acheck: "_acheck",
                status: "status",
            },
        };
        super::codegen::emit(cx, &flavor, out)
    }
}
