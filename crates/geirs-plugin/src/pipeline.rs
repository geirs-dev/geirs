//! The generation pipeline.

use std::cell::RefCell;

use geirs_config::Target;
use geirs_core::{Diagnostics, Ir};
use serde_json::Value;

use crate::{
    CommentStyle, CommonOptions, EmitCtx, Extension, LanguagePlugin, ModelBackend, ModelCap,
    Output, PluginError, TRANSPORT_NONE, TemplateSet, TransportBackend, TypeOverrides,
    check_capabilities, header_lines, merged_options_schema, validate_extension_options,
    validate_options,
};

/// The compiled-in plugins (`geirs-registry` builds the real one).
#[derive(Clone, Default)]
pub struct Registry {
    pub languages: Vec<&'static dyn LanguagePlugin>,
    pub extensions: Vec<&'static dyn Extension>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field(
                "languages",
                &self.languages.iter().map(|l| l.id()).collect::<Vec<_>>(),
            )
            .field(
                "extensions",
                &self.extensions.iter().map(|e| e.id()).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Registry {
    pub fn language(&self, id: &str) -> Option<&'static dyn LanguagePlugin> {
        self.languages.iter().copied().find(|l| l.id() == id)
    }
}

/// The plugins a target selects.
#[derive(Clone, Copy)]
pub struct Selection<'r> {
    pub language: &'r dyn LanguagePlugin,
    pub model: &'r dyn ModelBackend,
    /// `None` for `transport = "none"`.
    pub transport: Option<&'r dyn TransportBackend>,
}

impl std::fmt::Debug for Selection<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Selection")
            .field("language", &self.language.id())
            .field("model", &self.model.id())
            .field("transport", &self.transport.map(|t| t.id()))
            .finish()
    }
}

impl Selection<'_> {
    /// The merged JSON Schema of this selection's options
    /// ([`CommonOptions`] + language + model + transport).
    pub fn options_schema(&self) -> Result<Value, String> {
        let mut parts = vec![
            ("common", schemars::schema_for!(CommonOptions)),
            (self.language.id(), self.language.options_schema()),
        ];
        if let Some(s) = self.model.options_schema() {
            parts.push((self.model.id(), s));
        }
        if let Some(t) = self.transport
            && let Some(s) = t.options_schema()
        {
            parts.push((t.id(), s));
        }
        merged_options_schema(&parts)
    }

    /// Every embedded template of the selection (language, model,
    /// transport), in that order.
    pub fn templates(&self) -> Vec<crate::Template> {
        self.templates_with(&[])
    }

    /// [`Self::templates`] followed by those of `extensions`.
    pub fn templates_with(&self, extensions: &[&dyn Extension]) -> Vec<crate::Template> {
        let mut v = self.language.templates().to_vec();
        v.extend_from_slice(self.model.templates());
        if let Some(t) = self.transport {
            v.extend_from_slice(t.templates());
        }
        for e in extensions {
            v.extend_from_slice(e.templates());
        }
        v
    }
}

/// Why [`generate`] did not produce output.
#[derive(Debug, thiserror::Error)]
pub enum GenerateError {
    #[error("unknown language `{id}` (available: {available})")]
    UnknownLanguage { id: String, available: String },
    #[error("language `{language}` has no model backend `{id}` (available: {available})")]
    UnknownModels {
        language: String,
        id: String,
        available: String,
    },
    #[error(
        "language `{language}` has no transport `{id}` (available: {available}, or \"none\" for models only)"
    )]
    UnknownTransport {
        language: String,
        id: String,
        available: String,
    },
    #[error("unknown extension `{0}`")]
    UnknownExtension(String),
    #[error("invalid [targets.options]:\n  {}", .0.join("\n  "))]
    Options(Vec<String>),
    /// Errors about the spec in this target's context
    /// (`E-CAPABILITY-MISSING`, `E-RENAME-UNKNOWN`, `E-TYPE-OVERRIDE-UNKNOWN`, `E-TYPE-OVERRIDE-IMPORT`, `E-NAME-COLLISION`).
    /// Includes the warnings raised before the first error.
    #[error("generation failed with {} error(s)", .0.count(geirs_core::Severity::Error))]
    Diagnostics(Diagnostics),
    #[error(transparent)]
    Plugin(#[from] PluginError),
}

/// A generated tree plus the warnings and infos raised while generating.
#[derive(Debug, Clone)]
pub struct Generated {
    pub output: Output,
    pub diagnostics: Diagnostics,
}

/// Resolves a target's `language`/`models`/`transport` ids.
pub fn select<'r>(registry: &'r Registry, target: &Target) -> Result<Selection<'r>, GenerateError> {
    let language =
        registry
            .language(&target.language)
            .ok_or_else(|| GenerateError::UnknownLanguage {
                id: target.language.clone(),
                available: registry
                    .languages
                    .iter()
                    .map(|l| l.id())
                    .collect::<Vec<_>>()
                    .join(", "),
            })?;
    let model = language
        .model_backends()
        .iter()
        .copied()
        .find(|m| m.id() == target.models)
        .ok_or_else(|| GenerateError::UnknownModels {
            language: language.id().into(),
            id: target.models.clone(),
            available: language
                .model_backends()
                .iter()
                .map(|m| m.id())
                .collect::<Vec<_>>()
                .join(", "),
        })?;
    let transport = if target.transport == TRANSPORT_NONE {
        None
    } else {
        Some(
            language
                .transport_backends()
                .iter()
                .copied()
                .find(|t| t.id() == target.transport)
                .ok_or_else(|| GenerateError::UnknownTransport {
                    language: language.id().into(),
                    id: target.transport.clone(),
                    available: language
                        .transport_backends()
                        .iter()
                        .map(|t| t.id())
                        .collect::<Vec<_>>()
                        .join(", "),
                })?,
        )
    };
    Ok(Selection {
        language,
        model,
        transport,
    })
}

/// Resolves `[targets.extensions]` against the registry and the selected
/// language, and validates each table against its extension's schema.
pub fn select_extensions(
    registry: &Registry,
    target: &Target,
    sel: &Selection<'_>,
) -> Result<Vec<&'static dyn Extension>, GenerateError> {
    let mut extensions = Vec::new();
    let mut errors = Vec::new();
    for (id, table) in &target.extensions {
        let e = registry
            .extensions
            .iter()
            .copied()
            .find(|e| e.id() == id)
            .ok_or_else(|| GenerateError::UnknownExtension(id.clone()))?;
        if !e.languages().is_empty() && !e.languages().contains(&sel.language.id()) {
            return Err(GenerateError::Options(vec![format!(
                "extension `{id}` does not support language `{}`",
                sel.language.id()
            )]));
        }
        let prefix = format!("{id}/");
        if let Some(t) = e.templates().iter().find(|t| !t.name.starts_with(&prefix)) {
            return Err(GenerateError::Plugin(PluginError::Other(format!(
                "extension `{id}` ships template `{}`, which is not under `{prefix}`",
                t.name
            ))));
        }
        if let Err(e) = validate_extension_options(id, e.options_schema().as_ref(), table) {
            errors.extend(e);
        }
        extensions.push(e);
    }
    if !errors.is_empty() {
        return Err(GenerateError::Options(errors));
    }
    Ok(extensions)
}

/// Generates one target from a normalized IR (which must have no errors).
///
/// Order:
///
/// 1. resolve plugins ([`select`]) and extensions;
/// 2. validate `[targets.options]` against the merged options schema and
///    each `[targets.extensions.<id>]` against its extension's schema;
/// 3. copy the IR through [`geirs_normalize::retarget`]: rename it with
///    `[targets.names]` (checking name collisions in every scope), drop the
///    operations the transport cannot stream, and restore the IR's
///    invariants; parse `[targets.types]`;
/// 4. capability check ([`check_capabilities`]);
/// 5. build the template set (`W-TEMPLATE-STALE` for old overrides);
/// 6. extensions' `before_models` → `model.emit_models` →
///    `transport.emit_client` → extensions' `extra_files` →
///    `language.emit_project`;
/// 7. prepend the generated-file header to every file that can hold a
///    comment ([`LanguagePlugin::comment_style`]);
/// 8. `language.format`.
///
/// Errors in steps 3–4 come back as [`GenerateError::Diagnostics`];
/// warnings from every step are in [`Generated::diagnostics`].
pub fn generate(ir: &Ir, target: &Target, registry: &Registry) -> Result<Generated, GenerateError> {
    let sel = select(registry, target)?;
    let extensions = select_extensions(registry, target, &sel)?;

    let schema = sel
        .options_schema()
        .map_err(|e| GenerateError::Options(vec![e]))?;
    let mut options = validate_options(&schema, &target.options).map_err(GenerateError::Options)?;
    CommonOptions::apply_defaults(
        &mut options,
        sel.model.provides().contains(&ModelCap::Validation),
    );

    let mut diags = Diagnostics::default();
    let unstreamable = match sel.transport {
        Some(t) => unstreamable_operations(ir, t, target.streaming, &mut diags),
        None => Vec::new(),
    };
    let edits = geirs_normalize::TargetEdits {
        names: Some(&target.names),
        drop_operations: &unstreamable,
    };
    let ir = geirs_normalize::retarget(ir, &edits, &mut diags);
    let overrides = TypeOverrides::new(&target.types, &ir, &mut diags);
    diags.extend(check_capabilities(&ir.features(), sel.model, sel.transport));
    if diags.has_errors() {
        return Err(GenerateError::Diagnostics(diags));
    }
    let templates = TemplateSet::new(
        &sel.templates_with(&extensions),
        target.templates.as_deref(),
        &mut diags,
    )?;

    let cx = EmitCtx {
        ir: &ir,
        target,
        options,
        language: sel.language,
        codec: sel.model.codec(),
        overrides,
        templates,
        extensions,
        diags: RefCell::new(diags),
    };
    let mut out = Output::new();
    for e in &cx.extensions {
        e.before_models(&cx, &mut out)?;
    }
    sel.model.emit_models(&cx, &mut out)?;
    if let Some(t) = sel.transport {
        t.emit_client(&cx, &mut out)?;
    }
    for e in &cx.extensions {
        e.extra_files(&cx, &mut out)?;
    }
    sel.language.emit_project(&cx, &mut out)?;
    add_headers(&cx, &mut out);
    sel.language.format(&cx, &mut out)?;

    let diagnostics = cx.diags.into_inner();
    if diagnostics.has_errors() {
        return Err(GenerateError::Diagnostics(diagnostics));
    }
    Ok(Generated {
        output: out,
        diagnostics,
    })
}

/// `streaming = "warn" | "skip"`: the ids of the operations whose success
/// response is a stream the transport cannot produce (`W-STREAM-UNSUPPORTED`
/// for each in `warn` mode). [`geirs_normalize::retarget`] drops them, so the
/// capability check no longer sees them. `"error"` drops nothing and leaves
/// everything to the capability check.
fn unstreamable_operations(
    ir: &Ir,
    transport: &dyn crate::TransportBackend,
    mode: geirs_config::StreamingMode,
    diags: &mut Diagnostics,
) -> Vec<geirs_core::OperationId> {
    use geirs_core::{Diagnostic, Feature, ResponseKind, diag::codes};
    if mode == geirs_config::StreamingMode::Error {
        return Vec::new();
    }
    let supported = transport.supports();
    let lacks = |kind: &ResponseKind| match kind {
        ResponseKind::EventStream { .. } => !supported.contains(&Feature::EventStreamResponse),
        ResponseKind::JsonLines { .. } => !supported.contains(&Feature::JsonLinesResponse),
        _ => false,
    };
    let mut dropped = Vec::new();
    for op in &ir.operations {
        let unsupported = op
            .responses
            .iter()
            .any(|r| r.demanded_stream().is_some_and(|c| lacks(&c.kind)));
        if !unsupported {
            continue;
        }
        if mode == geirs_config::StreamingMode::Warn {
            diags.push(
                Diagnostic::new(
                    codes::W_STREAM_UNSUPPORTED,
                    Some(&op.source),
                    format!(
                        "transport `{}` cannot stream the response of `{}`: the operation is not generated",
                        transport.id(),
                        op.id
                    ),
                )
                .with_hint("set `streaming = \"skip\"` on the target to hide this warning, or `\"error\"` to fail instead"),
            );
        }
        dropped.push(op.id.clone());
    }
    dropped
}

fn add_headers(cx: &EmitCtx, out: &mut Output) {
    let lines = header_lines();
    for (path, content) in out.files_mut() {
        let Some(CommentStyle::Line(prefix)) = cx.language.comment_style(path) else {
            continue;
        };
        let mut header = String::new();
        for l in &lines {
            header.push_str(prefix);
            header.push(' ');
            header.push_str(l);
            header.push('\n');
        }
        header.push('\n');
        content.insert_str(0, &header);
    }
}
