//! `[targets.options]` read by the Kotlin language (shared by every Kotlin
//! backend, since type mapping and the build files are the language's job).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Options of `language = "kotlin"`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct KotlinOptions {
    /// Kotlin package of the generated files, such as `com.example.starbase`.
    /// The sources go to `src/main/kotlin/<package as a path>`. Default: the
    /// spec title's words in lower case, joined, plus `.client` (`Acme API`
    /// → `acmeapi.client`).
    #[schemars(regex(pattern = r"^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)*$"))]
    pub package: Option<String>,
    /// Gradle project name, the `rootProject.name` of the standalone
    /// `settings.gradle.kts`. Default: the spec title in kebab case plus
    /// `-client` (`acme-api-client`).
    #[schemars(regex(pattern = r"^[A-Za-z0-9][A-Za-z0-9._-]*$"))]
    pub project: Option<String>,
    /// Visibility of the generated declarations. `public` builds in explicit
    /// API mode. Default: `public`.
    pub access: Access,
    /// Type of `format: date-time` strings. `offset` is
    /// `java.time.OffsetDateTime`, which keeps the UTC offset it was sent
    /// with. It needs Android API 26+, or core library desugaring below
    /// that. `string` is `String`. `format: date` is always `String`.
    /// Default: `offset`.
    pub datetime: DateTimeMode,
    /// Type of `format: uuid` strings. `java` is `java.util.UUID`, written
    /// in lower case. `string` is `String`. Default: `java`.
    pub uuid: UuidMode,
    /// Build files to write. `standalone` writes `settings.gradle.kts` and a
    /// `build.gradle.kts` with plugin versions and repositories, so the
    /// project builds on its own. `module` writes only a `build.gradle.kts`
    /// without versions, to `include` in an existing build, such as an
    /// Android app's. The root of that build must declare the Kotlin plugins
    /// and repositories. `none` writes sources only. Default: `standalone`.
    pub gradle: GradleMode,
    /// Version of the Kotlin Gradle plugin, for `standalone` build files.
    #[schemars(regex(pattern = r"^\d+\.\d+\.\d+([.-][A-Za-z0-9.-]+)?$"))]
    pub kotlin: String,
    /// Version of `org.jetbrains.kotlinx:kotlinx-serialization-json`. Use 1.8
    /// or later, because the models use `@JsonIgnoreUnknownKeys`.
    #[schemars(regex(pattern = r"^\d+\.\d+\.\d+([.-][A-Za-z0-9.-]+)?$"))]
    pub serialization: String,
    /// JVM bytecode target. Sets `jvmTarget` and the Java compatibility.
    pub jvm_target: JvmTarget,
}

impl Default for KotlinOptions {
    fn default() -> Self {
        Self {
            package: None,
            project: None,
            access: Access::Public,
            datetime: DateTimeMode::Offset,
            uuid: UuidMode::Java,
            gradle: GradleMode::Standalone,
            kotlin: "2.4.21".into(),
            serialization: "1.12.0".into(),
            jvm_target: JvmTarget::V11,
        }
    }
}

impl KotlinOptions {
    /// The declaration prefix: `public ` or `internal `.
    pub fn vis(&self) -> &'static str {
        match self.access {
            Access::Public => "public ",
            Access::Internal => "internal ",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Public,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DateTimeMode {
    /// `java.time.OffsetDateTime`.
    Offset,
    /// `String`.
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UuidMode {
    /// `java.util.UUID`.
    Java,
    /// `String`.
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GradleMode {
    Standalone,
    Module,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum JvmTarget {
    #[serde(rename = "1.8")]
    V1_8,
    #[serde(rename = "11")]
    V11,
    #[serde(rename = "17")]
    V17,
    #[serde(rename = "21")]
    V21,
}

impl JvmTarget {
    /// `(JvmTarget constant, JavaVersion constant)` of the Gradle DSL.
    pub fn gradle(self) -> (&'static str, &'static str) {
        match self {
            Self::V1_8 => ("JVM_1_8", "VERSION_1_8"),
            Self::V11 => ("JVM_11", "VERSION_11"),
            Self::V17 => ("JVM_17", "VERSION_17"),
            Self::V21 => ("JVM_21", "VERSION_21"),
        }
    }
}
