//! The Java language plugin (`language = "java"`), its `jackson` model
//! backend (`models = "jackson"`) and its `httpclient` transport
//! (`transport = "httpclient"`: the JDK's `java.net.http.HttpClient`, or
//! `"none"` for the models only). The output is a Maven project for Java
//! 17 or later, on Jackson 3 (or 2, option `jackson`); the client has
//! synchronous and `CompletableFuture` methods (option `async`).
//!
//! | Module | Role |
//! |---|---|
//! | [`naming`] | [`JavaNaming`]: case, keywords, digit prefixes, shadowing |
//! | [`types`] | [`JavaTypes`]: `TypeRef` → Java type |
//! | [`options`] | [`JavaOptions`]: `[targets.options]` of the language |
//! | [`jackson`] | [`JacksonBackend`] and [`JacksonCodec`]: models and the codec contract |
//! | [`httpclient`] | [`HttpclientBackend`]: the `java.net.http` client |
//! | [`project`] | `pom.xml` |
//! | [`roundtrip`] | the harness that runs the round-trip cases |
//! | [`conformance`] | the runner of the conformance scenarios |
//! | `templates/` | the embedded minijinja templates |
//!
//! Generated layout: `pom.xml` (unless `build = "none"`) and
//! `src/main/java/<package path>/`: one file per model (`Pet.java`), the
//! models runtime (`GeirsJson.java`, `JsonDecodeException.java`, and when
//! used `Nullable.java`, `FileUpload.java`), and with the transport
//! `ApiClient.java`, `RequestOptions.java`, the exception classes,
//! `GeirsHttp.java` and the per-operation classes.
//!
//! No formatter hook: the templates produce formatted code (four-space
//! indent, the Google Java Style layout), and output snapshots must not
//! depend on which tools are installed.

#![forbid(unsafe_code)]

#[cfg(feature = "test-support")]
pub mod conformance;
pub mod docs;
pub mod httpclient;
pub mod jackson;
pub mod naming;
pub mod options;
pub mod project;
#[cfg(feature = "test-support")]
pub mod roundtrip;
pub mod types;

use geirs_plugin::{
    CommentStyle, EmitCtx, LanguagePlugin, ModelBackend, Naming, Output, Result, Template,
    TransportBackend, TypeMapper,
};

pub use httpclient::HttpclientBackend;
pub use jackson::{JacksonBackend, JacksonCodec};
pub use naming::JavaNaming;
pub use options::JavaOptions;
pub use types::JavaTypes;

/// The Java language plugin.
#[derive(Debug, Clone, Copy, Default)]
pub struct JavaLanguage;

/// The registered instance.
pub static JAVA: JavaLanguage = JavaLanguage;

static MODEL_BACKENDS: &[&dyn ModelBackend] = &[&JacksonBackend];
static TRANSPORT_BACKENDS: &[&dyn TransportBackend] = &[&HttpclientBackend];

static TEMPLATES: &[Template] = &[Template {
    name: "java/pom.xml.jinja",
    source: include_str!("../templates/java/pom.xml.jinja"),
}];

impl LanguagePlugin for JavaLanguage {
    fn id(&self) -> &'static str {
        "java"
    }

    fn description(&self) -> &'static str {
        "Java 17+ Maven project (pom.xml, src/main/java/<package>) with records and sealed interfaces"
    }

    fn naming(&self) -> &dyn Naming {
        &JavaNaming
    }

    fn type_mapper(&self) -> &dyn TypeMapper {
        &JavaTypes
    }

    fn model_backends(&self) -> &[&'static dyn ModelBackend] {
        MODEL_BACKENDS
    }

    fn transport_backends(&self) -> &[&'static dyn TransportBackend] {
        TRANSPORT_BACKENDS
    }

    fn options_schema(&self) -> schemars::Schema {
        schemars::schema_for!(JavaOptions)
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn comment_style(&self, path: &str) -> Option<CommentStyle> {
        path.ends_with(".java").then_some(CommentStyle::Line("//"))
    }

    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        project::emit(cx, out)
    }
}
