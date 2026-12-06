//! `[targets.options]` read by the Go language (shared by every Go backend,
//! since type mapping is the language's job).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::naming::package_ident;

/// Options of `language = "go"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoOptions {
    /// The module path in `go.mod` (`github.com/acme/acme-go`). Required.
    /// Go has no publish step, so the import path identifies the package.
    #[schemars(regex(pattern = r"^[A-Za-z0-9][A-Za-z0-9._~/-]*$"))]
    pub module: String,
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
            module: String::new(),
            package: None,
            go: default_go(),
            nullable: NullableStrategy::Pointer,
            uuid: UuidLib::String,
        }
    }
}

impl GoOptions {
    /// The package name: option `package`, else derived from `module`.
    pub fn package_name(&self) -> String {
        if let Some(p) = &self.package {
            return p.clone();
        }
        let mut segments: Vec<&str> = self.module.split('/').filter(|s| !s.is_empty()).collect();
        // `example.com/x/foo/v2` is package `foo`.
        if segments.len() > 1
            && segments.last().is_some_and(|s| {
                s.len() > 1 && s.starts_with('v') && s[1..].chars().all(|c| c.is_ascii_digit())
            })
        {
            segments.pop();
        }
        package_ident(segments.last().copied().unwrap_or("client"))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn with_module(m: &str) -> GoOptions {
        GoOptions {
            module: m.to_owned(),
            ..GoOptions::default()
        }
    }

    #[test]
    fn package_defaults() {
        assert_eq!(
            with_module("github.com/acmehq/acme-go").package_name(),
            "acmego"
        );
        assert_eq!(with_module("example.com/foo/v2").package_name(), "foo");
        assert_eq!(with_module("example.com/v").package_name(), "v");
        assert_eq!(with_module("client").package_name(), "client");
        let mut o = with_module("example.com/x");
        o.package = Some("api".into());
        assert_eq!(o.package_name(), "api");
    }
}
