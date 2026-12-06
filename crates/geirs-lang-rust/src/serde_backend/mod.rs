//! The `serde` model backend.
//!
//! Every IR type becomes one item in `src/models/<stem>.rs` (one file per
//! unit of the split plan, re-exported from `src/models.rs`); the inlined helpers
//! the items use go to `src/model_runtime.rs`. Rust code here builds **view
//! models** (names, types, attributes as strings); the templates in
//! `templates/serde/` only lay them out.
//!
//! # Mapping
//!
//! | IR | Rust |
//! |---|---|
//! | struct | `pub struct` with `serde` derives; `#[serde(rename_all)]` only when it holds for every field, else `#[serde(rename)]` per field; unknown fields are ignored (no `deny_unknown_fields`) |
//! | `additional` | `#[serde(flatten)] pub additional_properties: Map<String, T>` |
//! | enum | `pub enum` + `as_str()`/`value()`, `Display`, manual `Serialize`/`Deserialize`; open enums keep `Unknown(String)` / `Unknown(i64)` |
//! | tagged union (internal, external, adjacent) | `pub enum` with newtype variants + manual impls through `model_runtime::{encode,decode}_*`; open unions keep `Unknown(serde_json::Value)` |
//! | untagged union | `#[serde(untagged)] pub enum` |
//! | alias | `pub type`; a recursive alias becomes a `#[serde(transparent)]` newtype |
//! | form-only struct with a bytes field | plain struct, no serde derives, bytes as `model_runtime::FileUpload` |
//!
//! # Nullable matrix (`docs/ir.md` §6)
//!
//! | presence | nullable | Rust | serde attributes |
//! |---|---|---|---|
//! | required | no | `T` | — |
//! | required | yes | `Option<T>` | — (`null` ⇄ `None`) |
//! | optional | no | `Option<T>` | `default, skip_serializing_if = "Option::is_none"` |
//! | optional | yes | `Option<Option<T>>` | `default, skip_serializing_if = "Option::is_none", with = "crate::model_runtime::double_option"` |
//!
//! Read-only fields are never serialized (`skip_serializing`); `Box` is
//! added on recursive edges that do not go through a collection, and on
//! union payloads estimated at [`crate::size::BOX_THRESHOLD`] bytes or more
//! (`clippy::large_enum_variant`).

pub mod codec;
use crate::docs;
mod validate;

use std::cell::RefCell;
use std::collections::BTreeSet;

use geirs_core::{
    EnumRepr, EnumValue, Field, KnownKeys, ObjectShape, Presence, Primitive, Slot, StringFormat,
    StructDef, TagStyle, TypeDef, TypeId, TypeKind, TypeRef, VariantPayload, walk_type_ref,
};
use geirs_plugin::client::has_bytes;
use geirs_plugin::json_kinds::{JsonKind, JsonKinds};
use geirs_plugin::untagged::PlanOptions;
use geirs_plugin::{EmitCtx, ModelBackend, ModelCap, Output, Result, Template};
use serde::Serialize;

pub use codec::SerdeCodec;

use crate::deps;
use crate::naming::unraw;
use crate::options::{DateTimeLib, MapType, RustOptions};
use crate::size::{BOX_THRESHOLD, Sizes};

/// The `serde` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct SerdeBackend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "serde/models.rs.jinja",
        source: include_str!("../../templates/serde/models.rs.jinja"),
    },
    Template {
        name: "serde/model.rs.jinja",
        source: include_str!("../../templates/serde/model.rs.jinja"),
    },
    Template {
        name: "serde/_macros.rs.jinja",
        source: include_str!("../../templates/serde/_macros.rs.jinja"),
    },
    Template {
        name: "serde/struct.rs.jinja",
        source: include_str!("../../templates/serde/struct.rs.jinja"),
    },
    Template {
        name: "serde/tuple.rs.jinja",
        source: include_str!("../../templates/serde/tuple.rs.jinja"),
    },
    Template {
        name: "serde/alias.rs.jinja",
        source: include_str!("../../templates/serde/alias.rs.jinja"),
    },
    Template {
        name: "serde/enum.rs.jinja",
        source: include_str!("../../templates/serde/enum.rs.jinja"),
    },
    Template {
        name: "serde/tagged_union.rs.jinja",
        source: include_str!("../../templates/serde/tagged_union.rs.jinja"),
    },
    Template {
        name: "serde/untagged_union.rs.jinja",
        source: include_str!("../../templates/serde/untagged_union.rs.jinja"),
    },
    Template {
        name: "serde/model_runtime.rs.jinja",
        source: include_str!("../../templates/serde/model_runtime.rs.jinja"),
    },
];

impl ModelBackend for SerdeBackend {
    fn id(&self) -> &'static str {
        "serde"
    }

    fn description(&self) -> &'static str {
        "serde derives, with hand-written impls for unions and open enums, on serde_json"
    }

    fn provides(&self) -> &'static [ModelCap] {
        ModelCap::ALL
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
        &SerdeCodec
    }
}

/// The identifiers appearing in `items` (words of letters, digits and `_`).
fn words_of(items: &[String]) -> BTreeSet<&str> {
    items.iter().flat_map(|i| split_words(i)).collect()
}

fn split_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
}

/// What a `use` of a type override brings into scope: its last segment, or
/// every word of a braced list.
fn import_words(import: &str) -> impl Iterator<Item = &str> {
    let imported = import.rsplit("::").next().unwrap_or(import);
    let imported = imported.rsplit(" as ").next().unwrap_or(imported);
    split_words(imported)
}

/// Which optional runtime parts the models use.
#[derive(Debug, Default)]
struct Flags {
    double_option: bool,
    file_upload: bool,
    time: bool,
    regex: bool,
}

pub(crate) struct Gen<'a> {
    pub(crate) cx: &'a EmitCtx<'a>,
    pub(crate) opts: RustOptions,
    sizes: RefCell<Sizes>,
    flags: RefCell<Flags>,
    pub(crate) validation: bool,
    /// Whether the impl being built needs `#[allow(deprecated)]`.
    pub(crate) current_allow: std::cell::Cell<bool>,
}

#[derive(Serialize)]
struct ModelsView {
    doc: Vec<String>,
    units: Vec<UnitIndexView>,
}

#[derive(Serialize)]
struct UnitIndexView {
    module: String,
    exports: Vec<String>,
    deprecated_exports: Vec<String>,
}

#[derive(Serialize)]
struct ModelFileView {
    uses: Vec<String>,
    siblings: Vec<String>,
    deprecated_siblings: Vec<String>,
    items: Vec<String>,
}

#[derive(Serialize)]
struct StructView {
    name: String,
    doc: Vec<String>,
    attrs: Vec<String>,
    newtype: String,
    fields: Vec<FieldView>,
    /// Fixed fields (ADR `normalize-fixed-tag-fields`): not struct fields, written by `Serialize`.
    fixed: Vec<FixedView>,
    validate: String,
}

#[derive(Serialize)]
struct FixedView {
    /// The finished string literal of the wire name.
    wire: String,
    /// The finished string literal of the value.
    value: String,
}

#[derive(Serialize)]
struct TupleView {
    name: String,
    doc: Vec<String>,
    attrs: Vec<String>,
    items: Vec<TupleItemView>,
    manual: String,
    validate: String,
}

#[derive(Serialize)]
struct TupleItemView {
    ty: String,
    doc: Vec<String>,
    with: &'static str,
}

#[derive(Serialize)]
pub(crate) struct FieldView {
    pub(crate) name: String,
    pub(crate) ty: String,
    pub(crate) doc: Vec<String>,
    /// The finished string literal of the wire name when it differs from
    /// what `rename_all` would give, else `""`.
    pub(crate) rename: String,
    /// `#[serde(flatten)]` (the extra properties map).
    pub(crate) flatten: bool,
    /// `#[serde(default)]` (an optional field).
    pub(crate) default: bool,
    /// `skip_serializing_if = "Option::is_none"`.
    pub(crate) skip_none: bool,
    /// `#[serde(skip_serializing)]` (a read-only field).
    pub(crate) skip_serializing: bool,
    /// The `with` module path (`crate::model_runtime::double_option`) or `""`.
    pub(crate) with: String,
    /// With `with`: only `deserialize_with` (the field is read-only).
    pub(crate) with_decode_only: bool,
    /// `#[deprecated]`.
    pub(crate) deprecated: bool,
}

#[derive(Serialize)]
struct AliasView {
    allow_deprecated: bool,
    name: String,
    doc: Vec<String>,
    target: String,
}

#[derive(Serialize)]
struct EnumView {
    allow_deprecated: bool,
    name: String,
    doc: Vec<String>,
    attrs: Vec<String>,
    string: bool,
    int_ty: String,
    open: bool,
    unknown: String,
    unknown_ty: String,
    expected: String,
    expected_text: String,
    variants: Vec<EnumVariantView>,
    validate: String,
}

#[derive(Serialize)]
struct EnumVariantView {
    name: String,
    literal: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct UnionView {
    allow_deprecated: bool,
    name: String,
    doc: Vec<String>,
    attrs: Vec<String>,
    style: &'static str,
    tag: String,
    content: String,
    open: bool,
    unknown: String,
    expected: String,
    has_payload: bool,
    variants: Vec<UnionVariantView>,
    validate: String,
}

#[derive(Serialize)]
pub(crate) struct UnionVariantView {
    pub(crate) name: String,
    tag: String,
    pub(crate) unit: bool,
    pub(crate) ty: String,
    time: bool,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct UntaggedView {
    allow_deprecated: bool,
    name: String,
    doc: Vec<String>,
    attrs: Vec<String>,
    expected: String,
    variants: Vec<UntaggedVariantView>,
    best_fit: bool,
    validate: String,
}

#[derive(Serialize)]
struct UntaggedVariantView {
    name: String,
    ty: String,
    attrs: Vec<String>,
    kinds: String,
    shapes: String,
    time: bool,
}

const DERIVE_SERDE: &str = "serde::Serialize, serde::Deserialize";

/// A name not in `taken`: `base`, else `base` + a number.
fn unique_name(base: &str, taken: &[String]) -> String {
    geirs_plugin::Dedupe::Number.first_free(base, |c| taken.iter().any(|t| t == c))
}

/// serde's `rename_all` rules applied to a snake_case field identifier.
fn apply_rename_rule(rule: &str, field: &str) -> String {
    let pascal: String = field
        .split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        })
        .collect();
    match rule {
        "camelCase" => {
            let mut c = pascal.chars();
            match c.next() {
                Some(f) => f.to_ascii_lowercase().to_string() + c.as_str(),
                None => String::new(),
            }
        }
        "PascalCase" => pascal,
        "SCREAMING_SNAKE_CASE" => field.to_ascii_uppercase(),
        "kebab-case" => field.replace('_', "-"),
        "SCREAMING-KEBAB-CASE" => field.replace('_', "-").to_ascii_uppercase(),
        _ => field.to_owned(),
    }
}

/// The `rename_all` rule that maps every `(ident, wire)` pair, when one
/// exists and is needed.
pub(crate) fn rename_all_rule(pairs: &[(&str, &str)]) -> Option<&'static str> {
    if pairs.len() < 2 || pairs.iter().all(|(i, w)| i == w) {
        return None;
    }
    [
        "camelCase",
        "PascalCase",
        "SCREAMING_SNAKE_CASE",
        "kebab-case",
        "SCREAMING-KEBAB-CASE",
    ]
    .into_iter()
    .find(|rule| pairs.iter().all(|(i, w)| apply_rename_rule(rule, i) == *w))
}

impl<'a> Gen<'a> {
    pub(crate) fn new(cx: &'a EmitCtx<'a>) -> Result<Self> {
        let opts: RustOptions = cx.options()?;
        let validation = cx.common_options().validation == geirs_plugin::Validation::On;
        Ok(Self {
            cx,
            opts,
            sizes: RefCell::new(Sizes::default()),
            flags: RefCell::new(Flags::default()),
            validation,
            current_allow: std::cell::Cell::new(false),
        })
    }

    fn naming(&self) -> &dyn geirs_plugin::Naming {
        self.cx.naming()
    }

    fn emit(&self, out: &mut Output) -> Result<()> {
        let cx = self.cx;
        let override_uses: BTreeSet<String> = cx
            .target
            .types
            .values()
            .flat_map(|o| o.import.to_vec())
            .filter(|i| !i.starts_with("crate::models::"))
            .collect();
        let units = crate::layout::units(cx);
        let unit_of: std::collections::BTreeMap<&TypeId, usize> = units
            .iter()
            .enumerate()
            .flat_map(|(n, u)| u.types.iter().map(move |id| (id, n)))
            .collect();
        let mut files: Vec<(String, String)> = Vec::new();
        let mut index_units = Vec::new();
        for (n, unit) in units.iter().enumerate() {
            let mut items = Vec::new();
            let (mut exports, mut deprecated_exports) = (Vec::new(), Vec::new());
            let mut targets = BTreeSet::new();
            for id in &unit.types {
                let Some(def) = cx.ir.types.get(id) else {
                    continue;
                };
                let mut code = match &def.kind {
                    TypeKind::Struct(_) => self.struct_item(id, def)?,
                    TypeKind::Alias(a) => self.alias_item(id, def, &a.target)?,
                    TypeKind::Enum(_) => self.enum_item(def)?,
                    TypeKind::TaggedUnion(_) => self.union_item(id, def)?,
                    TypeKind::UntaggedUnion(_) => self.untagged_item(id, def)?,
                    TypeKind::Tuple(_) => self.tuple_item(id, def)?,
                };
                code.push_str(&cx.after_type(id, def)?);
                items.push(code);
                let name = self.naming().type_name(&def.name);
                if def.deprecated {
                    deprecated_exports.push(name);
                } else {
                    exports.push(name);
                }
                for e in geirs_core::edges_of_type(&def.kind) {
                    if unit_of.get(&e.target).is_some_and(|&m| m != n) {
                        targets.insert(e.target);
                    }
                }
            }
            let words = words_of(&items);
            let (mut siblings, mut deprecated_siblings) = (BTreeSet::new(), BTreeSet::new());
            for def in targets.iter().filter_map(|t| cx.ir.types.get(t)) {
                let name = self.naming().type_name(&def.name);
                if words.contains(name.as_str()) {
                    if def.deprecated {
                        deprecated_siblings.insert(name);
                    } else {
                        siblings.insert(name);
                    }
                }
            }
            let uses = override_uses
                .iter()
                .filter(|u| import_words(u).any(|w| words.contains(w)))
                .cloned()
                .collect();
            let text = cx.render(
                "serde/model.rs.jinja",
                &ModelFileView {
                    uses,
                    siblings: siblings.into_iter().collect(),
                    deprecated_siblings: deprecated_siblings.into_iter().collect(),
                    items,
                },
            )?;
            files.push((format!("src/models/{}.rs", unit.stem), text));
            index_units.push(UnitIndexView {
                module: unit.ident.clone(),
                exports,
                deprecated_exports,
            });
        }
        // The client's signatures use the same runtime parts as the models:
        // RFC 3339 helpers for `time` values in parameters and bodies, and
        // the file type of inline multipart/form parts.
        for op in &cx.ir.operations {
            for ty in geirs_core::type_refs_of_operation(op) {
                if self.contains_time(ty) {
                    self.flags.borrow_mut().time = true;
                }
            }
            for c in op.body.iter().flat_map(|b| &b.contents) {
                if let geirs_core::BodyKind::Multipart { id: None, parts }
                | geirs_core::BodyKind::FormUrlEncoded { id: None, parts } = &c.kind
                    && parts.iter().any(|p| has_bytes(&p.ty))
                {
                    self.flags.borrow_mut().file_upload = true;
                }
            }
        }
        let doc = vec![
            format!("//! Models of {} {}.", cx.ir.info.title, cx.ir.info.version),
            "//!".to_owned(),
            "//! One item per schema of the spec, standalone ones included.".to_owned(),
        ];
        let index = cx.render(
            "serde/models.rs.jinja",
            &ModelsView {
                doc,
                units: index_units,
            },
        )?;
        let flags = self.flags.borrow();
        let has = |s: &str| files.iter().any(|(_, text)| text.contains(s));
        let mut extra_types = Vec::new();
        if self.validation {
            for t in [
                "chrono::DateTime<chrono::FixedOffset>",
                "chrono::DateTime<chrono::Utc>",
                "chrono::NaiveDate",
                "uuid::Uuid",
                "time::OffsetDateTime",
                "time::Date",
            ] {
                if has(t) {
                    extra_types.push(t.to_owned());
                }
            }
            if flags.file_upload {
                extra_types.push("FileUpload".to_owned());
            }
        }
        let runtime = cx.render(
            "serde/model_runtime.rs.jinja",
            &serde_json::json!({
                "double_option": flags.double_option,
                "file_upload": flags.file_upload,
                "time": flags.time,
                "indexmap": self.opts.map == MapType::Indexmap,
                "validation": self.validation,
                "regex": flags.regex,
                "validation_extra_types": extra_types,
            }),
        )?;
        out.require_dependency("serde", r#"{ version = "1", features = ["derive"] }"#)?;
        out.require_dependency("serde_json", r#""1""#)?;
        if has("chrono::") {
            out.require_dependency("chrono", deps::CHRONO)?;
        }
        if has("uuid::") {
            out.require_dependency("uuid", deps::UUID)?;
        }
        if has("indexmap::") || runtime.contains("indexmap::") {
            out.require_dependency("indexmap", deps::INDEXMAP)?;
        }
        if flags.time {
            out.require_dependency("time", deps::TIME)?;
        }
        if flags.regex {
            out.require_dependency("regex", r#""1""#)?;
        }
        out.add("src/models.rs", index)?;
        for (path, text) in files {
            out.add(&path, text)?;
        }
        out.add("src/model_runtime.rs", runtime)?;
        Ok(())
    }

    // -- shared helpers ------------------------------------------------------

    fn doc(&self, def: &TypeDef, extra: &[String]) -> Vec<String> {
        let mut extra = extra.to_vec();
        if let Some(c) = docs::constraints_line(&def.constraints) {
            extra.push(c);
        }
        docs::comment("///", &def.doc, &extra)
    }

    /// `true` when the generated code of `def` uses a deprecated item: the
    /// type itself, one of its fields, or a type it references. Such items
    /// and their impls get `#[allow(deprecated)]` (the only `allow` in
    /// generated code): the spec's `#[deprecated]` stays visible to users,
    /// but the generated crate itself compiles without warnings.
    pub(crate) fn allow_deprecated(&self, def: &TypeDef) -> bool {
        def.deprecated
            || matches!(&def.kind, TypeKind::Struct(s) if s.fields.iter().any(|f| f.deprecated))
            || geirs_core::edges_of_type(&def.kind).iter().any(|e| {
                self.cx.type_override(&e.target).is_none()
                    && self
                        .cx
                        .ir
                        .types
                        .get(&e.target)
                        .is_some_and(|d| d.deprecated)
            })
    }

    fn deprecated(&self, deprecated: bool, attrs: &mut Vec<String>) {
        attrs.extend(crate::attrs::deprecated(deprecated));
    }

    fn type_name(&self, def: &TypeDef) -> String {
        self.naming().type_name(&def.name)
    }

    /// `true` when `ty` holds a `time` date or date-time in a position
    /// serde reaches through the field itself (not inside another struct).
    pub(crate) fn contains_time(&self, ty: &TypeRef) -> bool {
        if self.opts.datetime != DateTimeLib::Time {
            return false;
        }
        let mut seen = BTreeSet::new();
        self.contains_time_inner(ty, &mut seen)
    }

    fn contains_time_inner(&self, ty: &TypeRef, seen: &mut BTreeSet<TypeId>) -> bool {
        let mut found = false;
        walk_type_ref(ty, &mut |r, _| match r {
            TypeRef::Primitive(Primitive::String {
                format: Some(StringFormat::DateTime | StringFormat::Date),
            }) => found = true,
            TypeRef::Named { id } => {
                if seen.insert(id.clone())
                    && self.cx.type_override(id).is_none()
                    && let Some(TypeKind::Alias(a)) = self.cx.ir.types.get(id).map(|d| &d.kind)
                    && self
                        .cx
                        .ir
                        .types
                        .get(id)
                        .is_some_and(|d| d.recursive_via.is_empty())
                {
                    found |= self.contains_time_inner(&a.target, seen);
                }
            }
            _ => {}
        });
        found && !self.cx.is_overridden(ty)
    }

    fn direct_edge(def: &TypeDef, member: &Slot) -> bool {
        def.recursive_via
            .iter()
            .any(|e| &e.slot == member && !e.through_collection)
    }

    fn size_of(&self, ty: &TypeRef) -> usize {
        self.sizes.borrow_mut().of_ref(self.cx.ir, ty)
    }

    /// A type expression, boxed when `boxed`.
    fn boxed(code: String, boxed: bool) -> String {
        if boxed { format!("Box<{code}>") } else { code }
    }

    /// The type of a form-only struct field: bytes become `FileUpload`.
    fn form_type(&self, ty: &TypeRef) -> String {
        match ty {
            TypeRef::Primitive(Primitive::Binary) => {
                self.flags.borrow_mut().file_upload = true;
                "crate::model_runtime::FileUpload".to_owned()
            }
            TypeRef::Array { items } => format!("Vec<{}>", self.form_type(items)),
            TypeRef::Nullable { inner } => format!("Option<{}>", self.form_type(inner)),
            other => self.cx.type_expr(other).code.to_string(),
        }
    }

    // -- structs ---------------------------------------------------------------

    fn struct_item(&self, id: &TypeId, def: &TypeDef) -> Result<String> {
        let TypeKind::Struct(s) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        // Form-only types holding files have no JSON codec (decision 15).
        let form_only =
            def.usage.form && !def.usage.json && s.fields.iter().any(|f| has_bytes(&f.ty));
        let kept: Vec<&Field> = s.fields.iter().filter(|f| !fixed_here(def, s, f)).collect();
        let fixed: Vec<FixedView> = s
            .fields
            .iter()
            .filter(|f| fixed_here(def, s, f))
            .filter_map(|f| {
                let value = f.fixed.as_ref()?.as_str()?;
                Some(FixedView {
                    wire: self.naming().string_literal(&f.wire_name),
                    value: self.naming().string_literal(value),
                })
            })
            .collect();
        let mut fields: Vec<FieldView> =
            kept.iter().map(|f| self.field(def, f, form_only)).collect();
        let pairs: Vec<(String, &str)> = fields
            .iter()
            .zip(&kept)
            .map(|(v, f)| (unraw(&v.name).to_owned(), f.wire_name.as_str()))
            .collect();
        let pair_refs: Vec<(&str, &str)> = pairs.iter().map(|(a, b)| (a.as_str(), *b)).collect();
        let rule = if form_only {
            None
        } else {
            rename_all_rule(&pair_refs)
        };
        if !form_only {
            for (view, (ident, wire)) in fields.iter_mut().zip(&pair_refs) {
                let renamed =
                    rule.map_or_else(|| (*ident).to_owned(), |r| apply_rename_rule(r, ident));
                if renamed != *wire {
                    view.rename = self.naming().string_literal(wire);
                }
            }
        }
        if let Some(additional) = &s.additional {
            let taken: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
            let fname = unique_name("additional_properties", &taken);
            let value = if form_only {
                self.form_type(additional)
            } else {
                self.cx.type_expr(additional).code.to_string()
            };
            let map = match self.opts.map {
                MapType::Btreemap => "std::collections::BTreeMap",
                MapType::Indexmap => "indexmap::IndexMap",
            };
            fields.push(FieldView {
                name: fname,
                ty: format!("{map}<String, {value}>"),
                doc: vec!["/// Properties not declared by the schema.".to_owned()],
                rename: String::new(),
                flatten: !form_only,
                default: false,
                skip_none: false,
                skip_serializing: false,
                with: String::new(),
                with_decode_only: false,
                deprecated: false,
            });
        }
        let all_optional = fields.iter().all(|f| {
            f.ty.starts_with("Option<")
                || f.ty.starts_with("std::collections::")
                || f.ty.starts_with("indexmap::")
        });
        let mut derives = vec!["Debug", "Clone", "PartialEq"];
        if all_optional && !fields.is_empty() {
            derives.push("Default");
        }
        if !form_only {
            derives.push(DERIVE_SERDE);
        }
        let mut attrs = vec![format!("#[derive({})]", derives.join(", "))];
        if self.allow_deprecated(def) {
            attrs.insert(0, crate::attrs::ALLOW_DEPRECATED.to_owned());
        }
        if let Some(r) = rule {
            attrs.push(format!("#[serde(rename_all = \"{r}\")]"));
        }
        if !fixed.is_empty() {
            attrs.push("#[serde(remote = \"Self\")]".to_owned());
        }
        self.deprecated(def.deprecated, &mut attrs);
        let mut extra = Vec::new();
        if form_only {
            extra.push(
                "Sent as a form body only (multipart or form-urlencoded); it has no JSON encoding."
                    .to_owned(),
            );
        }
        let validate = self.validate_struct(id, def, &name, s)?;
        self.cx.render(
            "serde/struct.rs.jinja",
            &StructView {
                name,
                doc: self.doc(def, &extra),
                attrs,
                newtype: String::new(),
                fields,
                fixed,
                validate,
            },
        )
    }

    fn field(&self, def: &TypeDef, f: &Field, form_only: bool) -> FieldView {
        let name = self.naming().field_name(&f.name);
        let boxed = matches!(f.ty, TypeRef::Named { .. })
            && Self::direct_edge(
                def,
                &Slot::Field {
                    wire_name: f.wire_name.clone(),
                },
            );
        let value = if form_only {
            self.form_type(&f.ty)
        } else {
            self.cx.field_type_expr(f).code.to_string()
        };
        let value = Self::boxed(value, boxed);
        let time =
            !form_only && !self.cx.has_pointer_override(&f.source) && self.contains_time(&f.ty);
        if time {
            self.flags.borrow_mut().time = true;
        }
        let ty = match (f.presence, f.nullable) {
            (Presence::Required, false) => value,
            (Presence::Required, true) | (Presence::Optional, false) => format!("Option<{value}>"),
            (Presence::Optional, true) => format!("Option<Option<{value}>>"),
        };
        let serde = !form_only;
        let optional = f.presence == Presence::Optional;
        let with = match (serde && optional && f.nullable, serde && time) {
            (true, true) => "crate::model_runtime::timefmt::double",
            (true, false) => {
                self.flags.borrow_mut().double_option = true;
                "crate::model_runtime::double_option"
            }
            (false, true) => "crate::model_runtime::timefmt",
            (false, false) => "",
        };
        let notes = geirs_plugin::view::field_notes(f, &docs::code, "serialized");
        FieldView {
            name,
            ty,
            doc: docs::comment("///", &f.doc, &notes),
            rename: String::new(),
            flatten: false,
            default: serde && optional,
            skip_none: serde && optional && !f.read_only,
            skip_serializing: serde && f.read_only,
            with: with.to_owned(),
            with_decode_only: f.read_only,
            deprecated: f.deprecated,
        }
    }

    // -- tuples ----------------------------------------------------------------

    /// `pub struct Point(pub f64, pub f64);`: serde writes a tuple struct as
    /// a JSON array and rejects any other length when reading.
    fn tuple_item(&self, id: &TypeId, def: &TypeDef) -> Result<String> {
        let TypeKind::Tuple(t) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        let many = t.items.len() > 1;
        let mut items = Vec::new();
        let mut time = false;
        for item in &t.items {
            let item_time =
                !self.cx.has_pointer_override(&item.source) && self.contains_time(&item.ty);
            time |= item_time;
            let mut notes = Vec::new();
            if let Some(c) = docs::constraints_line(&item.constraints) {
                notes.push(c);
            }
            items.push(TupleItemView {
                ty: self.cx.type_expr(&item.ty).code.to_string(),
                doc: docs::comment("///", &item.doc, &notes),
                with: if item_time && many {
                    "crate::model_runtime::timefmt"
                } else {
                    ""
                },
            });
        }
        if time {
            self.flags.borrow_mut().time = true;
        }
        let mut derives = vec!["Debug", "Clone", "PartialEq"];
        // A one-item tuple struct is a serde newtype (a bare value), so it
        // gets hand-written impls that use a one-element array.
        if many {
            derives.push(DERIVE_SERDE);
        }
        let mut attrs = vec![format!("#[derive({})]", derives.join(", "))];
        if self.allow_deprecated(def) {
            attrs.insert(0, crate::attrs::ALLOW_DEPRECATED.to_owned());
        }
        self.deprecated(def.deprecated, &mut attrs);
        let manual = match items.as_slice() {
            [only] => {
                let (ser, de_ty, de_val) = if time {
                    (
                        "(crate::model_runtime::timefmt::Ser(&self.0),)".to_owned(),
                        format!("(crate::model_runtime::timefmt::De<{}>,)", only.ty),
                        "v.0",
                    )
                } else {
                    ("(&self.0,)".to_owned(), format!("({},)", only.ty), "v")
                };
                let allow = if self.allow_deprecated(def) {
                    format!("{}\n", crate::attrs::ALLOW_DEPRECATED)
                } else {
                    String::new()
                };
                format!(
                    "\n{allow}impl serde::Serialize for {name} {{\n    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {{\n        serde::Serialize::serialize(&{ser}, serializer)\n    }}\n}}\n\n{allow}impl<'de> serde::Deserialize<'de> for {name} {{\n    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {{\n        let (v,) = <{de_ty} as serde::Deserialize>::deserialize(deserializer)?;\n        Ok(Self({de_val}))\n    }}\n}}\n"
                )
            }
            _ => String::new(),
        };
        let validate = self.validate_tuple(id, def, &name)?;
        self.cx.render(
            "serde/tuple.rs.jinja",
            &TupleView {
                name,
                doc: self.doc(def, &[]),
                attrs,
                items,
                manual,
                validate,
            },
        )
    }

    // -- aliases ---------------------------------------------------------------

    fn alias_item(&self, id: &TypeId, def: &TypeDef, target: &TypeRef) -> Result<String> {
        let name = self.type_name(def);
        let ty = self.cx.type_expr(target).code.to_string();
        if def.recursive_via.is_empty() {
            return self.cx.render(
                "serde/alias.rs.jinja",
                &AliasView {
                    allow_deprecated: self.allow_deprecated(def),
                    name,
                    doc: self.doc(def, &[]),
                    target: ty,
                },
            );
        }
        // A recursive alias cannot be a `type` alias in Rust: newtype it.
        let boxed =
            matches!(target, TypeRef::Named { .. }) && Self::direct_edge(def, &Slot::AliasTarget);
        let validate = self.validate_newtype(id, def, &name, target)?;
        self.cx.render(
            "serde/struct.rs.jinja",
            &StructView {
                name,
                doc: self.doc(def, &[]),
                attrs: {
                    let mut a = vec![
                        format!("#[derive(Debug, Clone, PartialEq, {DERIVE_SERDE})]"),
                        "#[serde(transparent)]".to_owned(),
                    ];
                    if self.allow_deprecated(def) {
                        a.insert(0, crate::attrs::ALLOW_DEPRECATED.to_owned());
                    }
                    a
                },
                newtype: Self::boxed(ty, boxed),
                fields: Vec::new(),
                fixed: Vec::new(),
                validate,
            },
        )
    }

    // -- enums -----------------------------------------------------------------

    fn enum_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Enum(e) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        let string = e.repr == EnumRepr::String;
        let int_ty = match e.repr {
            EnumRepr::String => String::new(),
            EnumRepr::Integer { bits, signed } => {
                crate::types::RustTypes::primitive(&self.opts, &Primitive::Integer { bits, signed })
                    .to_owned()
            }
        };
        let variants: Vec<EnumVariantView> = e
            .variants
            .iter()
            .map(|v| EnumVariantView {
                name: self.naming().variant_name(&v.name),
                literal: match &v.value {
                    EnumValue::String(s) => self.naming().string_literal(s),
                    EnumValue::Integer(i) => i.to_string(),
                },
                doc: docs::comment("///", &v.doc, &[]),
            })
            .collect();
        let taken: Vec<String> = variants.iter().map(|v| v.name.clone()).collect();
        let wire: Vec<String> = variants.iter().map(|v| v.literal.clone()).collect();
        let mut derives = vec!["Debug", "Clone", "PartialEq", "Eq", "Hash"];
        if !e.open {
            derives.insert(1, "Copy");
        }
        let allow_deprecated = self.allow_deprecated(def);
        let mut attrs = vec![format!("#[derive({})]", derives.join(", "))];
        if allow_deprecated {
            attrs.insert(0, crate::attrs::ALLOW_DEPRECATED.to_owned());
        }
        self.deprecated(def.deprecated, &mut attrs);
        let validate = self.validate_trivial(&name, allow_deprecated);
        self.cx.render(
            "serde/enum.rs.jinja",
            &EnumView {
                allow_deprecated,
                doc: self.doc(def, &[]),
                attrs,
                string,
                unknown_ty: if string {
                    "String".to_owned()
                } else {
                    int_ty.clone()
                },
                int_ty,
                open: e.open,
                unknown: unique_name("Unknown", &taken),
                expected: format!("&[{}]", wire.join(", ")),
                expected_text: self.naming().string_literal(&wire.join(", ")),
                variants,
                name,
                validate,
            },
        )
    }

    // -- tagged unions ---------------------------------------------------------

    fn union_item(&self, id: &TypeId, def: &TypeDef) -> Result<String> {
        let TypeKind::TaggedUnion(u) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        let lit = |s: &str| self.naming().string_literal(s);
        let (style, tag, content) = match &u.style {
            TagStyle::Internal { tag } => ("internal", lit(tag), String::new()),
            TagStyle::External => ("external", String::new(), String::new()),
            TagStyle::Adjacent { tag, content } => ("adjacent", lit(tag), lit(content)),
        };
        let mut variants = Vec::new();
        for v in &u.variants {
            let member = Slot::Variant {
                tag_value: v.tag_value.clone(),
            };
            let (unit, ty, time) = match &v.payload {
                VariantPayload::Unit => (true, String::new(), false),
                VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                    let r = TypeRef::Named { id: id.clone() };
                    let boxed =
                        Self::direct_edge(def, &member) || self.size_of(&r) >= BOX_THRESHOLD;
                    (
                        false,
                        Self::boxed(self.cx.type_expr(&r).code.to_string(), boxed),
                        false,
                    )
                }
                VariantPayload::Value { ty } => {
                    let boxed =
                        Self::direct_edge(def, &member) || self.size_of(ty) >= BOX_THRESHOLD;
                    let time = self.contains_time(ty);
                    (
                        false,
                        Self::boxed(self.cx.type_expr(ty).code.to_string(), boxed),
                        time,
                    )
                }
            };
            if time {
                self.flags.borrow_mut().time = true;
            }
            variants.push(UnionVariantView {
                name: self.naming().variant_name(&v.name),
                tag: lit(&v.tag_value),
                unit,
                ty,
                time,
                doc: docs::comment("///", &v.doc, &[]),
            });
        }
        let taken: Vec<String> = variants.iter().map(|v| v.name.clone()).collect();
        let expected: Vec<String> = variants.iter().map(|v| v.tag.clone()).collect();
        let allow_deprecated = self.allow_deprecated(def);
        let mut attrs = vec!["#[derive(Debug, Clone, PartialEq)]".to_owned()];
        if allow_deprecated {
            attrs.insert(0, crate::attrs::ALLOW_DEPRECATED.to_owned());
        }
        self.deprecated(def.deprecated, &mut attrs);
        let unknown = unique_name("Unknown", &taken);
        let validate =
            self.validate_union(id, def, &name, &variants, u.open.then_some(&unknown))?;
        let mut extra = Vec::new();
        extra.push(match &u.style {
            TagStyle::Internal { tag } => format!(
                "Tagged by the {} property, next to the variant's fields.",
                docs::code(tag)
            ),
            TagStyle::External => {
                "Tagged by the single key of an object (a bare string for variants without data)."
                    .to_owned()
            }
            TagStyle::Adjacent { tag, content } => format!(
                "Tagged by the {} property; the data is in {}.",
                docs::code(tag),
                docs::code(content)
            ),
        });
        self.cx.render(
            "serde/tagged_union.rs.jinja",
            &UnionView {
                allow_deprecated,
                doc: self.doc(def, &extra),
                attrs,
                style,
                tag,
                content,
                open: u.open,
                unknown,
                expected: format!("&[{}]", expected.join(", ")),
                has_payload: variants.iter().any(|v| !v.unit),
                variants,
                name,
                validate,
            },
        )
    }

    // -- untagged unions -------------------------------------------------------

    fn untagged_item(&self, id: &TypeId, def: &TypeDef) -> Result<String> {
        let TypeKind::UntaggedUnion(u) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        let plan = self
            .cx
            .untagged_plan(u, &PlanOptions::with_binary(JsonKinds::ARRAY));
        let mut variants = Vec::new();
        for (index, v) in u.variants.iter().enumerate() {
            let boxed = Self::direct_edge(def, &Slot::UntaggedVariant { index })
                || self.size_of(&v.ty) >= BOX_THRESHOLD;
            let mut attrs = Vec::new();
            let time = self.contains_time(&v.ty);
            if time {
                self.flags.borrow_mut().time = true;
                attrs.push(
                    "#[serde(serialize_with = \"crate::model_runtime::timefmt::serialize\")]"
                        .to_owned(),
                );
            }
            let planned = &plan.variants[index];
            let kinds = planned
                .kinds
                .names()
                .into_iter()
                .map(|k| format!("crate::model_runtime::JsonKind::{}", kind_name(k)))
                .collect::<Vec<_>>();
            variants.push(UntaggedVariantView {
                name: self.naming().variant_name(&v.name),
                ty: Self::boxed(self.cx.type_expr(&v.ty).code.to_string(), boxed),
                attrs,
                kinds: format!("&[{}]", kinds.join(", ")),
                shapes: self.shapes_literal(&planned.shapes),
                time,
            });
        }
        let mut attrs = vec![
            "#[derive(Debug, Clone, PartialEq, serde::Serialize)]".to_owned(),
            "#[serde(untagged)]".to_owned(),
        ];
        let allow_deprecated = self.allow_deprecated(def);
        if allow_deprecated {
            attrs.insert(0, crate::attrs::ALLOW_DEPRECATED.to_owned());
        }
        self.deprecated(def.deprecated, &mut attrs);
        let names: Vec<String> = variants.iter().map(|v| v.name.clone()).collect();
        let validate = self.validate_untagged(id, &name, &names, allow_deprecated)?;
        self.cx.render(
            "serde/untagged_union.rs.jinja",
            &UntaggedView {
                allow_deprecated,
                doc: self.doc(def, &[plan.doc().to_owned()]),
                best_fit: plan.best_fit,
                attrs,
                expected: self
                    .naming()
                    .string_literal(&format!("no variant of `{name}` matches the value")),
                variants,
                name,
                validate,
            },
        )
    }

    /// A slice of the runtime's `ObjectShape`.
    fn shapes_literal(&self, shapes: &[ObjectShape]) -> String {
        let list = |names: &mut dyn Iterator<Item = &String>| {
            let names: Vec<_> = names.map(|n| self.naming().string_literal(n)).collect();
            format!("&[{}]", names.join(", "))
        };
        let shapes: Vec<_> = shapes
            .iter()
            .map(|s| {
                let known = match &s.known {
                    KnownKeys::All => "None".to_owned(),
                    KnownKeys::Only(names) => format!("Some({})", list(&mut names.iter())),
                };
                format!("({}, {known})", list(&mut s.required.iter()))
            })
            .collect();
        format!("&[{}]", shapes.join(", "))
    }

    pub(crate) fn set_regex(&self) {
        self.flags.borrow_mut().regex = true;
    }
}

/// Is the field dropped from the struct and written by its `Serialize`
/// (ADR `normalize-fixed-tag-fields`)? Not when the struct keeps extra properties (a decoded tag
/// would land in them and be written twice) or is a form body.
fn fixed_here(def: &TypeDef, s: &StructDef, f: &Field) -> bool {
    f.fixed.as_ref().is_some_and(|v| v.is_string()) && s.additional.is_none() && !def.usage.form
}

/// The `model_runtime::JsonKind` variant of a kind.
fn kind_name(k: JsonKind) -> &'static str {
    match k {
        JsonKind::Boolean => "Bool",
        JsonKind::Integer => "Integer",
        JsonKind::Number => "Number",
        JsonKind::String => "String",
        JsonKind::Array => "Array",
        JsonKind::Object => "Object",
        JsonKind::Null => "Null",
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_testkit::views::assert_view;

    fn set() -> geirs_plugin::TemplateSet {
        geirs_plugin::TemplateSet::new(TEMPLATES, None, &mut Diagnostics::default()).unwrap()
    }

    #[test]
    fn struct_view_matches_its_template() {
        let view = StructView {
            name: "Pet".to_owned(),
            doc: vec!["/// A pet.".to_owned()],
            attrs: vec!["#[derive(Debug)]".to_owned()],
            newtype: String::new(),
            fixed: Vec::new(),
            fields: vec![
                FieldView {
                    name: "id".to_owned(),
                    ty: "i64".to_owned(),
                    doc: vec!["/// The id.".to_owned()],
                    rename: "\"ID\"".to_owned(),
                    flatten: false,
                    default: true,
                    skip_none: true,
                    skip_serializing: false,
                    with: "crate::model_runtime::double_option".to_owned(),
                    with_decode_only: false,
                    deprecated: true,
                },
                FieldView {
                    name: "ro".to_owned(),
                    ty: "i64".to_owned(),
                    doc: vec![],
                    rename: String::new(),
                    flatten: false,
                    default: false,
                    skip_none: false,
                    skip_serializing: true,
                    with: "crate::model_runtime::timefmt".to_owned(),
                    with_decode_only: true,
                    deprecated: false,
                },
                FieldView {
                    name: "extra".to_owned(),
                    ty: "BTreeMap<String, i64>".to_owned(),
                    doc: vec![],
                    rename: String::new(),
                    flatten: true,
                    default: false,
                    skip_none: false,
                    skip_serializing: false,
                    with: String::new(),
                    with_decode_only: false,
                    deprecated: false,
                },
                FieldView {
                    name: "bare".to_owned(),
                    ty: "i64".to_owned(),
                    doc: vec![],
                    rename: String::new(),
                    flatten: false,
                    default: false,
                    skip_none: false,
                    skip_serializing: false,
                    with: String::new(),
                    with_decode_only: false,
                    deprecated: false,
                },
            ],
            validate: String::new(),
        };
        let out = assert_view(&set(), "serde/struct.rs.jinja", &view, &[]);
        let expected = "\
/// A pet.
#[derive(Debug)]
pub struct Pet {
    /// The id.
    #[serde(rename = \"ID\", default, skip_serializing_if = \"Option::is_none\", with = \"crate::model_runtime::double_option\")]
    #[deprecated]
    pub id: i64,
    #[serde(skip_serializing, deserialize_with = \"crate::model_runtime::timefmt::deserialize\")]
    pub ro: i64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, i64>,
    pub bare: i64,
}

";
        assert_eq!(out, expected);
    }
}
