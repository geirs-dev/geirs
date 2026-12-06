//! The `httpclient` transport: a client on the JDK's
//! `java.net.http.HttpClient`, with no dependency of its own.
//!
//! It adds to the models' package: `ApiClient.java` (one method per
//! operation and request content, with overloads), `RequestOptions.java`
//! (per-call headers and timeout), the unchecked exceptions
//! (`ApiException` and its subclasses), `GeirsHttp.java` (package-private
//! request building) and, per operation, `<Op>Params` (optional
//! parameters), `<Op>Response` (several success statuses or response
//! headers) and `<Method>Body` (an inline form schema). The models are
//! reached only through `CodecContract` snippets.

mod codegen;
pub mod plan;

use geirs_core::Feature;
use geirs_plugin::{EmitCtx, ModelCap, Output, Result, Template, TransportBackend};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Options of `transport = "httpclient"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct HttpclientOptions {
    /// Methods each operation gets. `both` gives `op(…)` and `opAsync(…)`,
    /// which returns a `CompletableFuture`. `sync` and `async` give one of
    /// the two. Default: `both`.
    #[serde(rename = "async")]
    pub r#async: AsyncMode,
}

/// Option `async`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "lowercase")]
pub enum AsyncMode {
    /// Synchronous and asynchronous methods.
    #[default]
    Both,
    /// Synchronous methods only (`HttpClient.send`).
    Sync,
    /// Asynchronous methods only (`HttpClient.sendAsync`).
    Async,
}

/// The `httpclient` transport backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct HttpclientBackend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "httpclient/ApiClient.java.jinja",
        source: include_str!("../../templates/httpclient/ApiClient.java.jinja"),
    },
    Template {
        name: "httpclient/RequestOptions.java.jinja",
        source: include_str!("../../templates/httpclient/RequestOptions.java.jinja"),
    },
    Template {
        name: "httpclient/exceptions.java.jinja",
        source: include_str!("../../templates/httpclient/exceptions.java.jinja"),
    },
    Template {
        name: "httpclient/GeirsHttp.java.jinja",
        source: include_str!("../../templates/httpclient/GeirsHttp.java.jinja"),
    },
    Template {
        name: "httpclient/streams.java.jinja",
        source: include_str!("../../templates/httpclient/streams.java.jinja"),
    },
    Template {
        name: "httpclient/file.java.jinja",
        source: include_str!("../../templates/httpclient/file.java.jinja"),
    },
];

impl TransportBackend for HttpclientBackend {
    fn id(&self) -> &'static str {
        "httpclient"
    }

    fn description(&self) -> &'static str {
        "java.net.http.HttpClient (JDK, no dependency) with synchronous and CompletableFuture methods, per-call options and unchecked errors"
    }

    fn requires(&self) -> &'static [ModelCap] {
        &[
            ModelCap::JsonCodec,
            ModelCap::TextCodec,
            ModelCap::FormModels,
        ]
    }

    fn supports(&self) -> &'static [Feature] {
        static ALL: std::sync::LazyLock<Vec<Feature>> = std::sync::LazyLock::new(|| {
            Feature::ALL
                .iter()
                .copied()
                .filter(|f| !f.is_type_feature())
                .collect()
        });
        &ALL
    }

    fn options_schema(&self) -> Option<schemars::Schema> {
        Some(schemars::schema_for!(HttpclientOptions))
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_client(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        codegen::emit(cx, out)
    }
}
