//! `[targets.options]` read by the Java language (shared by every Java
//! backend, since type mapping and the build file are the language's job).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Options of `language = "java"`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct JavaOptions {
    /// Java package of the generated classes, such as `com.example.starbase`.
    /// The sources go to `src/main/java/<package as a path>`. Default: the
    /// spec title's words in lower case, joined, plus `.client` (`Acme API`
    /// → `acmeapi.client`).
    #[schemars(regex(pattern = r"^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)*$"))]
    pub package: Option<String>,
    /// Maven `groupId`. Default: the package.
    #[schemars(regex(pattern = r"^[A-Za-z0-9_][A-Za-z0-9_.-]*$"))]
    pub group: Option<String>,
    /// Maven `artifactId`. Default: the spec title in kebab case plus
    /// `-client` (`acme-api-client`).
    #[schemars(regex(pattern = r"^[A-Za-z0-9_][A-Za-z0-9_.-]*$"))]
    pub artifact: Option<String>,
    /// Maven `version` of the generated project. Default: `0.1.0`.
    #[schemars(regex(pattern = r"^[A-Za-z0-9][A-Za-z0-9_.+-]*$"))]
    pub version: String,
    /// Java release the sources target, set as `maven.compiler.release`.
    /// `17` has records and sealed interfaces. Default: `17`.
    pub java: JavaRelease,
    /// Build file to write. `maven` writes a `pom.xml`. `none` writes sources
    /// only, to add to an existing build. Default: `maven`.
    pub build: BuildMode,
    /// Types of `format: date-time` and `format: date` strings. `offset` is
    /// `java.time.OffsetDateTime`, which keeps the UTC offset it was sent
    /// with, and `java.time.LocalDate`. `string` is `String`. Default:
    /// `offset`.
    pub datetime: DateTimeMode,
    /// Type of `format: uuid` strings. `java` is `java.util.UUID`, written
    /// in lower case. `string` is `String`. Default: `java`.
    pub uuid: UuidMode,
}

impl Default for JavaOptions {
    fn default() -> Self {
        Self {
            package: None,
            group: None,
            artifact: None,
            version: "0.1.0".into(),
            java: JavaRelease::V17,
            build: BuildMode::Maven,
            datetime: DateTimeMode::Offset,
            uuid: UuidMode::Java,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum JavaRelease {
    #[serde(rename = "17")]
    V17,
    #[serde(rename = "21")]
    V21,
}

impl JavaRelease {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V17 => "17",
            Self::V21 => "21",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BuildMode {
    Maven,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DateTimeMode {
    /// `java.time.OffsetDateTime` / `java.time.LocalDate`.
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
