//! Project files: `go.mod`.
//!
//! Runs after the backends: every dependency they required
//! ([`Output::require_dependency`], name = module path, spec = version)
//! goes into `require`. Go has no root module file to declare packages in,
//! so the models live in the module's root package.

use geirs_plugin::{EmitCtx, Output, Result};
use serde::Serialize;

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

pub fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: GoOptions = cx.options()?;
    let view = GoModView {
        module: options.module.clone(),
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
