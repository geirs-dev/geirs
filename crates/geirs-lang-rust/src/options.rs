//! `[targets.options]` read by the Rust language (shared by every Rust
//! backend, since type mapping is the language's job).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Options of `language = "rust"`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RustOptions {
    /// The crate name in `Cargo.toml`. Default: the spec title in kebab case
    /// plus `-client` (`Acme API` becomes `acme-api-client`).
    #[serde(rename = "crate")]
    #[schemars(regex(pattern = r"^[A-Za-z][A-Za-z0-9_-]*$"))]
    pub crate_name: Option<String>,
    /// Crate version written to `Cargo.toml`. Publishing is up to you.
    #[schemars(regex(pattern = r"^\d+\.\d+\.\d+([-+].*)?$"))]
    pub version: String,
    /// The Rust edition of the generated crate.
    pub edition: Edition,
    /// Type of `format: date-time` and `format: date` strings. Default:
    /// `chrono`. `chrono` uses `DateTime<FixedOffset>` and `NaiveDate`. It
    /// keeps the offset a value arrived with and writes UTC as `Z`.
    /// `chrono-utc` uses `DateTime<Utc>`. It converts every value to UTC and
    /// loses the offset. `time` uses `OffsetDateTime` and `Date`, in RFC 3339.
    /// `string` keeps the raw string.
    pub datetime: DateTimeLib,
    /// Type of `format: uuid` strings: the `uuid` crate or `string`. Default: `uuid`.
    pub uuid: UuidLib,
    /// Map type for `additionalProperties` and dictionaries. Default: `btreemap`.
    pub map: MapType,
}

impl Default for RustOptions {
    fn default() -> Self {
        Self {
            crate_name: None,
            version: "0.1.0".into(),
            edition: Edition::E2024,
            datetime: DateTimeLib::Chrono,
            uuid: UuidLib::Uuid,
            map: MapType::Btreemap,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Edition {
    #[serde(rename = "2021")]
    E2021,
    #[serde(rename = "2024")]
    E2024,
}

impl Edition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::E2021 => "2021",
            Self::E2024 => "2024",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DateTimeLib {
    Chrono,
    #[serde(rename = "chrono-utc")]
    ChronoUtc,
    Time,
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UuidLib {
    Uuid,
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MapType {
    /// `std::collections::BTreeMap`. It adds no dependency and sorts keys.
    Btreemap,
    /// `indexmap::IndexMap`. It keeps the order of the JSON.
    Indexmap,
}
