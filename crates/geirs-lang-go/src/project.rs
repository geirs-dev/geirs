//! Project files: `go.mod`.
//!
//! Runs after the backends: every dependency they required
//! ([`Output::require_dependency`], name = module path, spec = version)
//! goes into `require`. Go has no root module file to declare packages in,
//! so the models live in the module's root package.

use geirs_plugin::{EmitCtx, Output, Result, client_name};
use serde::Serialize;

use crate::naming::package_ident;
use crate::options::GoOptions;

#[derive(Serialize)]
struct GoModView {
    module: String,
    go: String,
    requires: Vec<RequireView>,
}

#[derive(Serialize)]
struct RequireView {
    name: String,
    version: String,
}

/// The default of the option `module` for a spec titled `title`.
pub fn default_module(title: &str) -> String {
    client_name(title).kebab()
}

/// The module path: option `module`, else [`default_module`].
pub fn module_path(cx: &EmitCtx, options: &GoOptions) -> String {
    options
        .module
        .clone()
        .unwrap_or_else(|| default_module(&cx.ir.info.title))
}

/// The package name: option `package`, else derived from the module path.
pub fn package_name(cx: &EmitCtx, options: &GoOptions) -> String {
    options
        .package
        .clone()
        .unwrap_or_else(|| package_of(&module_path(cx, options)))
}

fn package_of(module: &str) -> String {
    let mut segments: Vec<&str> = module.split('/').filter(|s| !s.is_empty()).collect();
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

pub fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: GoOptions = cx.options()?;
    let view = GoModView {
        module: module_path(cx, &options),
        go: options.go.clone(),
        requires: out
            .dependencies()
            .iter()
            .map(|(name, version)| RequireView {
                name: name.clone(),
                version: version.clone(),
            })
            .collect(),
    };
    out.add("go.mod", cx.render("go/go.mod.jinja", &view)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_defaults() {
        assert_eq!(package_of("github.com/acmehq/acme-go"), "acmego");
        assert_eq!(package_of("example.com/foo/v2"), "foo");
        assert_eq!(package_of("example.com/v"), "v");
        assert_eq!(package_of("client"), "client");
        assert_eq!(package_of("2-checkout-client"), "v2checkoutclient");
    }
}
