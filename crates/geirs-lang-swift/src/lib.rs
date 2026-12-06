//! The Swift language plugin (`language = "swift"`) and its `codable` model
//! backend (`models = "codable"`), with the `urlsession` transport
//! (`transport = "urlsession"`, or `"none"` for the models only).
//!
//! | Module | Role |
//! |---|---|
//! | [`naming`] | [`SwiftNaming`]: case, keywords, digit prefixes |
//! | [`types`] | [`SwiftTypes`]: `TypeRef` → Swift type |
//! | [`options`] | [`SwiftOptions`]: `[targets.options]` of the language |
//! | [`codable`] | [`CodableBackend`] and [`CodableCodec`]: models and the codec contract |
//! | [`urlsession`] | [`UrlsessionBackend`]: the `URLSession` client (`Client.swift`) |
//! | [`project`] | `Package.swift` |
//! | [`roundtrip`] | the SwiftPM harness that runs the round-trip cases |
//! | `templates/` | the embedded minijinja templates |
//!
//! Generated package layout: `Package.swift`,
//! `Sources/<Module>/Models/<Type>.swift` (one file per split unit) and
//! `Sources/<Module>/ModelRuntime.swift` (only the helpers the models use:
//! `AnyCodable`, `Nullable`, `DateTime`, `Indirect`, `FileUpload`, …); the
//! `urlsession` transport adds `Sources/<Module>/Client.swift`.
//!
//! No formatter hook: the templates produce formatted code, and output
//! snapshots must not depend on which tools are installed.

#![forbid(unsafe_code)]

pub mod codable;
#[cfg(feature = "test-support")]
pub mod conformance;
pub mod docs;
pub mod layout;
pub mod naming;
pub mod options;
pub mod project;
#[cfg(feature = "test-support")]
pub mod roundtrip;
pub mod types;
pub mod urlsession;

use geirs_plugin::{
    CommentStyle, EmitCtx, LanguagePlugin, ModelBackend, Naming, Output, Result, Template,
    TransportBackend, TypeMapper,
};

pub use codable::{CodableBackend, CodableCodec};
pub use naming::SwiftNaming;
pub use options::SwiftOptions;
pub use types::SwiftTypes;
pub use urlsession::UrlsessionBackend;

/// The Swift language plugin.
#[derive(Debug, Clone, Copy, Default)]
pub struct SwiftLanguage;

/// The registered instance.
pub static SWIFT: SwiftLanguage = SwiftLanguage;

static MODEL_BACKENDS: &[&dyn ModelBackend] = &[&CodableBackend];
static TRANSPORT_BACKENDS: &[&dyn TransportBackend] = &[&UrlsessionBackend];

static TEMPLATES: &[Template] = &[Template {
    name: "swift/Package.swift.jinja",
    source: include_str!("../templates/swift/Package.swift.jinja"),
}];

impl LanguagePlugin for SwiftLanguage {
    fn id(&self) -> &'static str {
        "swift"
    }

    fn description(&self) -> &'static str {
        "Swift 6 package (Package.swift, Sources/<Module>) with Codable models and strict concurrency"
    }

    fn naming(&self) -> &dyn Naming {
        &SwiftNaming
    }

    fn type_mapper(&self) -> &dyn TypeMapper {
        &SwiftTypes
    }

    fn model_backends(&self) -> &[&'static dyn ModelBackend] {
        MODEL_BACKENDS
    }

    fn transport_backends(&self) -> &[&'static dyn TransportBackend] {
        TRANSPORT_BACKENDS
    }

    fn options_schema(&self) -> schemars::Schema {
        schemars::schema_for!(SwiftOptions)
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn comment_style(&self, path: &str) -> Option<CommentStyle> {
        path.ends_with(".swift").then_some(CommentStyle::Line("//"))
    }

    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        project::emit(cx, out)
    }
}
