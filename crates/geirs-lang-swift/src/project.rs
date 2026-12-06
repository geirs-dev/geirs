//! Project files: `Package.swift`.
//!
//! Runs after the backends. The module name (and the package and library
//! name) is the option `package`, else the spec title in `UpperCamelCase`
//! plus `Client`.

use geirs_core::Name;
use geirs_plugin::{EmitCtx, Output, Result};
use serde::Serialize;

use crate::options::SwiftOptions;

#[derive(Serialize)]
struct PackageView {
    package: String,
    tools: String,
    language_mode: bool,
    strict_concurrency: bool,
    platforms: &'static str,
}

/// The module (and package) name: option `package`, else
/// `<Title>Client` (`Api` + `Client` when the title has no usable word).
pub fn module_name(cx: &EmitCtx, options: &SwiftOptions) -> String {
    options.package.clone().unwrap_or_else(|| {
        let n = Name::new(cx.ir.info.title.as_str());
        if n.words.is_empty() {
            "ApiClient".to_owned()
        } else {
            format!("{}Client", cx.naming().module_name(&n))
        }
    })
}

pub fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: SwiftOptions = cx.options()?;
    let major = options.swift_major();
    let view = PackageView {
        package: module_name(cx, &options),
        tools: options.swift.clone(),
        language_mode: major >= 6,
        strict_concurrency: major < 6,
        // `URLSession.data(for:)` needs the platforms of Swift concurrency's
        // Foundation support.
        platforms: if cx.target.transport == "urlsession" {
            ".macOS(.v12), .iOS(.v15), .tvOS(.v15), .watchOS(.v8)"
        } else {
            ".macOS(.v10_15), .iOS(.v13), .tvOS(.v13), .watchOS(.v6)"
        },
    };
    out.add(
        "Package.swift",
        cx.render("swift/Package.swift.jinja", &view)?,
    )?;
    Ok(())
}
