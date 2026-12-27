//! `[targets.options]` read by the TypeScript language (shared by every
//! TypeScript backend, since type mapping is the language's job).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Options of `language = "typescript"`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TsOptions {
    /// The npm package name (`acme-client`, `@acme/acme-client`), which
    /// importers use. Default: the spec title in kebab case plus `-client`
    /// (`Acme API` becomes `acme-api-client`).
    #[serde(default)]
    #[schemars(regex(pattern = r"^(@[a-z0-9][a-z0-9._~-]*/)?[a-z0-9][a-z0-9._~-]*$"))]
    pub package: Option<String>,
    /// Package version written to `package.json`. Publishing is up to you.
    #[serde(default = "default_version")]
    #[schemars(regex(pattern = r"^[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?$"))]
    pub version: String,
    /// Module format. `esm` is the only one (`"type": "module"`).
    #[serde(default)]
    pub module: ModuleFormat,
    /// The `target` and `lib` of `tsconfig.json`.
    #[serde(default)]
    pub target: EsTarget,
    /// Type of `format: date-time` strings. `string` (default) is the text
    /// as received. It keeps the offset, and decoding checks it against
    /// RFC 3339. `date` is a `Date`. Encoding uses `toISOString()`, so the
    /// result is in UTC.
    #[serde(default)]
    pub datetime: DateTimeMode,
}

fn default_version() -> String {
    "0.1.0".to_owned()
}

impl Default for TsOptions {
    fn default() -> Self {
        Self {
            package: None,
            version: default_version(),
            module: ModuleFormat::Esm,
            target: EsTarget::Es2022,
            datetime: DateTimeMode::String,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ModuleFormat {
    /// ES modules only.
    #[default]
    Esm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub enum EsTarget {
    #[serde(rename = "ES2020")]
    Es2020,
    #[serde(rename = "ES2021")]
    Es2021,
    #[default]
    #[serde(rename = "ES2022")]
    Es2022,
    #[serde(rename = "ES2023")]
    Es2023,
    #[serde(rename = "ES2024")]
    Es2024,
    #[serde(rename = "ESNext")]
    EsNext,
}

impl EsTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Es2020 => "ES2020",
            Self::Es2021 => "ES2021",
            Self::Es2022 => "ES2022",
            Self::Es2023 => "ES2023",
            Self::Es2024 => "ES2024",
            Self::EsNext => "ESNext",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DateTimeMode {
    /// `string`, as received.
    #[default]
    String,
    /// `Date`.
    Date,
}
