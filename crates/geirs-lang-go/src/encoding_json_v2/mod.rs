//! The `encoding-json-v2` model backend (standard library only).
//!
//! Every IR type becomes one declaration, in `models_<stem>.go` for its unit
//! of the shared split plan ([`layout`]); `models.go` holds the package doc
//! and the inlined helpers the declarations use go to `model_runtime.go`. Rust code here builds **view
//! models** (names, types, finished lines of code); the templates in
//! `templates/encoding-json-v2/` lay them out.
//!
//! # Mapping
//!
//! | IR | Go |
//! |---|---|
//! | struct | `struct` with `json` tags; unknown properties are ignored; read-only fields, `Nullable[T]` fields, `additional` and tag-unsafe wire names get an explicit `MarshalJSON` built on `objectWriter`; needed keys, `additional` and tag-unsafe wire names get an `UnmarshalJSONFrom` that fails on a missing key or a wrong `null` |
//! | `additional` | `AdditionalProperties map[string]T` (`json:"-"`, handled by the explicit methods) |
//! | string enum | `type X string` + `const` values + `IsKnown()`; open enums need nothing else (any string decodes and re-encodes); closed ones reject unknown values in `UnmarshalJSON` |
//! | integer enum | `type X int64` (`uint64` when unsigned): wide on purpose, so unknown values of open enums fit |
//! | tagged union | `struct { Value XVariant }` with a sealed interface (`isX()`), `MarshalJSON`/`UnmarshalJSON` that peek at the tag (internal, adjacent) or the single key (external); payload structs implement the interface directly, unit variants and non-struct payloads get a generated type; open unions decode unknown tags into `XUnknown{Tag, Raw}` |
//! | untagged union | `struct` with one pointer field per variant; `fit` methods check the raw JSON (needed keys, `null`, dropped keys), also in nested types, and each variant decodes at most once, the best fit first |
//! | alias | `type X = T` (a defined type `type X []X` when the alias is recursive through a collection) |
//! | form-only struct with a bytes field | plain struct, no tags, bytes as `FileUpload` |
//!
//! # Nullable matrix (`docs/ir.md` §6)
//!
//! | presence | nullable | `nullable = "pointer"` (default) | `nullable = "generic"` |
//! |---|---|---|---|
//! | required | no | `T` `json:"x"` | same |
//! | required | yes | `*T` `json:"x"` (`nil` ⇄ `null`) | same |
//! | optional | no | `*T` `json:"x,omitzero"` (an explicit `MarshalJSON` when `T` can have `IsZero`) | same |
//! | optional | yes | `*T` `json:"x,omitzero"`: absent and `null` both decode to `nil` and re-encode as absent (a documented limit) | `Nullable[T]`: absent, `null` and a value stay apart |
//!
//! Optional fields use a pointer for every `T`, slices and maps included,
//! so an empty array stays distinct from an absent one.
//!
//! Read-only fields are decoded and never encoded. Direct recursion
//! (`recursive_via` with `through_collection: false`) puts a pointer on the
//! field when the target is a struct.

pub mod codec;
mod fit;
pub mod layout;
use crate::docs;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use geirs_core::diag::codes;
use geirs_core::{
    Diagnostic, EnumRepr, EnumValue, Field, KnownKeys, Presence, Primitive, Slot, StringFormat,
    TagStyle, TypeDef, TypeId, TypeKind, TypeRef, VariantPayload, type_refs_of_operation,
    type_refs_of_type, walk_type_ref,
};
use geirs_plugin::untagged::PlanOptions;
use geirs_plugin::{Dedupe, EmitCtx, ModelBackend, ModelCap, Output, Result, Template};
use serde::Serialize;

pub use codec::JsonCodec;

use crate::imports::{import_specs, may_import};
use crate::naming::{RUNTIME_NAMES, quote};
use crate::options::{GoOptions, NullableStrategy};
use crate::types::{GOOGLE_UUID, is_uint8, resolve};

/// The `encoding-json-v2` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct EncodingJsonV2Backend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "encoding-json-v2/models.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/models.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/unit.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/unit.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/_macros.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/_macros.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/struct.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/struct.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/alias.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/alias.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/enum.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/enum.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/tagged_union.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/tagged_union.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/untagged_union.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/untagged_union.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/tuple.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/tuple.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/fit.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/fit.go.jinja"),
    },
    Template {
        name: "encoding-json-v2/model_runtime.go.jinja",
        source: include_str!("../../templates/encoding-json-v2/model_runtime.go.jinja"),
    },
];

impl ModelBackend for EncodingJsonV2Backend {
    fn id(&self) -> &'static str {
        "encoding-json-v2"
    }

    fn description(&self) -> &'static str {
        "encoding/json/v2 structs (Go 1.27 or later) with custom JSON methods for unions, open enums and nullable fields. Standard library only"
    }

    fn provides(&self) -> &'static [ModelCap] {
        // `TriStateNull` depends on the `nullable` option, `Validation` is
        // not implemented: neither is claimed.
        &[
            ModelCap::JsonCodec,
            ModelCap::TextCodec,
            ModelCap::FormModels,
            ModelCap::OpenEnums,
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
        &JsonCodec
    }
}

/// Which optional runtime parts the models use.
#[derive(Debug, Default)]
struct Flags {
    object: bool,
    fields: bool,
    tagged: bool,
    untagged: bool,
    tagged_fit: bool,
    tuple: bool,
    closed_enum: bool,
    nullable: bool,
    file_upload: bool,
}

pub(crate) struct Gen<'a> {
    pub(crate) cx: &'a EmitCtx<'a>,
    opts: GoOptions,
    generic: bool,
    taken: RefCell<BTreeSet<String>>,
    imports: RefCell<BTreeSet<String>>,
    flags: RefCell<Flags>,
    /// The types that need a `fit` method ([`fit`]).
    fitted: RefCell<BTreeSet<TypeId>>,
}

/// The top-level names `model_runtime.go.jinja` declares when the sections that
/// `on` names are rendered. It mirrors the template: an ejected
/// `model_runtime.go.jinja` that declares other names is not covered.
fn runtime_names(on: impl Fn(&str) -> bool) -> Vec<&'static str> {
    let mut names = vec!["encodeJSON", "decodeJSON"];
    let sections: &[(bool, &[&str])] = &[
        (on("text"), &["encodeText", "decodeText"]),
        (on("file_upload"), &["FileUpload"]),
        (on("date"), &["Date", "DateOf"]),
        (
            on("nullable"),
            &[
                "nullableState",
                "nullableAbsent",
                "nullableIsNull",
                "nullableHasValue",
                "Nullable",
                "NullableValue",
                "NullableNull",
            ],
        ),
        (on("nullable") || on("untagged"), &["isNull"]),
        (on("object"), &["objectWriter", "addOptional", "addExtra"]),
        (on("object") && on("nullable"), &["addNullable"]),
        (on("fields"), &["fieldRule", "decodeFields", "decodeExtra"]),
        (
            on("tagged"),
            &[
                "decodeObject",
                "errNoPayload",
                "unknownTag",
                "decodeVariant",
                "tagValue",
                "decodeInternal",
                "decodeExternal",
                "decodeAdjacent",
                "encodeInternal",
                "encodePair",
                "encodeBare",
                "encodeExternal",
                "encodeAdjacent",
            ],
        ),
        (on("tagged") || on("untagged"), &["errNoVariant"]),
        (
            on("untagged"),
            &[
                "fitFunc",
                "keyRule",
                "anyFit",
                "objectFit",
                "arrayFit",
                "checkFit",
                "dataFit",
                "objectShape",
                "attempt",
                "objectScore",
                "hasKeys",
                "decodeBestFit",
                "decodeAs",
                "errNoMatch",
            ],
        ),
        (
            on("untagged") && on("tagged_fit"),
            &["internalFit", "externalFit", "adjacentFit"],
        ),
        (on("tuple"), &["decodeTuple", "decodeItem"]),
        (on("closed_enum"), &["unknownValue"]),
    ];
    for (rendered, declared) in sections {
        if *rendered {
            names.extend_from_slice(declared);
        }
    }
    names
}

#[derive(Serialize)]
struct ModelsView {
    package: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct UnitView {
    package: String,
    imports: Vec<String>,
    items: Vec<String>,
}

#[derive(Serialize)]
struct StructView {
    name: String,
    doc: Vec<String>,
    fields: Vec<FieldView>,
    custom_marshal: bool,
    marshal: Vec<String>,
    custom_unmarshal: bool,
    unmarshal: Vec<String>,
    extra: String,
    fixed: Vec<FixedView>,
}

/// A fixed field (ADR `normalize-fixed-tag-fields`): no struct field, a constant method.
#[derive(Serialize)]
struct FixedView {
    name: String,
    /// The Go string literal of the value.
    value: String,
    wire: String,
}

#[derive(Serialize)]
struct FieldView {
    name: String,
    ty: String,
    /// The field has a `json:"…"` struct tag (not a form-only field).
    tagged: bool,
    /// The tag is `json:"-"`: the generated `MarshalJSON` and `UnmarshalJSONFrom`
    /// handle the field.
    skipped: bool,
    /// The wire name written in the tag (only read when `tagged` and not `skipped`).
    wire: String,
    omitzero: bool,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct AliasView {
    name: String,
    doc: Vec<String>,
    eq: bool,
    target: String,
}

#[derive(Serialize)]
struct EnumView {
    name: String,
    doc: Vec<String>,
    base: String,
    consts: Vec<ConstView>,
    known: String,
    closed: bool,
}

#[derive(Serialize)]
struct ConstView {
    name: String,
    value: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct UnionView {
    name: String,
    doc: Vec<String>,
    iface: String,
    iface_doc: Vec<String>,
    marker: String,
    open: bool,
    unknown: String,
    style: &'static str,
    tag: String,
    content: String,
    uses_v: bool,
    uses_payload: bool,
    variants: Vec<UnionVariantView>,
}

#[derive(Serialize)]
struct UnionVariantView {
    /// The Go type implementing the interface (the case label).
    ty: String,
    tag_lit: String,
    /// `plain` (the payload type itself), `wrapper` (a generated struct with
    /// a `Value` field) or `unit` (a generated empty struct).
    kind: &'static str,
    /// The type decoded from the payload (`plain`: `ty`; `wrapper`: the
    /// type of `Value`).
    value_ty: String,
    decl: bool,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct TupleView {
    name: String,
    doc: Vec<String>,
    fields: Vec<TupleFieldView>,
}

#[derive(Serialize)]
struct TupleFieldView {
    name: String,
    ty: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct UntaggedView {
    name: String,
    doc: Vec<String>,
    fields: Vec<UntaggedFieldView>,
}

#[derive(Serialize)]
struct UntaggedFieldView {
    name: String,
    ty: String,
    fit: String,
    shapes: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct FitView {
    name: String,
    fit: String,
}

/// `true` when `name` can be a name in a `json:"…"` struct tag that
/// `encoding/json/v2` takes unquoted, and is not `-`.
pub(crate) fn tag_safe(name: &str) -> bool {
    !name.is_empty()
        && name != "-"
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "!#$%&()*+-./:;<=>?@[]^_{|}~ ".contains(c))
}

impl<'a> Gen<'a> {
    pub(crate) fn new(cx: &'a EmitCtx<'a>) -> Result<Self> {
        let opts: GoOptions = cx.options()?;
        let generic = opts.nullable == NullableStrategy::Generic;
        Ok(Self {
            cx,
            opts,
            generic,
            taken: RefCell::new(BTreeSet::new()),
            imports: RefCell::new(BTreeSet::new()),
            flags: RefCell::new(Flags::default()),
            fitted: RefCell::new(BTreeSet::new()),
        })
    }

    fn naming(&self) -> &dyn geirs_plugin::Naming {
        self.cx.naming()
    }

    fn type_name(&self, def: &TypeDef) -> String {
        self.naming().type_name(&def.name)
    }

    fn unique(&self, base: &str) -> String {
        Dedupe::Number.claim(&mut self.taken.borrow_mut(), base)
    }

    fn need(&self, import: &str) {
        self.imports.borrow_mut().insert(import.to_owned());
    }

    /// A type expression, recording its imports.
    fn ty(&self, ty: &TypeRef) -> String {
        let e = self.cx.type_expr(ty);
        self.imports.borrow_mut().extend(e.imports);
        e.code.to_string()
    }

    fn field_ty(&self, f: &Field) -> String {
        let e = self.cx.field_type_expr(f);
        self.imports.borrow_mut().extend(e.imports);
        e.code.to_string()
    }

    /// The type of a form-only struct field: bytes become `FileUpload`.
    fn form_type(&self, ty: &TypeRef) -> String {
        match ty {
            TypeRef::Primitive(Primitive::Binary) => {
                self.flags.borrow_mut().file_upload = true;
                "FileUpload".to_owned()
            }
            TypeRef::Array { items } if is_uint8(self.cx, items) => "[]uint16".to_owned(),
            TypeRef::Array { items } => format!("[]{}", self.form_type(items)),
            TypeRef::Map { values } => format!("map[string]{}", self.form_type(values)),
            TypeRef::Nullable { inner } => format!("*{}", self.form_type(inner)),
            other => self.ty(other),
        }
    }

    fn emit(&self, out: &mut Output) -> Result<()> {
        let cx = self.cx;
        // Reserve every type name (and the names `model_runtime.go` declares) so
        // generated helper names never clash with a schema.
        {
            let mut taken = self.taken.borrow_mut();
            taken.extend(RUNTIME_NAMES.iter().map(|s| (*s).to_owned()));
            let mut by_name: BTreeMap<String, &TypeId> = BTreeMap::new();
            for (id, def) in &cx.ir.types {
                if cx.type_override(id).is_some() {
                    continue;
                }
                let name = self.naming().type_name(&def.name);
                if let Some(prev) = by_name.insert(name.clone(), id) {
                    cx.emit(Diagnostic::new(
                        codes::E_NAME_COLLISION,
                        Some(&def.source),
                        format!("the types `{prev}` and `{id}` are both named `{name}` in Go"),
                    ));
                }
                taken.insert(name);
            }
        }
        if cx.common_options().validation == geirs_plugin::Validation::On {
            cx.warn(
                codes::W_VALIDATION_UNSUPPORTED,
                None,
                "the `encoding-json-v2` backend does not generate validation; constraints stay in the doc comments",
            );
        }
        for (key, o) in &cx.target.types {
            if o.import
                .to_vec()
                .iter()
                .any(|i| may_import(i, "encoding/json"))
            {
                cx.emit(
                    Diagnostic::new(
                        codes::E_TYPE_OVERRIDE_IMPORT,
                        None,
                        format!("the `[targets.types]` override of `{key}` imports `encoding/json`, or its import has a `\\`"),
                    )
                    .with_hint("use a type from `encoding/json/v2` or `encoding/json/jsontext` (`jsontext.Value` for raw JSON)"),
                );
            }
        }
        let mut items: BTreeMap<TypeId, (String, BTreeSet<String>)> = BTreeMap::new();
        let mut all_imports = BTreeSet::new();
        for (id, def) in &cx.ir.types {
            if cx.type_override(id).is_some() {
                continue;
            }
            self.imports.borrow_mut().clear();
            let mut code = match &def.kind {
                TypeKind::Struct(_) => self.struct_item(def)?,
                TypeKind::Alias(a) => self.alias_item(def, &a.target)?,
                TypeKind::Enum(_) => self.enum_item(def)?,
                TypeKind::TaggedUnion(_) => self.union_item(def)?,
                TypeKind::UntaggedUnion(_) => self.untagged_item(def)?,
                TypeKind::Tuple(_) => self.tuple_item(def)?,
            };
            code.push_str(&cx.after_type(id, def)?);
            let imports = self.imports.take();
            all_imports.extend(imports.iter().cloned());
            items.insert(id.clone(), (code, imports));
        }
        self.add_fit_methods(&mut items)?;
        let info = &cx.ir.info;
        let package = crate::project::package_name(self.cx, &self.opts);
        let mut doc = vec![format!(
            "// Package {package} holds the models of {} {}.",
            info.title.replace('\n', " "),
            info.version.replace('\n', " ")
        )];
        doc.push("//".to_owned());
        doc.push("// One declaration per schema of the spec, standalone ones included.".to_owned());
        let models = cx.render(
            "encoding-json-v2/models.go.jinja",
            &ModelsView {
                package: package.clone(),
                doc,
            },
        )?;
        out.add("models.go", models)?;
        for (stem, ids) in &layout::layout(cx) {
            let mut imports = BTreeSet::new();
            let mut codes = Vec::new();
            for id in ids {
                if let Some((code, used)) = items.remove(id) {
                    imports.extend(used);
                    codes.push(code);
                }
            }
            let file = cx.render(
                "encoding-json-v2/unit.go.jinja",
                &UnitView {
                    package: package.clone(),
                    imports: import_specs(&imports),
                    items: codes,
                },
            )?;
            out.add(format!("{}{stem}.go", layout::FILE_PREFIX), file)?;
        }
        let (runtime, runtime_names) = self.runtime(&package)?;
        out.add("model_runtime.go", runtime)?;
        for name in self.taken.borrow().iter() {
            if !RUNTIME_NAMES.contains(&name.as_str()) {
                out.declare(name.clone());
            }
        }
        for name in runtime_names {
            out.declare(name);
        }
        if all_imports.contains(GOOGLE_UUID) {
            out.require_dependency(GOOGLE_UUID, "v1.6.0")?;
        }
        Ok(())
    }

    /// Appends the `fit` methods that the untagged unions call, directly or
    /// through other ones.
    fn add_fit_methods(
        &self,
        items: &mut BTreeMap<TypeId, (String, BTreeSet<String>)>,
    ) -> Result<()> {
        let mut todo = self.fitted.take();
        let mut done = BTreeSet::new();
        while let Some(id) = todo.pop_first() {
            if !done.insert(id.clone()) {
                continue;
            }
            if let (Some(fit), Some(def), Some((code, imports))) = (
                self.fit_body(&id, &mut todo),
                self.cx.ir.types.get(&id),
                items.get_mut(&id),
            ) {
                code.push_str(&self.cx.render(
                    "encoding-json-v2/fit.go.jinja",
                    &FitView {
                        name: self.type_name(def),
                        fit,
                    },
                )?);
                imports.insert("encoding/json/jsontext".to_owned());
            }
        }
        Ok(())
    }

    /// Renders `model_runtime.go`: the parts the models use, with exactly the
    /// imports its (non-comment) code needs, and the names it declares.
    fn runtime(&self, package: &str) -> Result<(String, Vec<&'static str>)> {
        let ir = self.cx.ir;
        let flags = self.flags.borrow();
        let mut date = false;
        let mut note = |t: &TypeRef| {
            walk_type_ref(t, &mut |r, _| {
                if matches!(
                    r,
                    TypeRef::Primitive(Primitive::String {
                        format: Some(geirs_core::StringFormat::Date)
                    })
                ) {
                    date = true;
                }
            });
        };
        for def in ir.types.values() {
            for (_, t) in type_refs_of_type(&def.kind) {
                note(t);
            }
        }
        for op in &ir.operations {
            for t in type_refs_of_operation(op) {
                note(t);
            }
        }
        let view = |imports: Vec<String>| {
            serde_json::json!({
                "package": package,
                "imports": imports,
                "text": !ir.operations.is_empty(),
                "date": date,
                "nullable": flags.nullable,
                "file_upload": flags.file_upload,
                "object": flags.object,
                "fields": flags.fields,
                "tagged": flags.tagged,
                "untagged": flags.untagged,
                "tagged_fit": flags.tagged_fit,
                "tuple": flags.tuple,
                "closed_enum": flags.closed_enum,
            })
        };
        let first = self
            .cx
            .render("encoding-json-v2/model_runtime.go.jinja", &view(Vec::new()))?;
        let code: String = first
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut needed = BTreeSet::new();
        for (token, import) in [
            ("bytes.", "bytes"),
            ("errors.", "errors"),
            ("fmt.", "fmt"),
            ("json.", "encoding/json/v2"),
            ("jsontext.", "encoding/json/jsontext"),
            ("sort.", "sort"),
            ("time.", "time"),
        ] {
            if code.contains(token) {
                needed.insert(import.to_owned());
            }
        }
        let sections = view(import_specs(&needed));
        let text = self
            .cx
            .render("encoding-json-v2/model_runtime.go.jinja", &sections)?;
        let names = runtime_names(|s| sections[s].as_bool().unwrap_or(false));
        Ok((text, names))
    }

    // -- shared helpers ------------------------------------------------------

    /// Doc comment lines of a type: its doc, constraints, `extra`
    /// paragraphs and the deprecation notice.
    fn doc(&self, def: &TypeDef, extra: &[String]) -> Vec<String> {
        let mut extra = extra.to_vec();
        if let Some(c) = docs::constraints_line(&def.constraints) {
            extra.push(c);
        }
        if def.deprecated {
            extra.push(docs::deprecated_paragraph("type"));
        }
        docs::comment(&def.doc, &extra)
    }

    fn direct_edge(def: &TypeDef, member: &Slot) -> bool {
        def.recursive_via
            .iter()
            .any(|e| &e.slot == member && !e.through_collection)
    }

    /// `true` when a value of type `id` held inline could make the holder
    /// infinitely large (a struct, a tuple, or an alias of one).
    fn needs_indirection(&self, id: &TypeId, depth: usize) -> bool {
        if self.cx.type_override(id).is_some() {
            return true;
        }
        match self.cx.ir.types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Struct(_) | TypeKind::Tuple(_)) => true,
            Some(TypeKind::Alias(a)) if depth < 16 => match &a.target {
                TypeRef::Named { id } => self.needs_indirection(id, depth + 1),
                _ => false,
            },
            _ => false,
        }
    }

    // -- structs ---------------------------------------------------------------

    /// Whether the Go type of `f` can have an `IsZero` method: `time.Time`
    /// has one, and so can a type from `[targets.types]`.
    fn may_have_is_zero(&self, f: &Field) -> bool {
        self.cx.has_pointer_override(&f.source)
            || match resolve(self.cx, &f.ty) {
                None => true,
                Some(ty) => matches!(
                    ty,
                    TypeRef::Primitive(Primitive::String {
                        format: Some(StringFormat::DateTime)
                    })
                ),
            }
    }

    fn struct_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Struct(s) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        // Form-only types holding files have no JSON codec (decision 15).
        let form_only = def.usage.form
            && !def.usage.json
            && s.fields.iter().any(|f| geirs_core::contains_binary(&f.ty));
        let mut names = BTreeSet::new();
        let mut fields = Vec::new();
        let mut marshal = Vec::new();
        let mut unmarshal = Vec::new();
        let mut custom_marshal = false;
        let mut custom_unmarshal = s.fields.iter().any(|f| self.is_needed(s, f));
        let mut extra_fn = "nil".to_owned();
        let mut fixed = Vec::new();
        for f in &s.fields {
            let fname = Dedupe::Number.claim(&mut names, &self.naming().field_name(&f.name));
            if let Some(serde_json::Value::String(value)) = &f.fixed
                && !form_only
                && !def.usage.form
            {
                custom_marshal = true;
                let wire = quote(&f.wire_name);
                marshal.push(format!("w.add({wire}, {})", quote(value)));
                unmarshal.push(format!("{{{}}}", self.key_rule(s, f)));
                fixed.push(FixedView {
                    name: fname,
                    value: quote(value),
                    wire: f.wire_name.clone(),
                });
                continue;
            }
            let wire = quote(&f.wire_name);
            let safe = tag_safe(&f.wire_name);
            let (ty, uses_nullable) = self.field_type(def, f, form_only);
            let tagged = !form_only;
            let skipped = tagged && !safe;
            if skipped {
                custom_marshal = true;
                custom_unmarshal = true;
            }
            if !form_only {
                if uses_nullable {
                    custom_marshal = true;
                    self.flags.borrow_mut().nullable = true;
                }
                if f.read_only {
                    custom_marshal = true;
                } else if f.presence == Presence::Required {
                    marshal.push(format!("w.add({wire}, v.{fname})"));
                } else if uses_nullable {
                    marshal.push(format!("addNullable(&w, {wire}, v.{fname})"));
                } else {
                    // `omitzero` also leaves out a pointer to a value whose
                    // `IsZero` is true.
                    custom_marshal |= self.may_have_is_zero(f);
                    marshal.push(format!("addOptional(&w, {wire}, v.{fname})"));
                }
                unmarshal.push(format!("{{{}, dst: &out.{fname}}}", self.key_rule(s, f)));
            }
            let mut extra = geirs_plugin::view::field_notes(f, &str::to_owned, "encoded");
            if f.presence == Presence::Optional && f.nullable && !self.generic && !form_only {
                extra.push(
                    "Absent and null both decode to nil and encode as absent (nullable = \"pointer\")."
                        .into(),
                );
            }
            if f.deprecated {
                extra.push(docs::deprecated_paragraph("field"));
            }
            fields.push(FieldView {
                name: fname,
                ty,
                tagged,
                skipped,
                wire: f.wire_name.clone(),
                omitzero: f.presence == Presence::Optional,
                doc: docs::comment(&f.doc, &extra),
            });
        }
        if let Some(additional) = &s.additional {
            let fname = Dedupe::Number.claim(&mut names, "AdditionalProperties");
            let value = if form_only {
                self.form_type(additional)
            } else {
                self.ty(additional)
            };
            if !form_only {
                custom_marshal = true;
                custom_unmarshal = true;
                marshal.push(format!("addExtra(&w, v.{fname})"));
                extra_fn = format!("decodeExtra(dec, &out.{fname})");
            }
            fields.push(FieldView {
                name: fname,
                ty: format!("map[string]{value}"),
                tagged: !form_only,
                skipped: true,
                wire: String::new(),
                omitzero: false,
                doc: vec!["// Properties not declared by the schema.".to_owned()],
            });
        }
        if form_only {
            custom_marshal = false;
            custom_unmarshal = false;
        }
        if custom_marshal {
            self.flags.borrow_mut().object = true;
        }
        if custom_unmarshal {
            self.flags.borrow_mut().fields = true;
            self.need("encoding/json/jsontext");
        }
        let mut extra = Vec::new();
        if form_only {
            extra.push(
                "Sent as a form body only (multipart or form-urlencoded); it has no JSON encoding."
                    .to_owned(),
            );
        }
        self.cx.render(
            "encoding-json-v2/struct.go.jinja",
            &StructView {
                name,
                doc: self.doc(def, &extra),
                fields,
                custom_marshal,
                marshal,
                custom_unmarshal,
                unmarshal,
                extra: extra_fn,
                fixed,
            },
        )
    }

    /// The Go type of a field and whether it is a `Nullable[T]`.
    fn field_type(&self, def: &TypeDef, f: &Field, form_only: bool) -> (String, bool) {
        let value = if form_only {
            self.form_type(&f.ty)
        } else {
            self.field_ty(f)
        };
        let direct = matches!(f.ty, TypeRef::Named { .. })
            && Self::direct_edge(
                def,
                &Slot::Field {
                    wire_name: f.wire_name.clone(),
                },
            )
            && matches!(&f.ty, TypeRef::Named { id } if self.needs_indirection(id, 0));
        let inline = if direct {
            format!("*{value}")
        } else {
            value.clone()
        };
        match (f.presence, f.nullable) {
            (Presence::Required, false) => (inline, false),
            // The pointer is the indirection.
            (Presence::Required, true) | (Presence::Optional, false) => {
                (format!("*{value}"), false)
            }
            (Presence::Optional, true) if self.generic && !form_only => {
                (format!("Nullable[{inline}]"), true)
            }
            (Presence::Optional, true) => (format!("*{value}"), false),
        }
    }

    // -- tuples ----------------------------------------------------------------

    /// A struct with one field per position (`Item0`, `Item1`, ...) whose
    /// JSON form is an array of exactly that many items.
    fn tuple_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Tuple(t) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        self.flags.borrow_mut().tuple = true;
        let mut names = BTreeSet::new();
        let fields = t
            .items
            .iter()
            .map(|item| {
                let mut extra = Vec::new();
                if let Some(c) = docs::constraints_line(&item.constraints) {
                    extra.push(c);
                }
                TupleFieldView {
                    name: Dedupe::Number.claim(&mut names, &self.naming().field_name(&item.name)),
                    ty: self.ty(&item.ty),
                    doc: docs::comment(&item.doc, &extra),
                }
            })
            .collect();
        let extra = vec![
            "A JSON array of exactly this many items; any other length fails to decode.".to_owned(),
        ];
        self.cx.render(
            "encoding-json-v2/tuple.go.jinja",
            &TupleView {
                name,
                doc: self.doc(def, &extra),
                fields,
            },
        )
    }

    // -- aliases ---------------------------------------------------------------

    /// A recursive alias through a collection cannot be a Go alias
    /// (`type T = []T` is invalid): it becomes a defined type.
    fn is_go_alias(def: &TypeDef, target: &TypeRef) -> bool {
        def.recursive_via.is_empty() || matches!(target, TypeRef::Named { .. })
    }

    fn alias_item(&self, def: &TypeDef, target: &TypeRef) -> Result<String> {
        let name = self.type_name(def);
        let ty = self.ty(target);
        let eq = Self::is_go_alias(def, target);
        self.cx.render(
            "encoding-json-v2/alias.go.jinja",
            &AliasView {
                name,
                doc: self.doc(def, &[]),
                eq,
                target: ty,
            },
        )
    }

    // -- enums -----------------------------------------------------------------

    fn enum_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Enum(e) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        let base = match e.repr {
            EnumRepr::String => "string",
            EnumRepr::Integer { signed: true, .. } => "int64",
            EnumRepr::Integer { signed: false, .. } => "uint64",
        };
        let mut consts = Vec::new();
        for v in &e.variants {
            let cname = self.unique(&format!("{name}{}", self.naming().variant_name(&v.name)));
            consts.push(ConstView {
                name: cname,
                value: match &v.value {
                    EnumValue::String(s) => quote(s),
                    EnumValue::Integer(i) => i.to_string(),
                },
                doc: docs::comment(&v.doc, &[]),
            });
        }
        let known = consts
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let closed = !e.open;
        if closed {
            self.flags.borrow_mut().closed_enum = true;
            self.need("encoding/json/v2");
        }
        self.cx.render(
            "encoding-json-v2/enum.go.jinja",
            &EnumView {
                name,
                doc: self.doc(def, &[]),
                base: base.to_owned(),
                consts,
                known,
                closed,
            },
        )
    }

    // -- tagged unions ---------------------------------------------------------

    fn union_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::TaggedUnion(u) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        let marker = format!("is{name}");
        let iface = self.unique(&format!("{name}Variant"));
        let unknown = if u.open {
            self.need("encoding/json/jsontext");
            self.unique(&format!("{name}Unknown"))
        } else {
            String::new()
        };
        self.flags.borrow_mut().tagged = true;
        let mut used: BTreeSet<TypeId> = BTreeSet::new();
        let mut variants = Vec::new();
        for v in &u.variants {
            let vname = self.naming().variant_name(&v.name);
            let wrapper_name = || self.unique(&format!("{name}{vname}"));
            let (kind, ty, value_ty, decl) = match &v.payload {
                VariantPayload::Unit => ("unit", wrapper_name(), String::new(), true),
                VariantPayload::Struct { id } | VariantPayload::Union { id } => {
                    let named = TypeRef::Named { id: id.clone() };
                    if self.cx.type_override(id).is_some() || !used.insert(id.clone()) {
                        // Overridden, or a payload shared by several tags:
                        // a wrapper tells the variants apart.
                        ("wrapper", wrapper_name(), self.ty(&named), true)
                    } else {
                        let t = self.ty(&named);
                        ("plain", t.clone(), t, false)
                    }
                }
                VariantPayload::Value { ty } => ("wrapper", wrapper_name(), self.ty(ty), true),
            };
            variants.push(UnionVariantView {
                ty,
                tag_lit: quote(&v.tag_value),
                kind,
                value_ty,
                decl,
                doc: docs::comment(&v.doc, &[]),
            });
        }
        let (style, tag, content) = match &u.style {
            TagStyle::Internal { tag } => ("internal", quote(tag), String::new()),
            TagStyle::External => ("external", String::new(), String::new()),
            TagStyle::Adjacent { tag, content } => ("adjacent", quote(tag), quote(content)),
        };
        let mut all: Vec<String> = variants.iter().map(|v| v.ty.clone()).collect();
        if !unknown.is_empty() {
            all.push(unknown.clone());
        }
        let wire = match &u.style {
            TagStyle::Internal { tag } => {
                format!("Tagged by the {tag:?} property, next to the variant's fields.")
            }
            TagStyle::External => {
                "Tagged by the single key of an object (a bare string for variants without data)."
                    .to_owned()
            }
            TagStyle::Adjacent { tag, content } => {
                format!("Tagged by the {tag:?} property; the data is in {content:?}.")
            }
        };
        let mut extra = vec![wire];
        extra.push(format!(
            "Set Value to one of the variant types (values, not pointers): {}.",
            all.join(", ")
        ));
        if u.open {
            extra.push(format!(
                "Decoding a tag this client does not know gives {unknown}, which encodes back unchanged."
            ));
        }
        let uses_payload = variants.iter().any(|v| v.kind != "unit");
        let uses_v = u.open || variants.iter().any(|v| v.kind != "unit");
        self.cx.render(
            "encoding-json-v2/tagged_union.go.jinja",
            &UnionView {
                doc: self.doc(def, &extra),
                iface_doc: docs::lines_to_comment(&[format!(
                    "{iface} is implemented by every variant of {name}."
                )]),
                name,
                iface,
                marker,
                open: u.open,
                unknown,
                style,
                tag,
                content,
                uses_v,
                uses_payload,
                variants,
            },
        )
    }

    // -- untagged unions -------------------------------------------------------

    fn untagged_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::UntaggedUnion(u) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.type_name(def);
        self.flags.borrow_mut().untagged = true;
        let plan = self.cx.untagged_plan(u, &PlanOptions::default());
        let strings = |names: Vec<&str>| {
            let names: Vec<_> = names
                .into_iter()
                .map(|n| self.naming().string_literal(n))
                .collect();
            format!("[]string{{{}}}", names.join(", "))
        };
        let mut names = BTreeSet::new();
        let mut fields = Vec::new();
        for (index, v) in u.variants.iter().enumerate() {
            let of_variant = &plan.variants[index].shapes;
            let shapes_lit = if of_variant.is_empty() {
                "nil".to_owned()
            } else {
                let items: Vec<_> = of_variant
                    .iter()
                    .map(|s| {
                        let known = match &s.known {
                            KnownKeys::All => "nil".to_owned(),
                            KnownKeys::Only(names) => {
                                strings(names.iter().map(String::as_str).collect())
                            }
                        };
                        let required = strings(s.required.iter().map(String::as_str).collect());
                        format!("{{required: {required}, known: {known}}}")
                    })
                    .collect();
                format!("[]objectShape{{{}}}", items.join(", "))
            };
            let fit = self
                .fit(&v.ty, &mut self.fitted.borrow_mut())
                .unwrap_or_else(|| "nil".to_owned());
            let fname = Dedupe::Number.claim(&mut names, &self.naming().variant_name(&v.name));
            // A nullable variant is just its inner type: the field is a
            // pointer already.
            let inner_ref = match &v.ty {
                TypeRef::Nullable { inner } => inner.as_ref(),
                other => other,
            };
            let inner = self.ty(inner_ref);
            fields.push(UntaggedFieldView {
                name: fname,
                ty: format!("*{inner}"),
                fit,
                shapes: shapes_lit,
                doc: Vec::new(),
            });
        }
        let extra = vec![
            "Untagged: decoding keeps the variant that fits and knows the most of the object's keys. Among equal ones, it keeps the one that drops the fewest nested keys, then the first. Encoding writes the first field that is set."
                .to_owned(),
        ];
        self.cx.render(
            "encoding-json-v2/untagged_union.go.jinja",
            &UntaggedView {
                doc: self.doc(def, &extra),
                name,
                fields,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_names() {
        assert!(tag_safe("user_id"));
        assert!(tag_safe("a.b"));
        assert!(tag_safe("with space"));
        assert!(tag_safe("écoute"));
        assert!(!tag_safe(""));
        assert!(!tag_safe("-"));
        assert!(!tag_safe("a,b"));
        assert!(!tag_safe("a\"b"));
        assert!(!tag_safe("a`b"));
        assert!(!tag_safe("a\\b"));
        assert!(!tag_safe("it's"));
    }

    #[test]
    fn import_groups() {
        let set: BTreeSet<String> = ["time", "github.com/google/uuid", "encoding/json/v2"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            import_specs(&set),
            [
                "\"encoding/json/v2\"",
                "\"time\"",
                "",
                "\"github.com/google/uuid\""
            ]
        );
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_testkit::views::assert_view;

    #[test]
    fn struct_view_matches_its_template() {
        let set =
            geirs_plugin::TemplateSet::new(TEMPLATES, None, &mut Diagnostics::default()).unwrap();
        let view = StructView {
            name: "Pet".to_owned(),
            doc: vec!["// Pet is a pet.".to_owned()],
            fields: vec![
                FieldView {
                    name: "ID".to_owned(),
                    ty: "int64".to_owned(),
                    tagged: true,
                    skipped: false,
                    wire: "id".to_owned(),
                    omitzero: false,
                    doc: vec![],
                },
                FieldView {
                    name: "Name".to_owned(),
                    ty: "*string".to_owned(),
                    tagged: true,
                    skipped: false,
                    wire: "name".to_owned(),
                    omitzero: true,
                    doc: vec!["// Name is optional.".to_owned()],
                },
                FieldView {
                    name: "Raw".to_owned(),
                    ty: "int".to_owned(),
                    tagged: true,
                    skipped: true,
                    wire: "a\"b".to_owned(),
                    omitzero: false,
                    doc: vec![],
                },
                FieldView {
                    name: "Form".to_owned(),
                    ty: "[]byte".to_owned(),
                    tagged: false,
                    skipped: false,
                    wire: "form".to_owned(),
                    omitzero: false,
                    doc: vec![],
                },
            ],
            custom_marshal: true,
            marshal: vec!["w.add(\"id\", v.ID)".to_owned()],
            custom_unmarshal: true,
            unmarshal: vec!["{name: \"id\", dst: &out.ID}".to_owned()],
            extra: "nil".to_owned(),
            fixed: vec![],
        };
        let out = assert_view(&set, "encoding-json-v2/struct.go.jinja", &view, &[]);
        assert!(
            out.contains("type Pet struct {\n\tID int64 `json:\"id\"`\n\n\t// Name is optional.\n\tName *string `json:\"name,omitzero\"`\n\tRaw int `json:\"-\"`\n\tForm []byte\n}"),
            "{out}"
        );
        assert!(
            out.contains("MarshalJSON") && out.contains("UnmarshalJSONFrom"),
            "{out}"
        );
    }
}
