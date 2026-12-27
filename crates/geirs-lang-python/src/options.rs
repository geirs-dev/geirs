//! `[targets.options]` read by the Python language (shared by every Python
//! backend, since type mapping is the language's job).

use geirs_plugin::{EmitCtx, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Options of `language = "python"`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PythonOptions {
    /// Importable name of the generated package (`src/<package>/`). Default:
    /// the spec title in snake case plus `_client` (`Acme API` becomes
    /// `acme_api_client`). The distribution name in `pyproject.toml` is the
    /// same name with `_` replaced by `-`.
    #[schemars(regex(pattern = r"^[A-Za-z_][A-Za-z0-9_]*$"))]
    pub package: Option<String>,
    /// Version written to `pyproject.toml`. Publishing is up to you.
    #[schemars(regex(pattern = r"^\d+\.\d+\.\d+([-+.].*)?$"))]
    pub version: String,
    /// Minimum Python version of the generated package. Python 3.10 reached
    /// its end of life in October 2026, so the oldest is `3.11`.
    pub python: PythonVersion,
    /// Type of `format: date-time` strings. `datetime` is a timezone-aware
    /// `datetime.datetime`. It keeps the offset a value was sent with and
    /// rejects values without one. `string` is `str`. `format: date` maps to
    /// `datetime.date` or `str` the same way.
    pub datetime: DateTimeLib,
    /// Type of `format: uuid` strings: `uuid.UUID` or `str`.
    pub uuid: UuidLib,
}

impl Default for PythonOptions {
    fn default() -> Self {
        Self {
            package: None,
            version: "0.1.0".into(),
            python: PythonVersion::V311,
            datetime: DateTimeLib::Datetime,
            uuid: UuidLib::Uuid,
        }
    }
}

impl PythonOptions {
    /// The options of the target in `cx`.
    pub fn resolve(cx: &EmitCtx) -> Result<Self> {
        cx.options()
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub enum PythonVersion {
    #[serde(rename = "3.11")]
    V311,
    #[serde(rename = "3.12")]
    V312,
    #[serde(rename = "3.13")]
    V313,
}

impl PythonVersion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V311 => "3.11",
            Self::V312 => "3.12",
            Self::V313 => "3.13",
        }
    }

    /// ruff's `target-version` (`py311`).
    pub fn ruff_target(self) -> &'static str {
        match self {
            Self::V311 => "py311",
            Self::V312 => "py312",
            Self::V313 => "py313",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DateTimeLib {
    Datetime,
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UuidLib {
    Uuid,
    String,
}
