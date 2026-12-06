//! Project files: `pom.xml` (unless `build = "none"`).
//!
//! Runs after the backends. The package is the option `package`, else the
//! spec title's words in lower case plus `.client`; the Maven coordinates
//! are `group` (default: the package), `artifact` (default: the title in
//! kebab case plus `-client`) and `version`. Dependencies are those the
//! backends required (`groupId:artifactId` → version).

use geirs_core::Name;
use geirs_plugin::{EmitCtx, Output, Result};
use serde::Serialize;

use crate::options::{BuildMode, JavaOptions};

#[derive(Serialize)]
struct DependencyView {
    group: String,
    artifact: String,
    version: String,
}

#[derive(Serialize)]
struct PomView {
    header: Vec<String>,
    group: String,
    artifact: String,
    version: String,
    name: String,
    release: &'static str,
    dependencies: Vec<DependencyView>,
}

/// The Java package: option `package`, else `<title words>.client`.
pub fn package_name(cx: &EmitCtx, options: &JavaOptions) -> String {
    options.package.clone().unwrap_or_else(|| {
        let n = Name::new(cx.ir.info.title.as_str());
        if n.words.is_empty() {
            "api.client".to_owned()
        } else {
            format!("{}.client", cx.naming().module_name(&n))
        }
    })
}

/// The source directory of the package: `src/main/java/com/example/pets`.
pub fn source_dir(cx: &EmitCtx, options: &JavaOptions) -> String {
    format!(
        "src/main/java/{}",
        package_name(cx, options).replace('.', "/")
    )
}

/// The path of the source file of class `class`.
pub fn source_file(cx: &EmitCtx, options: &JavaOptions, class: &str) -> String {
    format!("{}/{class}.java", source_dir(cx, options))
}

/// The Maven `artifactId`: option `artifact`, else `<title>-client`.
pub fn artifact_name(cx: &EmitCtx, options: &JavaOptions) -> String {
    options.artifact.clone().unwrap_or_else(|| {
        let n = Name::new(cx.ir.info.title.as_str());
        if n.words.is_empty() {
            "api-client".to_owned()
        } else {
            format!("{}-client", n.kebab())
        }
    })
}

/// XML text content (`&`, `<`, `>` escaped).
fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: JavaOptions = cx.options()?;
    if options.build == BuildMode::None {
        return Ok(());
    }
    let dependencies = out
        .dependencies()
        .iter()
        .map(|(name, version)| {
            let (group, artifact) = name.split_once(':').unwrap_or((name.as_str(), ""));
            DependencyView {
                group: group.to_owned(),
                artifact: artifact.to_owned(),
                version: version.clone(),
            }
        })
        .collect();
    // XML cannot hold the pipeline's `//` header: the template writes the
    // same two lines in an XML comment (`--` cannot occur in them).
    let header = geirs_plugin::header_lines()
        .iter()
        .map(|l| l.replace("--", "- -"))
        .collect();
    let package = package_name(cx, &options);
    let view = PomView {
        header,
        group: xml(options.group.as_deref().unwrap_or(&package)),
        artifact: xml(&artifact_name(cx, &options)),
        version: xml(&options.version),
        name: xml(&format!(
            "{} {} client",
            cx.ir.info.title.replace(['\n', '\r'], " "),
            cx.ir.info.version.replace(['\n', '\r'], " ")
        )),
        release: options.java.as_str(),
        dependencies,
    };
    out.add("pom.xml", cx.render("java/pom.xml.jinja", &view)?)?;
    Ok(())
}
