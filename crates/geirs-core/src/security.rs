//! Security schemes and requirements.

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::*;

/// Identity of a [`SecurityScheme`]: its key under
/// `components.securitySchemes`.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct SchemeId(pub String);

impl SchemeId {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for SchemeId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

impl From<String> for SchemeId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl std::borrow::Borrow<str> for SchemeId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SchemeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SecurityScheme {
    /// The key under `components.securitySchemes`.
    pub id: SchemeId,
    pub name: Name,
    pub kind: SecurityKind,
    #[serde(default, skip_serializing_if = "Doc::is_empty")]
    pub doc: Doc,
    pub source: Pointer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SecurityKind {
    /// A key sent in a header, query parameter or cookie named
    /// `wire_name`, verbatim.
    ApiKey {
        wire_name: String,
        location: ApiKeyLocation,
    },
    /// `Authorization: Bearer <token>`.
    HttpBearer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bearer_format: Option<String>,
    },
    /// `Authorization: Basic <base64(user:password)>`.
    HttpBasic,
    /// Recorded for documentation; clients take a ready-made access token.
    #[serde(rename = "oauth2")]
    OAuth2 { flows: Vec<OAuthFlow> },
    /// Recorded for documentation; clients take a ready-made token.
    OpenIdConnect { url: String },
    /// TLS client certificates; configured on the HTTP client.
    MutualTls,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyLocation {
    Header,
    Query,
    Cookie,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OAuthFlow {
    /// `implicit`, `password`, `clientCredentials` or `authorizationCode`.
    pub flow: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_url: Option<String>,
    /// Scope name → description, in spec order.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub scopes: IndexMap<String, String>,
}

/// Schemes that must all be applied together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SecurityRequirement {
    /// Empty: anonymous access is allowed.
    pub schemes: Vec<SchemeUse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SchemeUse {
    /// [`SecurityScheme::id`].
    pub scheme: SchemeId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
}
