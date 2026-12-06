//! Project files: `build.gradle.kts` and, for `gradle = "standalone"`,
//! `settings.gradle.kts`.
//!
//! The dependencies a backend requires ([`Output::require_dependency`], name
//! `group:artifact`, spec the version) are `api` dependencies next to
//! kotlinx-serialization-json: the `okhttp` transport's OkHttp and
//! kotlinx.coroutines appear in the client's public signatures.
//!
//! Runs after the backends. The package is the option `package`, else the
//! spec title's words in lower case plus `.client`; the Gradle project name
//! is the option `project`, else the title in kebab case plus `-client`.

use geirs_core::Name;
use geirs_plugin::{EmitCtx, Output, Result};
use serde::Serialize;

use crate::options::{Access, GradleMode, KotlinOptions};

#[derive(Serialize)]
struct BuildView {
    /// Plugin versions in the `plugins {}` block (standalone builds).
    versions: bool,
    kotlin: String,
    serialization: String,
    jvm_target: &'static str,
    java_version: &'static str,
    explicit_api: bool,
    /// `group:artifact:version` of every dependency the backends required
    /// (the transport's), sorted.
    dependencies: Vec<String>,
}

#[derive(Serialize)]
struct SettingsView {
    project: String,
}

/// The Kotlin package: option `package`, else `<title words>.client`.
pub fn package_name(cx: &EmitCtx, options: &KotlinOptions) -> String {
    options.package.clone().unwrap_or_else(|| {
        let n = Name::new(cx.ir.info.title.as_str());
        if n.words.is_empty() {
            "api.client".to_owned()
        } else {
            format!("{}.client", cx.naming().module_name(&n))
        }
    })
}

/// The source directory of the package: `src/main/kotlin/com/example/pets`.
pub fn source_dir(cx: &EmitCtx, options: &KotlinOptions) -> String {
    format!(
        "src/main/kotlin/{}",
        package_name(cx, options).replace('.', "/")
    )
}

/// The Gradle project name: option `project`, else `<title>-client`.
pub fn project_name(cx: &EmitCtx, options: &KotlinOptions) -> String {
    options.project.clone().unwrap_or_else(|| {
        let n = Name::new(cx.ir.info.title.as_str());
        if n.words.is_empty() {
            "api-client".to_owned()
        } else {
            format!("{}-client", n.kebab())
        }
    })
}

pub fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: KotlinOptions = cx.options()?;
    if options.gradle == GradleMode::None {
        return Ok(());
    }
    let (jvm_target, java_version) = options.jvm_target.gradle();
    let view = BuildView {
        versions: options.gradle == GradleMode::Standalone,
        kotlin: options.kotlin.clone(),
        serialization: options.serialization.clone(),
        jvm_target,
        java_version,
        explicit_api: options.access == Access::Public,
        dependencies: out
            .dependencies()
            .iter()
            .map(|(name, version)| format!("{name}:{version}"))
            .collect(),
    };
    out.add(
        "build.gradle.kts",
        cx.render("kotlin/build.gradle.kts.jinja", &view)?,
    )?;
    if options.gradle == GradleMode::Standalone {
        out.add(
            "settings.gradle.kts",
            cx.render(
                "kotlin/settings.gradle.kts.jinja",
                &SettingsView {
                    project: project_name(cx, &options),
                },
            )?,
        )?;
    }
    Ok(())
}
