//! The Kotlin language plugin (`language = "kotlin"`), its
//! `kotlinx-serialization` model backend (`models = "kotlinx-serialization"`)
//! and its `okhttp` transport (`transport = "okhttp"`, or `"none"` for models
//! only). The output is a Kotlin/JVM Gradle module: Android apps depend on it
//! like on any Kotlin library module.
//!
//! | Module | Role |
//! |---|---|
//! | [`layout`] | the model files: split-plan units with unique file stems |
//! | [`naming`] | [`KotlinNaming`]: case, keywords, digit prefixes, shadowing |
//! | [`types`] | [`KotlinTypes`]: `TypeRef` → Kotlin type |
//! | [`options`] | [`KotlinOptions`]: `[targets.options]` of the language |
//! | [`serialization`] | [`SerializationBackend`] and [`SerializationCodec`]: models and the codec contract |
//! | [`okhttp`] | [`OkhttpBackend`]: the client (`Client.kt`) |
//! | [`project`] | `build.gradle.kts`, `settings.gradle.kts` |
//! | [`roundtrip`] | the Gradle harness that runs the round-trip cases |
//! | [`conformance`] | the Gradle harness that runs the conformance corpus with an `okhttp` client |
//! | `templates/` | the embedded minijinja templates |
//!
//! Generated layout: `build.gradle.kts` (+ `settings.gradle.kts` when
//! `gradle = "standalone"`), one `src/main/kotlin/<package path>/<Type>.kt`
//! per unit of the split plan ([`layout`]) and `src/main/kotlin/<package path>/ModelRuntime.kt`
//! (only the helpers the models use).
//!
//! No formatter hook: the templates produce formatted code (ktlint's
//! layout: four-space indent, trailing commas), and output snapshots must
//! not depend on which tools are installed.

#![forbid(unsafe_code)]

#[cfg(feature = "test-support")]
pub mod conformance;
pub mod docs;
pub mod layout;
pub mod naming;
pub mod okhttp;
pub mod options;
pub mod project;
#[cfg(feature = "test-support")]
pub mod roundtrip;
pub mod serialization;
pub mod types;

use geirs_plugin::{
    CommentStyle, EmitCtx, LanguagePlugin, ModelBackend, Naming, Output, Result, Template,
    TransportBackend, TypeMapper,
};

pub use naming::KotlinNaming;
pub use okhttp::OkhttpBackend;
pub use options::KotlinOptions;
pub use serialization::{SerializationBackend, SerializationCodec};
pub use types::KotlinTypes;

/// The Kotlin language plugin.
#[derive(Debug, Clone, Copy, Default)]
pub struct KotlinLanguage;

/// The registered instance.
pub static KOTLIN: KotlinLanguage = KotlinLanguage;

static MODEL_BACKENDS: &[&dyn ModelBackend] = &[&SerializationBackend];
static TRANSPORT_BACKENDS: &[&dyn TransportBackend] = &[&OkhttpBackend];

static TEMPLATES: &[Template] = &[
    Template {
        name: "kotlin/build.gradle.kts.jinja",
        source: include_str!("../templates/kotlin/build.gradle.kts.jinja"),
    },
    Template {
        name: "kotlin/settings.gradle.kts.jinja",
        source: include_str!("../templates/kotlin/settings.gradle.kts.jinja"),
    },
];

impl LanguagePlugin for KotlinLanguage {
    fn id(&self) -> &'static str {
        "kotlin"
    }

    fn description(&self) -> &'static str {
        "Kotlin Gradle module for Android and the JVM (build.gradle.kts, src/main/kotlin), in explicit API mode"
    }

    fn naming(&self) -> &dyn Naming {
        &KotlinNaming
    }

    fn type_mapper(&self) -> &dyn TypeMapper {
        &KotlinTypes
    }

    fn model_backends(&self) -> &[&'static dyn ModelBackend] {
        MODEL_BACKENDS
    }

    fn transport_backends(&self) -> &[&'static dyn TransportBackend] {
        TRANSPORT_BACKENDS
    }

    fn options_schema(&self) -> schemars::Schema {
        schemars::schema_for!(KotlinOptions)
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn comment_style(&self, path: &str) -> Option<CommentStyle> {
        (path.ends_with(".kt") || path.ends_with(".kts")).then_some(CommentStyle::Line("//"))
    }

    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        project::emit(cx, out)
    }
}
