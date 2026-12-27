//! The static registry: every compiled-in language plugin and extension.
//!
//! **Adding a language:** depend on its crate in `Cargo.toml` and add its
//! static to [`languages`]. Model and transport backends are listed by the
//! language itself (`LanguagePlugin::model_backends`,
//! `LanguagePlugin::transport_backends`), not here.

#![forbid(unsafe_code)]

use geirs_core::Feature;
use geirs_plugin::{
    Extension, LanguagePlugin, ModelCap, Registry, Selection, TRANSPORT_NONE, template_version,
};
use serde::Serialize;

/// Every compiled-in language, sorted by id.
pub fn languages() -> Vec<&'static dyn LanguagePlugin> {
    vec![
        &geirs_lang_go::GO,
        &geirs_lang_java::JAVA,
        &geirs_lang_kotlin::KOTLIN,
        &geirs_lang_python::PYTHON,
        &geirs_lang_rust::RUST,
        &geirs_lang_swift::SWIFT,
        &geirs_lang_typescript::TYPESCRIPT,
    ]
}

/// Every compiled-in extension, sorted by id.
pub fn extensions() -> Vec<&'static dyn Extension> {
    vec![
        &geirs_lang_typescript::PINIA_COLADA,
        &geirs_lang_typescript::TANSTACK_QUERY,
    ]
}

/// The registry `geirs generate` uses.
pub fn registry() -> Registry {
    Registry {
        languages: languages(),
        extensions: extensions(),
    }
}

/// The naming option `geirs init` writes out for `language`, with its default
/// for a spec titled `title`. `None` for a language whose name `init` leaves
/// to the plugin.
pub fn naming_option(language: &str, title: &str) -> Option<(&'static str, String)> {
    match language {
        "go" => Some(("module", geirs_lang_go::project::default_module(title))),
        "python" => Some((
            "package",
            geirs_lang_python::project::default_package(title),
        )),
        "typescript" => Some((
            "package",
            geirs_lang_typescript::project::default_package(title),
        )),
        _ => None,
    }
}

/// `geirs plugins --json`: the support matrix source (stage 11 renders it).
#[derive(Debug, Clone, Serialize)]
pub struct PluginsReport {
    pub generator: String,
    pub languages: Vec<LanguageReport>,
    pub extensions: Vec<ExtensionReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LanguageReport {
    pub id: String,
    pub description: String,
    pub options_schema: serde_json::Value,
    pub templates: Vec<TemplateReport>,
    pub models: Vec<ModelReport>,
    pub transports: Vec<TransportReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TemplateReport {
    pub name: String,
    pub version: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelReport {
    pub id: String,
    pub description: String,
    pub provides: Vec<ModelCap>,
    pub supports: Vec<Feature>,
    pub options_schema: Option<serde_json::Value>,
    pub templates: Vec<TemplateReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransportReport {
    pub id: String,
    pub description: String,
    pub requires: Vec<ModelCap>,
    pub supports: Vec<Feature>,
    pub options_schema: Option<serde_json::Value>,
    pub templates: Vec<TemplateReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtensionReport {
    pub id: String,
    pub description: String,
    pub languages: Vec<String>,
    /// The schema of `[targets.extensions.<id>]`, when the extension has options.
    pub options_schema: Option<serde_json::Value>,
    pub templates: Vec<TemplateReport>,
}

fn templates(ts: &[geirs_plugin::Template]) -> Vec<TemplateReport> {
    ts.iter()
        .map(|t| TemplateReport {
            name: t.name.to_owned(),
            version: template_version(t.source).map_or(0, |(_, v)| v),
        })
        .collect()
}

/// Builds the report for a registry.
pub fn report(registry: &Registry) -> PluginsReport {
    let languages = registry
        .languages
        .iter()
        .map(|l| LanguageReport {
            id: l.id().to_owned(),
            description: l.description().to_owned(),
            options_schema: l.options_schema().to_value(),
            templates: templates(l.templates()),
            models: l
                .model_backends()
                .iter()
                .map(|m| ModelReport {
                    id: m.id().to_owned(),
                    description: m.description().to_owned(),
                    provides: m.provides().to_vec(),
                    supports: m.supports().to_vec(),
                    options_schema: m.options_schema().map(|s| s.to_value()),
                    templates: templates(m.templates()),
                })
                .collect(),
            transports: l
                .transport_backends()
                .iter()
                .map(|t| TransportReport {
                    id: t.id().to_owned(),
                    description: t.description().to_owned(),
                    requires: t.requires().to_vec(),
                    supports: t.supports().to_vec(),
                    options_schema: t.options_schema().map(|s| s.to_value()),
                    templates: templates(t.templates()),
                })
                .chain(std::iter::once(TransportReport {
                    id: TRANSPORT_NONE.to_owned(),
                    description: "No client: models only".to_owned(),
                    requires: Vec::new(),
                    supports: Vec::new(),
                    options_schema: None,
                    templates: Vec::new(),
                }))
                .collect(),
        })
        .collect();
    PluginsReport {
        generator: format!("geirs {}", geirs_plugin::GENERATOR_VERSION),
        languages,
        extensions: registry
            .extensions
            .iter()
            .map(|e| ExtensionReport {
                id: e.id().to_owned(),
                description: e.description().to_owned(),
                languages: e.languages().iter().map(|s| (*s).to_owned()).collect(),
                options_schema: e.options_schema().map(|s| s.to_value()),
                templates: templates(e.templates()),
            })
            .collect(),
    }
}

/// Every selection a registry offers (each language × model × transport,
/// `none` included). Used by the registry consistency tests.
pub fn all_selections(registry: &Registry) -> Vec<Selection<'static>> {
    let mut out = Vec::new();
    for l in &registry.languages {
        for m in l.model_backends() {
            out.push(Selection {
                language: *l,
                model: *m,
                transport: None,
            });
            for t in l.transport_backends() {
                out.push(Selection {
                    language: *l,
                    model: *m,
                    transport: Some(*t),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// Contracts every registered plugin must keep (a new plugin that breaks
    /// one fails here, not in a user's run).
    #[test]
    fn registry_is_consistent() {
        let r = registry();
        let mut ids: Vec<&str> = r.languages.iter().map(|l| l.id()).collect();
        let sorted = {
            let mut s = ids.clone();
            s.sort_unstable();
            s
        };
        assert_eq!(ids, sorted, "languages() must be sorted by id");
        ids.dedup();
        assert_eq!(ids.len(), r.languages.len(), "duplicate language id");
        let ext_ids: Vec<&str> = r.extensions.iter().map(|e| e.id()).collect();
        let mut sorted_ext = ext_ids.clone();
        sorted_ext.sort_unstable();
        sorted_ext.dedup();
        assert_eq!(
            ext_ids, sorted_ext,
            "extensions() must be sorted and unique"
        );
        for e in &r.extensions {
            for t in e.templates() {
                assert!(t.name.starts_with(&format!("{}/", e.id())), "{}", t.name);
                let (declared, v) = template_version(t.source)
                    .unwrap_or_else(|| panic!("{} has no version line", t.name));
                assert_eq!(declared, t.name, "version line names another template");
                assert!(v >= 1);
            }
            for l in &r.languages {
                if e.languages().is_empty() || e.languages().contains(&l.id()) {
                    for sel in all_selections(&r)
                        .iter()
                        .filter(|s| s.language.id() == l.id())
                    {
                        sel.options_schema()
                            .unwrap_or_else(|err| panic!("{} + {sel:?}: {err}", e.id()));
                        let mut names = std::collections::BTreeSet::new();
                        for t in sel.templates_with(&[*e]) {
                            assert!(names.insert(t.name), "duplicate template {}", t.name);
                        }
                    }
                }
            }
        }
        for sel in all_selections(&r) {
            // Options schemas merge without collisions.
            sel.options_schema()
                .unwrap_or_else(|e| panic!("{sel:?}: {e}"));
            // Templates: unique names, prefixed with the owner id, versioned.
            let mut names = std::collections::BTreeSet::new();
            for t in sel.templates() {
                assert!(
                    names.insert(t.name),
                    "{sel:?}: duplicate template {}",
                    t.name
                );
                let (declared, v) = template_version(t.source)
                    .unwrap_or_else(|| panic!("{} has no version line", t.name));
                assert_eq!(declared, t.name, "version line names another template");
                assert!(v >= 1);
            }
            for t in sel.language.templates() {
                assert!(
                    t.name.starts_with(&format!("{}/", sel.language.id())),
                    "{}",
                    t.name
                );
            }
            for t in sel.model.templates() {
                assert!(
                    t.name.starts_with(&format!("{}/", sel.model.id())),
                    "{}",
                    t.name
                );
            }
            // Model backends declare type features only; transports operation features only.
            assert!(sel.model.supports().iter().all(|f| f.is_type_feature()));
            if let Some(t) = sel.transport {
                assert_ne!(t.id(), TRANSPORT_NONE);
                assert!(t.supports().iter().all(|f| !f.is_type_feature()));
                for t in t.templates() {
                    assert!(
                        t.name
                            .starts_with(&format!("{}/", sel.transport.unwrap().id()))
                    );
                }
            }
        }
        let json = serde_json::to_value(report(&r)).unwrap();
        assert!(
            json["languages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["id"] == "rust")
        );
    }
}
