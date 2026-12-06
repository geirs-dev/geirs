//! Which security schemes the client needs, and which credentials each
//! operation accepts.

use std::collections::BTreeSet;

use geirs_core::{ApiKeyLocation, Doc, Ir, Operation, SecurityKind};

/// How a security scheme is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemeKind {
    /// `Authorization: Bearer <token>` (HTTP bearer, OAuth 2.0, OpenID
    /// Connect).
    Bearer,
    /// `Authorization: Basic ...`.
    Basic,
    /// An API key in a header, query parameter or cookie.
    ApiKey {
        location: ApiKeyLocation,
        wire_name: String,
    },
    /// Configured on the HTTP client (a client certificate); nothing to
    /// send.
    MutualTls,
}

/// A security scheme some operation uses.
#[derive(Debug, Clone)]
pub struct SchemePlan {
    pub id: String,
    pub kind: SchemeKind,
    pub doc: Doc,
    /// What the spec declares (`OAuth 2.0`, `HTTP bearer`), which
    /// [`SchemeKind`] does not tell apart.
    pub label: &'static str,
}

impl SchemePlan {
    /// The scheme for a reader: its label, or for an API key where it goes
    /// (`the `X-Key` header`); `code` marks up the key's name.
    pub fn describe(&self, code: impl Fn(&str) -> String) -> String {
        match &self.kind {
            SchemeKind::ApiKey {
                location,
                wire_name,
            } => {
                let place = match location {
                    ApiKeyLocation::Header => "header",
                    ApiKeyLocation::Query => "query parameter",
                    ApiKeyLocation::Cookie => "cookie",
                };
                format!("the {} {place}", code(wire_name))
            }
            _ => self.label.to_owned(),
        }
    }
}

/// The credentials an operation accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alternatives {
    /// The operation may also be called without credentials (a requirement
    /// is empty, or only names schemes configured on the HTTP client).
    pub anonymous: bool,
    /// The sets of scheme ids that each satisfy it, in spec order; never
    /// empty.
    pub sets: Vec<Vec<String>>,
}

/// The credential alternatives of `op` among `schemes`; `None` when the
/// client sends no credential for it. Mutual TLS is configured on the HTTP
/// client, so a requirement naming only it counts as anonymous.
pub fn alternatives(op: &Operation, schemes: &[SchemePlan]) -> Option<Alternatives> {
    let mut anonymous = false;
    let mut sets = Vec::new();
    for req in &op.security {
        let ids: Vec<String> = req
            .schemes
            .iter()
            .filter(|s| {
                schemes
                    .iter()
                    .any(|p| p.id == s.scheme.as_str() && p.kind != SchemeKind::MutualTls)
            })
            .map(|s| s.scheme.to_string())
            .collect();
        if ids.is_empty() {
            anonymous = true;
        } else {
            sets.push(ids);
        }
    }
    (!sets.is_empty()).then_some(Alternatives { anonymous, sets })
}

/// The ids of the security schemes that some operation of `ops` requires.
pub fn used_schemes<'a>(ops: impl IntoIterator<Item = &'a Operation>) -> BTreeSet<&'a str> {
    ops.into_iter()
        .flat_map(|o| o.security.iter())
        .flat_map(|r| r.schemes.iter().map(|s| s.scheme.as_str()))
        .collect()
}

/// The security schemes some operation uses, in IR order.
pub fn plan_schemes(ir: &Ir) -> Vec<SchemePlan> {
    let used = used_schemes(&ir.operations);
    ir.security_schemes
        .iter()
        .filter(|s| used.contains(s.id.as_str()))
        .map(|s| SchemePlan {
            id: s.id.to_string(),
            kind: match &s.kind {
                SecurityKind::ApiKey {
                    wire_name,
                    location,
                } => SchemeKind::ApiKey {
                    location: *location,
                    wire_name: wire_name.clone(),
                },
                SecurityKind::HttpBearer { .. }
                | SecurityKind::OAuth2 { .. }
                | SecurityKind::OpenIdConnect { .. } => SchemeKind::Bearer,
                SecurityKind::HttpBasic => SchemeKind::Basic,
                SecurityKind::MutualTls => SchemeKind::MutualTls,
            },
            doc: s.doc.clone(),
            label: match &s.kind {
                SecurityKind::ApiKey { .. } => "API key",
                SecurityKind::HttpBearer { .. } => "HTTP bearer",
                SecurityKind::OAuth2 { .. } => "OAuth 2.0",
                SecurityKind::OpenIdConnect { .. } => "OpenID Connect",
                SecurityKind::HttpBasic => "HTTP basic",
                SecurityKind::MutualTls => "mutual TLS",
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(security: serde_json::Value) -> Operation {
        serde_json::from_value(serde_json::json!({
            "id": "op", "name": {"original": "op", "words": ["op"]}, "method": "get",
            "path": {"template": "/", "segments": []}, "params": [], "responses": [],
            "security": security, "source": "#/x"
        }))
        .expect("operation")
    }

    fn scheme(id: &str, kind: SchemeKind) -> SchemePlan {
        SchemePlan {
            id: id.to_owned(),
            kind,
            doc: Doc::default(),
            label: "",
        }
    }

    fn req(ids: &[&str]) -> serde_json::Value {
        serde_json::json!({"schemes": ids.iter().map(|i| serde_json::json!({"scheme": i, "scopes": []})).collect::<Vec<_>>()})
    }

    #[test]
    fn used_schemes_are_the_required_ids() {
        let ops = [
            op(serde_json::json!([req(&["b", "a"])])),
            op(serde_json::json!([req(&[]), req(&["a"])])),
        ];
        let used: Vec<&str> = used_schemes(&ops).into_iter().collect();
        assert_eq!(used, ["a", "b"]);
        assert!(used_schemes(&ops[..0]).is_empty());
    }

    #[test]
    fn mutual_tls_only_counts_as_anonymous() {
        let schemes = [
            scheme("key", SchemeKind::Bearer),
            scheme("cert", SchemeKind::MutualTls),
        ];
        let a = alternatives(
            &op(serde_json::json!([req(&["cert"]), req(&["key", "cert"])])),
            &schemes,
        );
        assert_eq!(
            a,
            Some(Alternatives {
                anonymous: true,
                sets: vec![vec!["key".to_owned()]],
            })
        );
    }

    #[test]
    fn no_credential_is_none() {
        let schemes = [scheme("cert", SchemeKind::MutualTls)];
        assert_eq!(alternatives(&op(serde_json::json!([])), &schemes), None);
        assert_eq!(
            alternatives(&op(serde_json::json!([req(&["cert"]), req(&[])])), &schemes),
            None
        );
    }

    #[test]
    fn api_keys_say_where_they_go() {
        let s = scheme(
            "k",
            SchemeKind::ApiKey {
                location: ApiKeyLocation::Query,
                wire_name: "key".to_owned(),
            },
        );
        assert_eq!(
            s.describe(|n| format!("`{n}`")),
            "the `key` query parameter"
        );
        let mut b = scheme("b", SchemeKind::Bearer);
        b.label = "OAuth 2.0";
        assert_eq!(b.describe(|n| n.to_owned()), "OAuth 2.0");
    }
}
