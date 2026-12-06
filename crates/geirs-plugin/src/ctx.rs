//! [`EmitCtx`]: everything a plugin may read while emitting.

use std::cell::RefCell;

use crate::json_kinds::JsonKinds;
use geirs_config::{Target, TypeOverride};
use geirs_core::{
    Diagnostic, Diagnostics, Field, Ir, ObjectShape, Operation, Param, TypeDef, TypeId, TypeRef,
    UntaggedUnionDef,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::{
    CodecContract, CommonOptions, Extension, LanguagePlugin, Naming, PluginError, Result,
    TemplateSet, TypeExpr, TypeOverrides,
};

/// The emission context of one target. Built by [`crate::generate`];
/// plugins receive it by reference.
pub struct EmitCtx<'a> {
    /// This target's copy of the IR, with `[targets.names]` applied. Never
    /// has errors.
    pub ir: &'a Ir,
    /// The `[[targets]]` entry as written (paths resolved).
    pub target: &'a Target,
    pub(crate) options: Map<String, Value>,
    pub(crate) language: &'a dyn LanguagePlugin,
    pub(crate) codec: &'a dyn CodecContract,
    pub(crate) overrides: TypeOverrides,
    pub(crate) templates: TemplateSet,
    pub(crate) extensions: Vec<&'a dyn Extension>,
    pub(crate) diags: RefCell<Diagnostics>,
}

impl std::fmt::Debug for EmitCtx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmitCtx")
            .field("language", &self.language.id())
            .field("target", &self.target)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

/// Calls `f` with an [`EmitCtx`] for `target` of `language`, built as the
/// pipeline builds it but without `[targets.names]` and without user
/// templates: the target's model backend (the language's first when the id
/// is unknown), the embedded templates of the language, that model backend
/// and every transport, and the options as written. For harness generators
/// (conformance and round-trip runners) and codec tests.
///
/// # Panics
///
/// When the embedded templates do not load (a plugin bug).
pub fn with_emit_ctx<R>(
    language: &dyn LanguagePlugin,
    ir: &Ir,
    target: &Target,
    f: impl FnOnce(&EmitCtx) -> R,
) -> R {
    let models = language.model_backends();
    let model = models
        .iter()
        .find(|m| m.id() == target.models)
        .or_else(|| models.first())
        .copied();
    let Some(model) = model else {
        panic!("language `{}` has no model backend", language.id());
    };
    let options = serde_json::to_value(&target.options)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let mut d = Diagnostics::default();
    let mut templates = language.templates().to_vec();
    templates.extend_from_slice(model.templates());
    for t in language.transport_backends() {
        templates.extend_from_slice(t.templates());
    }
    let template_set = match TemplateSet::new(&templates, None, &mut d) {
        Ok(t) => t,
        Err(e) => panic!("embedded templates: {e}"),
    };
    let cx = EmitCtx::new(
        ir,
        target,
        options,
        language,
        model.codec(),
        TypeOverrides::new(&target.types, ir, &mut d),
        template_set,
        Vec::new(),
    );
    f(&cx)
}

impl<'a> EmitCtx<'a> {
    /// Builds a context directly (for unit tests of plugins and tools such
    /// as round-trip harness generators). [`crate::generate`] is the normal
    /// entry point.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ir: &'a Ir,
        target: &'a Target,
        options: Map<String, Value>,
        language: &'a dyn LanguagePlugin,
        codec: &'a dyn CodecContract,
        overrides: TypeOverrides,
        templates: TemplateSet,
        extensions: Vec<&'a dyn Extension>,
    ) -> Self {
        Self {
            ir,
            target,
            options,
            language,
            codec,
            overrides,
            templates,
            extensions,
            diags: RefCell::new(Diagnostics::default()),
        }
    }

    /// The validated `[targets.options]` table as JSON.
    pub fn options_json(&self) -> &Map<String, Value> {
        &self.options
    }

    /// Deserializes this plugin's options from the table. The table was
    /// validated against the merged schema, so unknown keys are already
    /// rejected; do **not** use `deny_unknown_fields` in `T` (other
    /// plugins' keys are in the same table). Use `#[serde(default)]` for
    /// optional keys.
    pub fn options<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(Value::Object(self.options.clone()))
            .map_err(|e| PluginError::Options(e.to_string()))
    }

    /// The table `[targets.extensions.<id>]` of extension `id`, or
    /// `T::default()` when the target does not enable it. The pipeline
    /// validated it against the extension's schema.
    pub fn extension_options<T: DeserializeOwned + Default>(&self, id: &str) -> Result<T> {
        match self.target.extensions.get(id) {
            None => Ok(T::default()),
            Some(table) => serde_json::to_value(table)
                .and_then(serde_json::from_value)
                .map_err(|e| PluginError::Options(format!("extensions.{id}: {e}"))),
        }
    }

    /// The options every target has (`validation`).
    pub fn common_options(&self) -> CommonOptions {
        self.options().unwrap_or_default()
    }

    /// The language's naming rules.
    pub fn naming(&self) -> &dyn Naming {
        self.language.naming()
    }

    /// The model backend's codec (for transports).
    pub fn codec(&self) -> &dyn CodecContract {
        self.codec
    }

    /// The type expression for `ty`: a `[targets.types]` override if one
    /// matches, else the language's [`crate::TypeMapper`].
    pub fn type_expr(&self, ty: &TypeRef) -> TypeExpr {
        if let Some(o) = self.overrides.for_type_ref(ty) {
            return TypeOverrides::to_expr(o);
        }
        self.language.type_mapper().map(self, ty)
    }

    /// The value type of a field: a pointer override on the field's
    /// `source`, else [`EmitCtx::type_expr`]. Presence and `nullable` are
    /// applied by the caller.
    pub fn field_type_expr(&self, field: &Field) -> TypeExpr {
        match self.overrides.for_pointer(&field.source) {
            Some(o) => TypeOverrides::to_expr(o),
            None => self.type_expr(&field.ty),
        }
    }

    /// Like [`EmitCtx::field_type_expr`] for a parameter.
    pub fn param_type_expr(&self, param: &Param) -> TypeExpr {
        match self.overrides.for_pointer(&param.source) {
            Some(o) => TypeOverrides::to_expr(o),
            None => self.type_expr(&param.ty),
        }
    }

    /// The override replacing named type `id`. When set, the model backend
    /// must not emit `id`.
    pub fn type_override(&self, id: &TypeId) -> Option<&TypeOverride> {
        self.overrides.for_type(id)
    }

    /// `true` when `ty` or any type nested in it is replaced by a
    /// `[targets.types]` override.
    pub fn is_overridden(&self, ty: &TypeRef) -> bool {
        let mut found = false;
        geirs_core::walk_type_ref(ty, &mut |r, _| {
            if self.overrides.for_type_ref(r).is_some() {
                found = true;
            }
        });
        found
    }

    /// `true` when `[targets.types]` replaces `ty` itself: a named type or a
    /// primitive format. Unlike [`Self::is_overridden`], a type that only
    /// holds a replaced type is not replaced.
    pub fn replaces(&self, ty: &TypeRef) -> bool {
        self.overrides.for_type_ref(ty).is_some()
    }

    /// The object shapes of each variant of an untagged union, which decide
    /// the variant that best-fit decoding tries first (ADR `normalize-union-classification`). `None` when
    /// at most one variant can be an object. A variant that this target
    /// replaces knows every key and needs none, in every language.
    pub fn variant_shapes(&self, u: &UntaggedUnionDef) -> Option<Vec<Vec<ObjectShape>>> {
        geirs_core::variant_shapes(self.ir, u, &|t| self.replaces(t))
    }

    /// The decode plan of an untagged union ([`crate::untagged`]): each
    /// variant's JSON kinds and shapes, and whether the keys decide the
    /// order. A type this target replaces is any kind, knows every key and
    /// needs none, in every language.
    pub fn untagged_plan(
        &self,
        u: &UntaggedUnionDef,
        options: &crate::untagged::PlanOptions,
    ) -> crate::untagged::UntaggedPlan {
        crate::untagged::untagged_plan(
            self.ir,
            u,
            &|t| self.replaces(t),
            &|t| self.is_overridden(t),
            options,
        )
    }

    /// The JSON kinds a value of `ty` can have ([`crate::json_kinds`]).
    /// `binary` is how the model backend writes raw binary data in JSON.
    pub fn json_kinds(&self, ty: &TypeRef, binary: JsonKinds) -> JsonKinds {
        crate::json_kinds::json_kinds(self.ir, ty, binary, &|t| self.is_overridden(t))
    }

    /// `true` when a pointer override applies to this field (the backend
    /// must then not assume anything about the value type, e.g. skip
    /// per-format serde helpers).
    pub fn has_pointer_override(&self, pointer: &str) -> bool {
        self.overrides.for_pointer(pointer).is_some()
    }

    /// Renders a template with a view model.
    pub fn render(&self, template: &str, view: &impl Serialize) -> Result<String> {
        self.templates.render(template, view)
    }

    /// Records a diagnostic (warnings and infos are printed; an error fails
    /// the run after emission).
    pub fn emit(&self, d: Diagnostic) {
        self.diags.borrow_mut().push(d);
    }

    pub fn warn(&self, code: &str, pointer: Option<&str>, message: impl Into<String>) {
        self.emit(Diagnostic::new(code, pointer, message));
    }

    /// Code from every enabled extension's `after_type` hook, concatenated
    /// (empty when none). Model backends append it after the type.
    pub fn after_type(&self, id: &TypeId, def: &TypeDef) -> Result<String> {
        let mut out = String::new();
        for e in &self.extensions {
            if let Some(code) = e.after_type(self, id, def)? {
                out.push_str(&code);
            }
        }
        Ok(out)
    }

    /// Code from every enabled extension's `after_operation` hook.
    pub fn after_operation(&self, op: &Operation) -> Result<String> {
        let mut out = String::new();
        for e in &self.extensions {
            if let Some(code) = e.after_operation(self, op)? {
                out.push_str(&code);
            }
        }
        Ok(out)
    }

    /// Diagnostics recorded so far.
    pub fn diagnostics(&self) -> Diagnostics {
        self.diags.borrow().clone()
    }
}
