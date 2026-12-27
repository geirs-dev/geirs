//! `[targets.options]` read by the Go language (shared by every Go backend,
//! since type mapping is the language's job).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Options of `language = "go"`. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoOptions {
    /// The module path in `go.mod` (`github.com/acme/acme-go`). Default: the
    /// spec title in kebab case plus `-client` (`Acme API` becomes
    /// `acme-api-client`). The default builds through a `replace` directive.
    /// `go get` needs the path of the repository that holds the module.
    #[serde(default)]
    #[schemars(regex(pattern = r"^[A-Za-z0-9][A-Za-z0-9._~/-]*$"))]
    pub module: Option<String>,
    /// The package name. Default: the last element of `module`, without a
    /// trailing `/vN`, in lowercase and without separators.
    #[serde(default)]
    #[schemars(regex(pattern = r"^[a-z][a-z0-9_]*$"))]
    pub package: Option<String>,
    /// The `go` directive in `go.mod`. The minimum is 1.27, because the
    /// generated code uses `encoding/json/v2`. Default: `1.27`.
    #[serde(default = "default_go")]
    #[schemars(regex(pattern = r"^1\.(2[7-9]|[3-9][0-9])(\.[0-9]+)?$"))]
    pub go: String,
    /// How an optional and nullable field tells "absent" from `null`.
    /// `pointer` uses `*T` with `omitzero`. Absent and `null` both become
    /// `nil`. `generic` uses `Nullable[T]`, which keeps absent, `null` and a
    /// value apart. Default: `pointer`.
    #[serde(default)]
    pub nullable: NullableStrategy,
    /// Type of `format: uuid` strings: `string`, or `google` for
    /// `github.com/google/uuid`. With `google`, run `go mod tidy` to fetch
    /// the module. Default: `string`.
    #[serde(default)]
    pub uuid: UuidLib,
}

fn default_go() -> String {
    "1.27".to_owned()
}

impl Default for GoOptions {
    fn default() -> Self {
        Self {
            module: None,
            package: None,
            go: default_go(),
            nullable: NullableStrategy::Pointer,
            uuid: UuidLib::String,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NullableStrategy {
    /// `*T` with `omitzero`. Absent and `null` both become `nil`.
    #[default]
    Pointer,
    /// `Nullable[T]`. Absent, `null` and a value stay apart.
    Generic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UuidLib {
    /// `string`.
    #[default]
    String,
    /// `uuid.UUID` from `github.com/google/uuid`.
    Google,
}
