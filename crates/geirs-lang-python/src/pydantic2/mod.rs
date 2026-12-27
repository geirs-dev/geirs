//! The `pydantic2` model backend (pydantic v2).
//!
//! Every IR type becomes code in one module of `src/<package>/models/` (a unit of
//! the split plan, see [`crate::units`]); the helpers the
//! models use go to `src/<package>/_model_runtime.py` (only the parts used). Rust
//! code here builds **view models** (names, type expressions, finished
//! lines); the templates in `templates/pydantic2/` lay them out.
//!
//! # Mapping
//!
//! | IR | Python |
//! |---|---|
//! | struct | `class X(pydantic.BaseModel)` with `populate_by_name=True`; unknown properties are ignored (`extra="ignore"`), kept only when the schema has `additional` (`extra="allow"`) |
//! | form-only struct with a bytes field | `@dataclasses.dataclass(kw_only=True)`, bytes as `_model_runtime.FileInput` |
//! | enum | `class X(StrEnum)` / `enum.IntEnum`; open enums derive from `_model_runtime.OpenStrEnum` / `OpenIntEnum` (`_missing_` makes and caches a pseudo-member) |
//! | tagged union | one model per variant (see below) and `X: TypeAlias = Annotated[A \| B, …]` |
//! | untagged union | `X: TypeAlias = A \| B` (pydantic's smart mode); several object members: `Annotated[Annotated[A, _model_runtime.Member(…)] \| …, _model_runtime.BestFit()]` (the best fit, ADR `normalize-union-classification`) |
//! | alias | `X: TypeAlias = <type>` |
//!
//! # Tagged unions
//!
//! Every variant is a model with a `Literal` tag field that defaults to its
//! tag (and always counts as set, so `exclude_unset` never drops it).
//!
//! | Style | Variant model | Union alias |
//! |---|---|---|
//! | internal, struct payload | a subclass of the payload that adds the tag field, named `<Union><Variant>` (`<Union><Variant>Variant` when that name is taken, as it is by a hoisted payload: the payload class itself must stay tag-free, its round-trip cases say so). When several unions use one payload with the same tag and value, they share one such class, named after the component the payload was copied from and written next to the payload | closed: `Annotated[A \| B, Field(discriminator="<tag>")]`; open: `Annotated[Annotated[A, Tag("a")] \| …, Discriminator(_model_runtime.TagDiscriminator(…))]` plus `<Union>Unknown` (`extra="allow"`, tag kept) |
//! | internal, unit | `<Union><Variant>` with only the tag | as above |
//! | internal, nested union | wrapper `<Union><Variant>`: the tag and one field holding the inner union; the wire form is flat (`_model_runtime.nest` / `flatten`) | as above |
//! | adjacent | `<Union><Variant>` with the tag and the content field | as internal |
//! | external, payload | `<Union><Variant>` with one field named after the key | `Annotated[… \| …, Discriminator(_model_runtime.ExternalDiscriminator(…))]`; open adds `<Union>Unknown` (`RootModel[Any]`) |
//! | external, unit | `Literal["Name"]` (no model) | same |
//!
//! # Nullable matrix (`docs/ir.md` §6)
//!
//! | presence | nullable | Python | notes |
//! |---|---|---|---|
//! | required | no | `x: T` | |
//! | required | yes | `x: T \| None` | no default; `None` encodes as `null` |
//! | optional | no | `x: T \| None = None` | absent stays absent |
//! | optional | yes | `x: T \| None = None` | absent ≠ `null` through `model_fields_set` |
//!
//! Encoding always uses `by_alias=True, exclude_unset=True`; read-only
//! fields are `Field(exclude=True)`.
//!
//! # Order
//!
//! Python needs a name defined before an expression uses it, so
//! each module of `models/` has sections: enums, models (structs), union variants, then
//! aliases and union aliases (dependencies first), then `model_rebuild()`
//! for every model of the module.

pub mod codec;
pub(crate) mod items;
mod validate;

use std::cell::RefCell;
use std::collections::BTreeSet;

use geirs_core::{TypeId, TypeKind, TypeRef};
use geirs_plugin::{EmitCtx, ModelBackend, ModelCap, Output, Result, Template};
use serde::Serialize;

use crate::model_plan::Plan;
pub use codec::PydanticCodec;

use crate::docs;
use crate::imports::{TYPING_EXTENSIONS_REQUIREMENT, for_unit, group_imports_of, names_in_strings};
use crate::options::PythonOptions;
use crate::units::{Layout, Unit, index_view, layout, sibling_imports};

/// The `pydantic2` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pydantic2Backend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "pydantic2/models.py.jinja",
        source: include_str!("../../templates/pydantic2/models.py.jinja"),
    },
    Template {
        name: "pydantic2/models_index.py.jinja",
        source: include_str!("../../templates/pydantic2/models_index.py.jinja"),
    },
    Template {
        name: "pydantic2/class.py.jinja",
        source: include_str!("../../templates/pydantic2/class.py.jinja"),
    },
    Template {
        name: "pydantic2/struct.py.jinja",
        source: include_str!("../../templates/pydantic2/struct.py.jinja"),
    },
    Template {
        name: "pydantic2/_macros.py.jinja",
        source: include_str!("../../templates/pydantic2/_macros.py.jinja"),
    },
    Template {
        name: "pydantic2/enum.py.jinja",
        source: include_str!("../../templates/pydantic2/enum.py.jinja"),
    },
    Template {
        name: "pydantic2/alias.py.jinja",
        source: include_str!("../../templates/pydantic2/alias.py.jinja"),
    },
    Template {
        name: "pydantic2/_model_runtime.py.jinja",
        source: include_str!("../../templates/pydantic2/_model_runtime.py.jinja"),
    },
];

/// `pydantic>=2.10,<3`.
pub const PYDANTIC_REQUIREMENT: &str = "pydantic>=2.10,<3";

impl ModelBackend for Pydantic2Backend {
    fn id(&self) -> &'static str {
        "pydantic2"
    }

    fn description(&self) -> &'static str {
        "pydantic v2 models with StrEnum enums, discriminated unions, and open enums and unions"
    }

    fn provides(&self) -> &'static [ModelCap] {
        &[
            ModelCap::JsonCodec,
            ModelCap::TextCodec,
            ModelCap::FormModels,
            ModelCap::TriStateNull,
            ModelCap::OpenEnums,
            ModelCap::Validation,
        ]
    }

    fn supports(&self) -> &'static [geirs_core::Feature] {
        // Every type feature of IR v1.
        static ALL: std::sync::LazyLock<Vec<geirs_core::Feature>> =
            std::sync::LazyLock::new(|| {
                geirs_core::Feature::ALL
                    .iter()
                    .copied()
                    .filter(|f| f.is_type_feature())
                    .collect()
            });
        &ALL
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_models(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        Gen::new(cx)?.emit(out)
    }

    fn codec(&self) -> &dyn geirs_plugin::CodecContract {
        &PydanticCodec
    }
}

/// Which optional runtime parts the models use.
#[derive(Debug, Default)]
pub(crate) struct Flags {
    open_str: bool,
    open_int: bool,
    file: bool,
    tag: bool,
    external: bool,
    nested: bool,
    pattern: bool,
    unique: bool,
    best_fit: bool,
    /// The module being written refers to `_model_runtime`.
    runtime: bool,
}

impl Flags {
    pub(crate) fn merge(&mut self, o: &Flags) {
        self.open_str |= o.open_str;
        self.open_int |= o.open_int;
        self.file |= o.file;
        self.tag |= o.tag;
        self.external |= o.external;
        self.nested |= o.nested;
        self.pattern |= o.pattern;
        self.unique |= o.unique;
        self.best_fit |= o.best_fit;
    }
}

pub(crate) struct Gen<'a> {
    pub(crate) cx: &'a EmitCtx<'a>,
    package: String,
    plan: Plan,
    /// `validation = "on"`.
    validation: bool,
    imports: RefCell<BTreeSet<String>>,
    flags: RefCell<Flags>,
    rebuilds: RefCell<Vec<String>>,
    /// The types of the module being written.
    unit: RefCell<BTreeSet<TypeId>>,
    /// The type expressions the module being written has as strings.
    strings: RefCell<Vec<String>>,
}

#[derive(Serialize)]
struct ModelsView {
    pragmas: Vec<String>,
    doc: Vec<String>,
    imports: Vec<String>,
    alias_scope: Vec<String>,
    items: Vec<String>,
    rebuilds: Vec<String>,
}

impl<'a> Gen<'a> {
    pub(crate) fn new(cx: &'a EmitCtx<'a>) -> Result<Self> {
        let opts = PythonOptions::resolve(cx)?;
        let package = crate::project::package_name(cx, &opts);
        Ok(Self {
            cx,
            package,
            plan: Plan::new(cx, &[]),
            validation: cx.common_options().validation == geirs_plugin::Validation::On,
            imports: RefCell::new(BTreeSet::new()),
            flags: RefCell::new(Flags::default()),
            rebuilds: RefCell::new(Vec::new()),
            unit: RefCell::new(BTreeSet::new()),
            strings: RefCell::new(Vec::new()),
        })
    }

    pub(crate) fn naming(&self) -> &dyn geirs_plugin::Naming {
        self.cx.naming()
    }

    /// Records an import line the module being written needs.
    pub(crate) fn need(&self, line: &str) {
        self.imports.borrow_mut().insert(line.to_owned());
    }

    fn need_all(&self, lines: &[String]) {
        for l in lines {
            // Types of this module need no import.
            if !l.starts_with("from .models import") {
                self.need(l);
            }
        }
    }

    pub(crate) fn runtime(&self) {
        self.flags.borrow_mut().runtime = true;
    }

    /// The type expression for `ty`, recording its imports.
    pub(crate) fn ty(&self, ty: &TypeRef) -> String {
        let e = self.cx.type_expr(ty);
        self.need_all(&e.imports);
        e.code.to_string()
    }

    /// The value type of a field (honors pointer overrides).
    pub(crate) fn field_ty(&self, field: &geirs_core::Field) -> String {
        let e = self.cx.field_type_expr(field);
        self.need_all(&e.imports);
        e.code.to_string()
    }

    pub(crate) fn type_name(&self, id: &TypeId) -> String {
        self.plan.name_of(id)
    }

    pub(crate) fn lit(&self, s: &str) -> String {
        self.naming().string_literal(s)
    }

    pub(crate) fn flags(&self) -> std::cell::RefMut<'_, Flags> {
        self.flags.borrow_mut()
    }

    pub(crate) fn rebuild(&self, class: &str) {
        self.rebuilds.borrow_mut().push(class.to_owned());
    }

    fn here(&self, id: &TypeId) -> bool {
        self.unit.borrow().contains(id)
    }

    fn emit(&self, out: &mut Output) -> Result<()> {
        let cx = self.cx;
        let layout = layout(cx);
        let dir = format!("src/{}", self.package);
        let mut defined = Vec::new();
        let mut all_flags = Flags::default();
        for unit in &layout.units {
            *self.unit.borrow_mut() = unit.ids.iter().cloned().collect();
            self.strings.borrow_mut().clear();
            self.imports.borrow_mut().clear();
            self.rebuilds.borrow_mut().clear();
            *self.flags.borrow_mut() = Flags::default();
            let module = self.emit_unit(&layout, unit)?;
            all_flags.merge(&self.flags.borrow());
            out.add(format!("{dir}/models/{}.py", unit.stem), module)?;
            defined.push((unit.stem.clone(), self.defined_names(unit)));
        }
        let doc = docs::docstring(&[
            format!("Models of {} {}.", cx.ir.info.title, cx.ir.info.version),
            String::new(),
            "Every name is imported from its module on first use.".to_owned(),
        ]);
        out.add(
            format!("{dir}/models/__init__.py"),
            cx.render(
                "pydantic2/models_index.py.jinja",
                &index_view(doc, &defined, cx.ir.types.values().any(|d| d.deprecated)),
            )?,
        )?;
        let flags = all_flags;
        let runtime = cx.render(
            "pydantic2/_model_runtime.py.jinja",
            &serde_json::json!({
                "open_str": flags.open_str,
                "open_int": flags.open_int,
                "file": flags.file,
                "tag": flags.tag,
                "external": flags.external,
                "nested": flags.nested,
                "pattern": flags.pattern,
                "unique": flags.unique,
                "best_fit": flags.best_fit,
            }),
        )?;
        out.require_dependency("pydantic", PYDANTIC_REQUIREMENT)?;
        out.require_dependency("typing-extensions", TYPING_EXTENSIONS_REQUIREMENT)?;
        out.add(format!("{dir}/_model_runtime.py"), runtime)?;
        Ok(())
    }

    /// The public names the module of `unit` defines.
    fn defined_names(&self, unit: &Unit) -> Vec<String> {
        let mut names = Vec::new();
        for id in &unit.ids {
            names.extend(self.plan.names_with_variants(id));
            if let Some(u) = self.plan.union(id) {
                names.extend(u.variants.iter().filter_map(|v| v.own_class().cloned()));
                names.extend(u.unknown.clone());
            }
        }
        names
    }

    fn emit_unit(&self, layout: &Layout, unit: &Unit) -> Result<String> {
        let cx = self.cx;
        let mut items = Vec::new();
        // Enums, then structs, then union variants, then aliases.
        for (id, def) in &cx.ir.types {
            if self.here(id)
                && let TypeKind::Enum(e) = &def.kind
            {
                items.push(self.enum_item(def, e)?);
            }
        }
        for (id, def) in &cx.ir.types {
            if self.here(id)
                && let TypeKind::Struct(s) = &def.kind
            {
                items.push(self.struct_item(id, def, s)?);
            }
        }
        for (id, def) in &cx.ir.types {
            if self.here(id) {
                items.extend(self.shared_variant_classes(id, def)?);
            }
        }
        for (id, def) in &cx.ir.types {
            if self.here(id)
                && let TypeKind::TaggedUnion(u) = &def.kind
            {
                items.extend(self.union_classes(id, u)?);
            }
        }
        items.extend(self.alias_items()?);
        // Extension code appended after each type, in IR order.
        let mut after = Vec::new();
        for (id, def) in &cx.ir.types {
            if !self.here(id) {
                continue;
            }
            let code = cx.after_type(id, def)?;
            if !code.is_empty() {
                after.push(code);
            }
        }
        items.extend(after);

        for o in cx.target.types.values() {
            self.need_all(&o.import.to_vec());
        }
        let body = items.join("\n");
        let names_of = |id: &TypeId| self.plan.names_with_variants(id);
        for line in sibling_imports(layout, cx.ir, unit, &body, &names_of) {
            self.need(&line);
        }
        let doc = docs::docstring(&[format!(
            "Models of {} {}, module `{}`.",
            cx.ir.info.title, cx.ir.info.version, unit.stem
        )]);
        let pragmas = if cx.ir.types.values().any(|d| d.deprecated) {
            vec![
                "# Deprecated schemas are marked with `typing_extensions.deprecated`; the generated code".to_owned(),
                "# itself refers to them, which is not a reason to warn.".to_owned(),
                "# pyright: reportDeprecated=false".to_owned(),
            ]
        } else {
            Vec::new()
        };
        if self.flags.borrow().runtime {
            self.need("from . import _model_runtime");
        }
        let lines = for_unit(&self.imports.borrow(), &self.package, &body);
        let alias_scope = names_in_strings(&lines, &self.strings.borrow());
        let imports = group_imports_of(&lines, Some(&self.package));
        cx.render(
            "pydantic2/models.py.jinja",
            &ModelsView {
                pragmas,
                doc,
                imports,
                alias_scope,
                items,
                rebuilds: self.rebuilds.borrow().clone(),
            },
        )
    }
}
