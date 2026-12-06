//! `[targets.options]` read by the Swift language (shared by every Swift
//! backend, since type mapping is the language's job).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Options of `language = "swift"`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SwiftOptions {
    /// SwiftPM package name and module name (`import <package>`). Default:
    /// the spec title in `UpperCamelCase` plus `Client` (`Acme API` becomes
    /// `AcmeApiClient`).
    #[schemars(regex(pattern = r"^[A-Za-z][A-Za-z0-9_]*$"))]
    pub package: Option<String>,
    /// Swift tools version of `Package.swift`, which also sets the language
    /// mode. Version 6.x builds in the Swift 6 language mode with complete
    /// strict concurrency checking. An older version turns on the
    /// `StrictConcurrency` feature.
    #[schemars(regex(pattern = r"^\d+\.\d+(\.\d+)?$"))]
    pub swift: String,
    /// Access level of the generated declarations.
    pub access: Access,
    /// Type of `format: date-time` strings. `offset` (default) is the
    /// runtime's `DateTime`, an instant that keeps the UTC offset it was
    /// sent with and has a `date` property for Foundation's `Date`. `string`
    /// is `String`. `format: date` is always `String`.
    pub datetime: DateTimeMode,
    /// Type of `format: uuid` strings. `foundation` is Foundation's `UUID`,
    /// which writes upper-case hexadecimal digits. `string` is `String`.
    pub uuid: UuidMode,
}

impl Default for SwiftOptions {
    fn default() -> Self {
        Self {
            package: None,
            swift: "6.0".into(),
            access: Access::Public,
            datetime: DateTimeMode::Offset,
            uuid: UuidMode::Foundation,
        }
    }
}

impl SwiftOptions {
    /// The declaration prefix: `public ` or empty (`internal` is implicit).
    pub fn vis(&self) -> &'static str {
        match self.access {
            Access::Public => "public ",
            Access::Internal => "",
        }
    }

    /// The major version of `swift`.
    pub fn swift_major(&self) -> u32 {
        self.swift
            .split('.')
            .next()
            .and_then(|m| m.parse().ok())
            .unwrap_or(6)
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
    /// The runtime's `DateTime`, which keeps the offset.
    Offset,
    /// `String`.
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UuidMode {
    Foundation,
    String,
}
