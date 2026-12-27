//! The `dataclasses` model backend: standard-library dataclasses with
//! generated JSON codecs, no third-party dependency.
//!
//! Every IR type becomes code in one module of `src/<package>/models/` (a unit of
//! the split plan, see [`crate::units`]); the codec
//! helpers the models use are in `src/<package>/_model_runtime.py` (the `json`
//! module only), and `src/<package>/codec.py` re-exports the names users
//! need (`UNSET`, `Unset`, `DecodeError`, `decode_json`, `encode_json`, and
//! `FileUpload`, `ValidationError`, `validate` when they exist) through an
//! explicit `__all__`. Rust code here builds **view models** (names, type
//! expressions, finished lines); the templates in `templates/dataclasses/`
//! lay them out.
//!
//! # Mapping
//!
//! | IR | Python |
//! |---|---|
//! | struct | `@dataclasses.dataclass(slots=True, kw_only=True) class X` with `from_json_value(value, path="$")` (a classmethod) and `to_json_value()`; unknown properties are ignored, kept in a typed `additional_properties: dict[str, T]` field when the schema has `additional` |
//! | form-only struct with a bytes field | a dataclass without codec, bytes as `_model_runtime.FileInput` |
//! | enum | `class X(_model_runtime.StrEnum)` / `enum.IntEnum`; open enums derive from `_model_runtime.OpenStrEnum` / `OpenIntEnum` (`_missing_` makes and caches a pseudo-member named `UNKNOWN`) |
//! | tagged union | one class per variant (see below), `X: typing.TypeAlias = A \| B \| …` and `decode_x(value, path="$")` |
//! | untagged union | `X: typing.TypeAlias = A \| B` and `decode_x`: the members are tried by how many of the object's keys they know, equal ones in declaration order (only in declaration order when at most one member can be an object), each only on the JSON kinds it accepts; the first that decodes wins |
//! | alias | `X: typing.TypeAlias = <type>` and `decode_x` |
//! | `[targets.types]` override | the given type: decoded with `T(value)`, encoded with `str(value)` (or its `to_json_value()`) |
//!
//! Decoding is strict about JSON types (a string is not an integer, an
//! integer-valued float is) and raises `codec.DecodeError` (a
//! `ValueError`) with the path of the value: `$.pets[2].id: expected an
//! integer, got a string`. Encoding (`_model_runtime.to_json`, `encode_json`)
//! needs no type: every model has `to_json_value()`.
//!
//! # Nullable matrix (`docs/ir.md` §6)
//!
//! | presence | nullable | Python | wire |
//! |---|---|---|---|
//! | required | no | `x: T` | always present |
//! | required | yes | `x: T \| None` (no default) | `None` is `null`; an absent value is a decode error (as `pydantic2`) |
//! | optional | no | `x: T \| None = None` | `None` is absent (a `null` decodes as `None`) |
//! | optional | yes | `x: T \| _model_runtime.Unset \| None = _model_runtime.UNSET` | `UNSET` is absent, `None` is `null` |
//!
//! Read-only fields are decoded and never encoded.
//!
//! # Tagged unions
//!
//! Variant classes are named like `pydantic2`'s (`<Union><Variant>`, or
//! `<Union><Variant>Variant` when the name is taken, and shared between
//! unions the same way). The tag is a field
//! `typing.Literal["v"]` that is not an `__init__` argument (so `match` and
//! type checkers can narrow on it).
//!
//! | Style | Variant class | Wire |
//! |---|---|---|
//! | internal, struct payload | subclass of the payload adding the tag | `{"<tag>": "v", …fields}` |
//! | internal / adjacent, unit | the tag only | `{"<tag>": "v"}` |
//! | internal, nested union | the tag and `value: <Inner>` | the inner union's properties beside the outer tag |
//! | adjacent | the tag and the content field | `{"<tag>": "v", "<content>": …}` |
//! | external, payload | one field named after the key | `{"Key": …}` |
//! | external, unit | no class: `typing.Literal["Key"]` in the alias | `"Key"` |
//! | open union | `<Union>Unknown`: the tag (`str`) and the other properties (internal, adjacent) or the whole value (external) | written back unchanged |
//!
//! # Order
//!
//! Each module of `models/`: enums, structs, union variants, aliases and union aliases
//! (dependencies first: their right-hand side is evaluated at import), then
//! the `decode_*` functions. Class annotations are strings (`from
//! __future__ import annotations`), so classes may refer to each other in
//! any order.

pub mod codec;
mod items;
pub(crate) mod plan;
mod validate;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use geirs_core::{TypeId, TypeKind, TypeRef, UntaggedUnionDef};
use geirs_plugin::untagged::{PlanOptions, UntaggedPlan};
use geirs_plugin::{EmitCtx, ModelBackend, ModelCap, Output, Result, Template};
use serde::Serialize;

pub use codec::DataclassesCodec;
use codec::{Decoders, Needs};
use plan::DcPlan;

use crate::docs;
use crate::imports::{for_unit, group_imports_of, names_in_strings};
use crate::options::{PythonOptions, PythonVersion};
use crate::units::{Layout, Unit, index_view, layout, mentions, sibling_imports};

/// The backend id (`models = "dataclasses"`).
pub const ID: &str = "dataclasses";

/// The `dataclasses` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct DataclassesBackend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "dataclasses/models.py.jinja",
        source: include_str!("../../templates/dataclasses/models.py.jinja"),
    },
    Template {
        name: "dataclasses/models_index.py.jinja",
        source: include_str!("../../templates/dataclasses/models_index.py.jinja"),
    },
    Template {
        name: "dataclasses/class.py.jinja",
        source: include_str!("../../templates/dataclasses/class.py.jinja"),
    },
    Template {
        name: "dataclasses/struct.py.jinja",
        source: include_str!("../../templates/dataclasses/struct.py.jinja"),
    },
    Template {
        name: "dataclasses/_macros.py.jinja",
        source: include_str!("../../templates/dataclasses/_macros.py.jinja"),
    },
    Template {
        name: "dataclasses/enum.py.jinja",
        source: include_str!("../../templates/dataclasses/enum.py.jinja"),
    },
    Template {
        name: "dataclasses/alias.py.jinja",
        source: include_str!("../../templates/dataclasses/alias.py.jinja"),
    },
    Template {
        name: "dataclasses/function.py.jinja",
        source: include_str!("../../templates/dataclasses/function.py.jinja"),
    },
    Template {
        name: "dataclasses/codec.py.jinja",
        source: include_str!("../../templates/dataclasses/codec.py.jinja"),
    },
    Template {
        name: "dataclasses/_model_runtime.py.jinja",
        source: include_str!("../../templates/dataclasses/_model_runtime.py.jinja"),
    },
];

impl ModelBackend for DataclassesBackend {
    fn id(&self) -> &'static str {
        ID
    }

    fn description(&self) -> &'static str {
        "Standard-library dataclasses with generated JSON codecs and no dependency, with StrEnum enums, tagged unions, and open enums and unions"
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
        &DataclassesCodec
    }
}

/// Which optional parts of `_model_runtime.py` the models use.
#[derive(Debug, Default)]
struct Flags {
    open_str: bool,
    open_int: bool,
    file: bool,
    deprecated: bool,
    validation: bool,
    best_fit: bool,
}

impl Flags {
    fn merge(&mut self, o: &Flags) {
        self.open_str |= o.open_str;
        self.open_int |= o.open_int;
        self.file |= o.file;
        self.deprecated |= o.deprecated;
        self.validation |= o.validation;
        self.best_fit |= o.best_fit;
    }
}

pub(crate) struct Gen<'a> {
    cx: &'a EmitCtx<'a>,
    opts: PythonOptions,
    package: String,
    plan: DcPlan,
    /// `validation = "on"`.
    validation: bool,
    /// Top-level import lines.
    imports: RefCell<BTreeSet<String>>,
    /// Import lines for the `if typing.TYPE_CHECKING:` block.
    checking: RefCell<BTreeSet<String>>,
    /// The types of the module being written.
    unit: RefCell<BTreeSet<TypeId>>,
    /// The type expressions the module being written has as strings.
    strings: RefCell<Vec<String>>,
    flags: RefCell<Flags>,
    /// The decode plan of each untagged union, made once.
    untagged: RefCell<BTreeMap<TypeId, Rc<UntaggedPlan>>>,
}

#[derive(Serialize)]
struct ModelsView {
    pragmas: Vec<String>,
    doc: Vec<String>,
    imports: Vec<String>,
    alias_scope: Vec<String>,
    checking: Vec<String>,
    package: String,
    runtime_deprecated: bool,
    items: Vec<String>,
}

impl<'a> Gen<'a> {
    fn new(cx: &'a EmitCtx<'a>) -> Result<Self> {
        let opts = PythonOptions::resolve(cx)?;
        let package = crate::project::package_name(cx, &opts);
        Ok(Self {
            cx,
            opts,
            package,
            plan: DcPlan::new(cx),
            validation: cx.common_options().validation == geirs_plugin::Validation::On,
            imports: RefCell::new(BTreeSet::new()),
            checking: RefCell::new(BTreeSet::new()),
            unit: RefCell::new(BTreeSet::new()),
            strings: RefCell::new(Vec::new()),
            flags: RefCell::new(Flags::default()),
            untagged: RefCell::new(BTreeMap::new()),
        })
    }

    fn naming(&self) -> &dyn geirs_plugin::Naming {
        self.cx.naming()
    }

    /// Records an import line a module of `models/` needs.
    fn need(&self, line: &str) {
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

    /// The type expression for `ty`, recording its imports.
    fn ty(&self, ty: &TypeRef) -> String {
        let e = self.cx.type_expr(ty);
        self.need_all(&e.imports);
        e.code.to_string()
    }

    /// The value type of a field (honors pointer overrides).
    fn field_ty(&self, field: &geirs_core::Field) -> String {
        let e = self.cx.field_type_expr(field);
        self.need_all(&e.imports);
        e.code.to_string()
    }

    /// The decoder expression of `ty` inside a module of `models/`.
    fn decoder(&self, ty: &TypeRef) -> String {
        let overridden = |t: &TypeRef| codec::override_of(self.cx, t);
        let d = Decoders {
            plan: &self.plan,
            datetime: self.opts.datetime,
            uuid: self.opts.uuid,
            overridden: &overridden,
        };
        let mut needs = Needs::default();
        let code = d.expr(ty, &mut needs);
        for i in &needs.imports {
            self.need(i);
        }
        code.to_string()
    }

    /// The decoder of a field: a pointer override wins over its type.
    fn field_decoder(&self, f: &geirs_core::Field) -> String {
        if self.cx.has_pointer_override(&f.source) {
            let e = self.cx.field_type_expr(f);
            self.need_all(&e.imports);
            return format!("_model_runtime.construct({})", e.code);
        }
        self.decoder(&f.ty)
    }

    /// The decode plan of the untagged union `id`.
    fn untagged_plan(&self, id: &TypeId, u: &UntaggedUnionDef) -> Rc<UntaggedPlan> {
        self.untagged
            .borrow_mut()
            .entry(id.clone())
            .or_insert_with(|| Rc::new(self.cx.untagged_plan(u, &PlanOptions::default())))
            .clone()
    }

    fn lit(&self, s: &str) -> String {
        self.naming().string_literal(s)
    }

    /// The return type of `from_json_value`.
    fn self_type(&self) -> &'static str {
        "typing.Self"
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
            self.begin(unit);
            let (module, flags) = self.emit_unit(&layout, unit)?;
            all_flags.merge(&flags);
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
                "dataclasses/models_index.py.jinja",
                &index_view(doc, &defined, cx.ir.types.values().any(|d| d.deprecated)),
            )?,
        )?;
        let flags = all_flags;
        let runtime_deprecated = flags.deprecated && self.opts.python < PythonVersion::V313;
        let runtime = cx.render(
            "dataclasses/_model_runtime.py.jinja",
            &serde_json::json!({
                "pep695": self.opts.python >= PythonVersion::V312,
                "open_str": flags.open_str,
                "open_int": flags.open_int,
                "file": flags.file,
                "deprecated": runtime_deprecated,
                "validation": flags.validation || self.validation,
                "best_fit": flags.best_fit,
            }),
        )?;
        let public = cx.render(
            "dataclasses/codec.py.jinja",
            &serde_json::json!({
                "file": flags.file,
                "validation": flags.validation || self.validation,
            }),
        )?;
        out.add(format!("{dir}/_model_runtime.py"), runtime)?;
        out.add(format!("{dir}/codec.py"), public)?;
        Ok(())
    }

    /// Starts the module of `unit`: its own imports and its own types.
    fn begin(&self, unit: &Unit) {
        *self.unit.borrow_mut() = unit.ids.iter().cloned().collect();
        self.strings.borrow_mut().clear();
        self.imports.borrow_mut().clear();
        self.checking.borrow_mut().clear();
    }

    /// The public names the module of `unit` defines.
    fn defined_names(&self, unit: &Unit) -> Vec<String> {
        let mut names = Vec::new();
        for id in &unit.ids {
            names.push(self.plan.name_of(id));
            names.extend(
                self.plan
                    .shared_variants(id)
                    .iter()
                    .map(|v| v.class.clone()),
            );
            if let Some(u) = self.plan.union(id) {
                names.extend(u.variants.iter().filter_map(|v| v.own_class().cloned()));
                names.extend(u.unknown.clone());
            }
            names.extend(self.plan.function(id));
        }
        names
    }

    /// The module of `unit` and the runtime parts it uses.
    fn emit_unit(&self, layout: &Layout, unit: &Unit) -> Result<(String, Flags)> {
        let cx = self.cx;
        *self.flags.borrow_mut() = Flags::default();
        let mut items = Vec::new();
        // Enums, then structs, then union variants, then aliases, then the
        // decoder functions.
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
        for (id, def) in &cx.ir.types {
            if self.here(id)
                && let Some(f) = self.function_item(id, def)?
            {
                items.push(f);
            }
        }
        // Extension code appended after each type, in IR order.
        for (id, def) in &cx.ir.types {
            if !self.here(id) {
                continue;
            }
            let code = cx.after_type(id, def)?;
            if !code.is_empty() {
                items.push(code);
            }
        }

        for o in cx.target.types.values() {
            self.need_all(&o.import.to_vec());
        }
        let body = items.join("\n");
        let names_of = |id: &TypeId| {
            let mut names = vec![self.plan.name_of(id)];
            names.extend(
                self.plan
                    .shared_variants(id)
                    .iter()
                    .map(|v| v.class.clone()),
            );
            names.extend(self.plan.function(id));
            names
        };
        for line in sibling_imports(layout, cx.ir, unit, &body, &names_of) {
            self.need(&line);
        }
        if mentions(&body, "_model_runtime") {
            self.need(codec::RUNTIME_IMPORT);
        }
        let checking: Vec<String> = self.checking.borrow().iter().cloned().collect();
        if !checking.is_empty() || body.contains("typing.") {
            self.need("import typing");
        }
        let doc = docs::docstring(&[format!(
            "Models of {} {}, module `{}`.",
            cx.ir.info.title, cx.ir.info.version, unit.stem
        )]);
        let pragmas = if cx.ir.types.values().any(|d| d.deprecated) {
            vec![
                "# Deprecated schemas are marked with `deprecated`; the generated code itself refers"
                    .to_owned(),
                "# to them, which is not a reason to warn.".to_owned(),
                "# pyright: reportDeprecated=false".to_owned(),
            ]
        } else {
            Vec::new()
        };
        let flags = std::mem::take(&mut *self.flags.borrow_mut());
        let runtime_deprecated = flags.deprecated && self.opts.python < PythonVersion::V313;
        let lines = for_unit(&self.imports.borrow(), &self.package, &body);
        let alias_scope = names_in_strings(&lines, &self.strings.borrow());
        let imports = group_imports_of(&lines, Some(&self.package));
        let module = cx.render(
            "dataclasses/models.py.jinja",
            &ModelsView {
                pragmas,
                doc,
                imports,
                alias_scope,
                checking,
                package: self.package.clone(),
                runtime_deprecated,
                items,
            },
        )?;
        Ok((module, flags))
    }
}
