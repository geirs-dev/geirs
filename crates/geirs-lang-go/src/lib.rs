//! The Go language plugin (`language = "go"`) and its `encoding-json-v2` model
//! backend (`models = "encoding-json-v2"`, standard library only).
//!
//! | Module | Role |
//! |---|---|
//! | [`naming`] | [`GoNaming`]: exported `PascalCase` with initialisms, `camelCase` locals, keyword escapes |
//! | [`types`] | [`GoTypes`]: `TypeRef` → Go type |
//! | [`options`] | [`GoOptions`]: `module`, `package`, `go`, `nullable`, `uuid` |
//! | [`encoding_json_v2`] | [`EncodingJsonV2Backend`] and [`JsonCodec`]: models and the codec contract |
//! | [`project`] | `go.mod` |
//! | [`transports::nethttp`] | [`NethttpBackend`]: the `net/http` client (`client.go`) |
//! | [`roundtrip`] | the Go round-trip runner (a generated `roundtrip_test.go`) |
//! | [`conformance`] | the Go conformance runner (a generated `main.go` per spec) |
//! | `templates/` | the embedded minijinja templates |
//!
//! Generated module layout: `go.mod`, `models.go` (the package doc), one
//! `models_<stem>.go` per unit of the split plan and `model_runtime.go` (inlined helpers, only the parts used): the `Nullable[T]`
//! and `Date` types and the JSON helpers of the unions. With
//! `transport = "nethttp"`, `client.go` holds the client, in the same
//! package.

#![forbid(unsafe_code)]

#[cfg(feature = "test-support")]
pub mod conformance;
pub mod docs;
pub mod encoding_json_v2;
pub mod imports;
pub mod naming;
pub mod options;
pub mod project;
#[cfg(feature = "test-support")]
pub mod roundtrip;
pub mod transports;
pub mod types;

use geirs_plugin::{
    CommentStyle, EmitCtx, Formatter, LanguagePlugin, ModelBackend, Naming, Output, Result,
    Template, TransportBackend, TypeMapper, format_with,
};

pub use encoding_json_v2::{EncodingJsonV2Backend, JsonCodec};
pub use naming::GoNaming;
pub use options::GoOptions;
pub use transports::nethttp::NethttpBackend;
pub use types::GoTypes;

/// The Go language plugin.
#[derive(Debug, Clone, Copy, Default)]
pub struct GoLanguage;

/// The registered instance.
pub static GO: GoLanguage = GoLanguage;

static MODEL_BACKENDS: &[&dyn ModelBackend] = &[&EncodingJsonV2Backend];
static TRANSPORT_BACKENDS: &[&dyn TransportBackend] = &[&NethttpBackend];

static TEMPLATES: &[Template] = &[Template {
    name: "go/go.mod.jinja",
    source: include_str!("../templates/go/go.mod.jinja"),
}];

impl LanguagePlugin for GoLanguage {
    fn id(&self) -> &'static str {
        "go"
    }

    fn description(&self) -> &'static str {
        "Go module (go.mod, models in the root package), formatted with gofmt"
    }

    fn naming(&self) -> &dyn Naming {
        &GoNaming
    }

    fn type_mapper(&self) -> &dyn TypeMapper {
        &GoTypes
    }

    fn model_backends(&self) -> &[&'static dyn ModelBackend] {
        MODEL_BACKENDS
    }

    fn transport_backends(&self) -> &[&'static dyn TransportBackend] {
        TRANSPORT_BACKENDS
    }

    fn options_schema(&self) -> schemars::Schema {
        schemars::schema_for!(GoOptions)
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn comment_style(&self, path: &str) -> Option<CommentStyle> {
        if path.ends_with(".go") || path == "go.mod" {
            Some(CommentStyle::Line("//"))
        } else {
            None
        }
    }

    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        project::emit(cx, out)
    }

    fn format(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        // `goimports` is not used: the backend computes its imports.
        let gofmt = Formatter {
            program: "gofmt",
            in_place: &["-w"],
            stdin: &[],
            keep_paths: false,
        };
        format_with(cx, out, &gofmt, |p| p.ends_with(".go"));
        Ok(())
    }
}
