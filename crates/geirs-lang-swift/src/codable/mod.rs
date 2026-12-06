//! The `codable` model backend.
//!
//! Every IR type becomes one declaration; each unit of the split plan is
//! one file, `Sources/<Module>/Models/<Type>.swift`;
//! the helpers the declarations use go to `Sources/<Module>/ModelRuntime.swift`.
//! Rust code here builds **view models** (finished lines of Swift); the
//! templates in `templates/codable/` only lay them out.
//!
//! # Mapping
//!
//! | IR | Swift |
//! |---|---|
//! | struct | `struct … : Codable, Hashable, Sendable` with a memberwise `init`, `CodingKeys` (wire names) and hand-written `init(from:)` / `encode(to:)`; unknown properties are ignored, `additional` ones are kept in `additionalProperties` |
//! | enum, closed | `enum X: String, Codable, Hashable, Sendable` (raw values) |
//! | enum, open | `enum X: Codable, Hashable, Sendable, RawRepresentable` with the cases and `case unknown(String)` (or the integer type) |
//! | tagged union | `enum X: Codable, Hashable, Sendable` with one case per variant (payload as the associated value) and, when open, `case unknown(tag: String, raw: AnyCodable)`; hand-written `init(from:)` / `encode(to:)` per tag style |
//! | untagged union | `enum X` decoding variant by variant, trying the variants by how many of the object's keys they know (`BestFitShape.order`, equal scores in order), or in order when the keys cannot decide |
//! | alias | `typealias`; a recursive alias becomes a one-field struct |
//! | form-only struct with a bytes field | plain `Hashable, Sendable` struct, no coding, bytes as `FileUpload` |
//!
//! # Nullable matrix (`docs/ir.md` §6)
//!
//! | presence | nullable | Swift | decoding / encoding |
//! |---|---|---|---|
//! | required | no | `T` | `decode` / `encode` |
//! | required | yes | `T?` | `decodeIfPresent` / `encode` (writes `null`) |
//! | optional | no | `T?` | `decodeIfPresent` / `encodeIfPresent` |
//! | optional | yes | `Nullable<T>` (`.absent`, `.null`, `.value(T)`) | `decodeNullable` / `encodeNullable` (runtime) |
//!
//! # Recursion
//!
//! A direct recursive edge (`recursive_via`, `through_collection: false`)
//! gets indirection: struct fields use the `@Indirect` property wrapper (a
//! struct around a final class box; value semantics are kept), union cases
//! are `indirect case`, recursive aliases are one-field structs with
//! `@Indirect` when the edge is direct. Edges through arrays and
//! dictionaries need nothing.
//!
//! # Deprecation
//!
//! Swift warns on *every* mention of a deprecated type inside the module
//! and has no `allow(deprecated)`. Generated code must compile without
//! warnings, so a deprecated type `Old` is declared as `_Old` (all generated
//! code uses that name) next to
//! `@available(*, deprecated) typealias Old = _Old`: users who write `Old`
//! get the warning, the generated code does not. A deprecated field `f`
//! is stored as `private var _f` and exposed through a deprecated computed
//! property `f`. No suppression is needed anywhere.

pub mod codec;
use crate::docs;
mod unions;

use std::collections::BTreeMap;

use geirs_core::{
    Diagnostic, EnumRepr, EnumValue, Feature, Field, Presence, Primitive, Slot, TypeDef, TypeId,
    TypeKind, TypeRef,
};
use geirs_plugin::client::has_bytes;
use geirs_plugin::{EmitCtx, ModelBackend, ModelCap, Output, Result, Template};
use serde::Serialize;

pub use codec::CodableCodec;

use crate::naming::unescape;
use crate::options::SwiftOptions;
use crate::types::SwiftTypes;

/// The `codable` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct CodableBackend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "codable/models.swift.jinja",
        source: include_str!("../../templates/codable/models.swift.jinja"),
    },
    Template {
        name: "codable/_macros.swift.jinja",
        source: include_str!("../../templates/codable/_macros.swift.jinja"),
    },
    Template {
        name: "codable/struct.swift.jinja",
        source: include_str!("../../templates/codable/struct.swift.jinja"),
    },
    Template {
        name: "codable/block.swift.jinja",
        source: include_str!("../../templates/codable/block.swift.jinja"),
    },
    Template {
        name: "codable/alias.swift.jinja",
        source: include_str!("../../templates/codable/alias.swift.jinja"),
    },
    Template {
        name: "codable/model_runtime.swift.jinja",
        source: include_str!("../../templates/codable/model_runtime.swift.jinja"),
    },
];

impl ModelBackend for CodableBackend {
    fn id(&self) -> &'static str {
        "codable"
    }

    fn description(&self) -> &'static str {
        "Codable structs and enums, with hand-written coding for unions, open enums and nullable optional fields"
    }

    fn provides(&self) -> &'static [ModelCap] {
        // No `Validation`: constraints are carried as documentation only.
        &[
            ModelCap::JsonCodec,
            ModelCap::TextCodec,
            ModelCap::FormModels,
            ModelCap::TriStateNull,
            ModelCap::OpenEnums,
        ]
    }

    fn supports(&self) -> &'static [Feature] {
        static ALL: std::sync::LazyLock<Vec<Feature>> = std::sync::LazyLock::new(|| {
            Feature::ALL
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
        &CodableCodec
    }
}

/// The message of the deprecated alias of a deprecated type.
pub const DEPRECATED_MESSAGE: &str = "this is deprecated in the API description";

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct ModelView {
    foundation: bool,
    items: Vec<String>,
}

/// Whether `word` occurs in `text` as a whole identifier.
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(i, _)| {
        let ident = |c: char| c.is_alphanumeric() || c == '_';
        !text[..i].chars().next_back().is_some_and(ident)
            && !text[i + word.len()..].chars().next().is_some_and(ident)
    })
}

/// The view of `codable/struct.swift.jinja`.
#[derive(Serialize)]
struct StructView {
    doc: Vec<String>,
    vis: &'static str,
    name: String,
    form_only: bool,
    fields: Vec<FieldView>,
    additional: Option<AdditionalView>,
    init_lines: Vec<String>,
    after: Vec<String>,
}

/// One stored property of a [`StructView`].
#[derive(Serialize)]
struct FieldView {
    name: String,
    storage: String,
    ty: String,
    doc: Vec<String>,
    deprecated: bool,
    indirect: bool,
    optional: bool,
    nullable: bool,
    read_only: bool,
    param_default: &'static str,
    fixed: String,
    case: String,
    wire: String,
    decode_ty: String,
}

/// The dictionary of properties the schema does not declare.
#[derive(Serialize)]
struct AdditionalView {
    name: String,
    ty: String,
}

#[derive(Serialize)]
struct BlockView {
    doc: Vec<String>,
    header: String,
    body: Vec<String>,
    after: Vec<String>,
}

#[derive(Serialize)]
struct AliasView {
    doc: Vec<String>,
    line: String,
    after: Vec<String>,
}

// ---------------------------------------------------------------------------
// Generator
// ---------------------------------------------------------------------------

pub(crate) struct Gen<'a> {
    pub(crate) cx: &'a EmitCtx<'a>,
    pub(crate) opts: SwiftOptions,
    pub(crate) vis: &'static str,
}

/// A name not in `taken`: `base`, else `base` + a number.
pub(crate) fn unique_name(base: &str, taken: &[String]) -> String {
    geirs_plugin::Dedupe::Number.first_free(base, |c| taken.iter().any(|t| unescape(t) == c))
}

impl<'a> Gen<'a> {
    pub(crate) fn new(cx: &'a EmitCtx<'a>) -> Result<Self> {
        let opts: SwiftOptions = cx.options()?;
        let vis = opts.vis();
        Ok(Self { cx, opts, vis })
    }

    pub(crate) fn naming(&self) -> &dyn geirs_plugin::Naming {
        self.cx.naming()
    }

    /// The name generated code uses for a type: `_Name` when deprecated.
    pub(crate) fn real_name(&self, def: &TypeDef) -> String {
        let n = self.naming().type_name(&def.name);
        if def.deprecated { format!("_{n}") } else { n }
    }

    pub(crate) fn real_name_of(&self, id: &TypeId) -> String {
        match self.cx.ir.types.get(id) {
            Some(def) => self.real_name(def),
            None => self.naming().type_name(&geirs_core::Name::new(id.as_str())),
        }
    }

    /// The Swift type of `ty` as generated code spells it (deprecated types
    /// by their real name; `[targets.types]` overrides applied).
    pub(crate) fn ty(&self, ty: &TypeRef) -> String {
        if self.cx.is_overridden(ty) {
            return self.cx.type_expr(ty).code.to_string();
        }
        match ty {
            TypeRef::Primitive(p) => SwiftTypes::primitive(&self.opts, p).to_owned(),
            TypeRef::Named { id } => self.real_name_of(id),
            TypeRef::Array { items } => format!("[{}]", self.ty(items)),
            TypeRef::Map { values } => format!("[String: {}]", self.ty(values)),
            TypeRef::Nullable { inner } => format!("{}?", self.ty(inner)),
        }
    }

    fn field_ty(&self, f: &Field) -> String {
        if self.cx.has_pointer_override(&f.source) {
            self.cx.field_type_expr(f).code.to_string()
        } else {
            self.ty(&f.ty)
        }
    }

    /// The type of a form-only field: bytes become `FileUpload`.
    fn form_ty(&self, ty: &TypeRef) -> String {
        match ty {
            TypeRef::Primitive(Primitive::Binary) => "FileUpload".to_owned(),
            TypeRef::Array { items } => format!("[{}]", self.form_ty(items)),
            TypeRef::Map { values } => format!("[String: {}]", self.form_ty(values)),
            TypeRef::Nullable { inner } => format!("{}?", self.form_ty(inner)),
            other => self.ty(other),
        }
    }

    pub(crate) fn direct_edge(def: &TypeDef, member: &Slot) -> bool {
        def.recursive_via
            .iter()
            .any(|e| &e.slot == member && !e.through_collection)
    }

    fn doc(&self, indent: &str, def: &TypeDef, extra: &[String]) -> Vec<String> {
        let mut extra = extra.to_vec();
        if let Some(c) = docs::constraints_line(&def.constraints) {
            extra.push(c);
        }
        docs::comment(indent, &def.doc, &extra)
    }

    /// The deprecated alias lines of a deprecated type.
    fn deprecated_alias(&self, def: &TypeDef) -> Vec<String> {
        if !def.deprecated {
            return Vec::new();
        }
        let name = self.naming().type_name(&def.name);
        vec![
            String::new(),
            format!(
                "@available(*, deprecated, message: {})",
                self.naming().string_literal(DEPRECATED_MESSAGE)
            ),
            format!("{}typealias {name} = _{name}", self.vis),
        ]
    }

    pub(crate) fn collision(&self, pointer: &str, what: &str, name: &str) {
        self.cx.emit(
            Diagnostic::new(
                "E-NAME-COLLISION",
                Some(pointer),
                format!("two {what} are named `{name}` in Swift"),
            )
            .with_hint("rename one with `[targets.names]`"),
        );
    }

    fn emit(&self, out: &mut Output) -> Result<()> {
        let cx = self.cx;
        let mut codes: BTreeMap<TypeId, String> = BTreeMap::new();
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let mut ids = Vec::new();
        let mut best_fit = false;
        for (id, def) in &cx.ir.types {
            if cx.type_override(id).is_some() {
                continue;
            }
            let real = self.real_name(def);
            if let Some(prev) = seen.insert(real.clone(), id.as_str().to_owned()) {
                self.collision(&def.source, "types", &format!("{real}` (also `{prev}"));
            }
            let mut code = match &def.kind {
                TypeKind::Struct(_) => self.struct_item(def)?,
                TypeKind::Alias(a) => self.alias_item(def, &a.target)?,
                TypeKind::Enum(_) => self.enum_item(def)?,
                TypeKind::TaggedUnion(_) => self.union_item(def)?,
                TypeKind::UntaggedUnion(_) => {
                    let (item, fit) = self.untagged_item(def)?;
                    best_fit |= fit;
                    item
                }
                TypeKind::Tuple(_) => self.tuple_item(def)?,
            };
            code = code.trim_end().to_owned();
            let extra = cx.after_type(id, def)?;
            if !extra.trim().is_empty() {
                code.push_str("\n\n");
                code.push_str(extra.trim_end());
            }
            codes.insert(id.clone(), code);
            ids.push(id.clone());
        }
        if cx.common_options().validation == geirs_plugin::Validation::On {
            cx.warn(
                "W-SPEC-IGNORED",
                None,
                "validation = \"on\" has no effect with the `codable` models: constraints are documentation only",
            );
        }
        let units = geirs_plugin::layout::partition(cx.ir, &ids);
        let roots: Vec<String> = units.iter().map(|u| self.real_name_of(&u.root)).collect();
        let stems = crate::layout::stems(&roots);
        let module = crate::project::module_name(cx, &self.opts);
        let mut used = String::new();
        for (unit, stem) in units.iter().zip(&stems) {
            let items: Vec<String> = unit
                .types
                .iter()
                .filter_map(|id| codes.get(id).cloned())
                .collect();
            let foundation = items
                .iter()
                .any(|i| ["Data", "UUID"].iter().any(|w| has_word(i, w)));
            let file = cx.render(
                "codable/models.swift.jinja",
                &ModelView { foundation, items },
            )?;
            used.push_str(&file);
            used.push('\n');
            out.add(format!("Sources/{module}/Models/{stem}.swift"), file)?;
        }
        // A transport's signatures use types the models may not (a date-time
        // parameter, an `any` body): the runtime then needs their helpers too.
        if cx.target.transport != "none" {
            for op in &cx.ir.operations {
                let mut tys: Vec<&TypeRef> = op.params.iter().map(|p| &p.ty).collect();
                for c in op.body.iter().flat_map(|b| &b.contents) {
                    if let geirs_core::BodyKind::Json { ty, .. } = &c.kind {
                        tys.push(ty);
                    }
                }
                for c in op.responses.iter().flat_map(|r| &r.contents) {
                    match &c.kind {
                        geirs_core::ResponseKind::Json { ty, .. }
                        | geirs_core::ResponseKind::EventStream {
                            data: geirs_core::EventData::Json { ty, .. },
                            ..
                        }
                        | geirs_core::ResponseKind::JsonLines { item: ty, .. } => tys.push(ty),
                        _ => {}
                    }
                }
                for ty in tys {
                    used.push('\n');
                    used.push_str(&self.ty(ty));
                }
            }
        }
        let has = |s: &str| used.contains(s);
        let runtime = cx.render(
            "codable/model_runtime.swift.jinja",
            &serde_json::json!({
                "vis": self.vis,
                "any_codable": has("AnyCodable"),
                "nullable": has("Nullable<"),
                "date_time": has("DateTime"),
                "indirect": has("@Indirect"),
                "file_upload": has("FileUpload"),
                "dynamic_key": has("DynamicKey") || has("AnyCodable") || best_fit,
                "best_fit": best_fit,
                "decode_value": has("decodeValue("),
                "uuid": has("UUID"),
            }),
        )?;
        out.add(format!("Sources/{module}/ModelRuntime.swift"), runtime)?;
        Ok(())
    }

    // -- structs ---------------------------------------------------------------

    fn struct_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Struct(s) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.real_name(def);
        // Form-only types holding files have no JSON codec (decision 15).
        let form_only =
            def.usage.form && !def.usage.json && s.fields.iter().any(|f| has_bytes(&f.ty));
        let vis = self.vis;

        let mut fields: Vec<FieldView> = Vec::new();
        let mut taken: Vec<String> = Vec::new();
        for f in &s.fields {
            let swift = self.naming().field_name(&f.name);
            if taken.contains(&swift) {
                self.collision(&f.source, "properties", &swift);
            }
            taken.push(swift.clone());
            let value = if form_only {
                self.form_ty(&f.ty)
            } else {
                self.field_ty(f)
            };
            let indirect = matches!(f.ty, TypeRef::Named { .. })
                && Self::direct_edge(
                    def,
                    &Slot::Field {
                        wire_name: f.wire_name.clone(),
                    },
                );
            let ty = match (f.presence, f.nullable) {
                (Presence::Required, false) => value,
                (Presence::Required, true) | (Presence::Optional, false) => format!("{value}?"),
                (Presence::Optional, true) => format!("Nullable<{value}>"),
            };
            let storage = if f.deprecated {
                format!("_{}", unescape(&swift))
            } else {
                swift.clone()
            };
            let notes = geirs_plugin::view::field_notes(f, &docs::code, "encoded");
            let param_default = match (f.presence, f.nullable) {
                (Presence::Optional, false) => "nil",
                (Presence::Optional, true) => ".absent",
                _ => "",
            };
            let optional = f.presence == Presence::Optional;
            let optional_nullable = optional && f.nullable;
            let decode_ty = if optional_nullable {
                ty.trim_start_matches("Nullable<").trim_end_matches('>')
            } else if optional || f.nullable {
                ty.trim_end_matches('?')
            } else {
                &ty
            }
            .to_owned();
            // The `CodingKeys` case: the unescaped name unless the storage
            // name is escaped.
            let case = unescape(&storage).to_owned();
            let case_escaped = if storage.starts_with('`') {
                storage.clone()
            } else {
                case.clone()
            };
            fields.push(FieldView {
                name: swift,
                wire: if case == f.wire_name {
                    String::new()
                } else {
                    self.naming().string_literal(&f.wire_name)
                },
                case: case_escaped,
                storage,
                ty,
                doc: docs::comment("", &f.doc, &notes),
                deprecated: f.deprecated,
                indirect,
                optional,
                nullable: f.nullable,
                read_only: f.read_only,
                param_default,
                fixed: match &f.fixed {
                    Some(serde_json::Value::String(v)) => self.naming().string_literal(v),
                    Some(v) => v.to_string(),
                    None => String::new(),
                },
                decode_ty,
            });
        }
        // `additionalProperties`
        let additional = s.additional.as_ref().map(|a| AdditionalView {
            ty: if form_only {
                self.form_ty(a)
            } else {
                self.ty(a)
            },
            name: unique_name("additionalProperties", &taken),
        });

        // The memberwise initializer's signature.
        let mut params: Vec<String> = fields
            .iter()
            .filter(|f| f.fixed.is_empty())
            .map(|f| match f.param_default {
                "" => format!("{}: {}", f.name, f.ty),
                d => format!("{}: {} = {d}", f.name, f.ty),
            })
            .collect();
        if let Some(a) = &additional {
            params.push(format!("{}: [String: {}] = [:]", a.name, a.ty));
        }
        let mut init_lines = Vec::new();
        if !params.is_empty() {
            let one_line = format!("    {vis}init({}) {{", params.join(", "));
            if one_line.len() <= 100 {
                init_lines.push(one_line);
            } else {
                init_lines.push(format!("    {vis}init("));
                let last = params.len() - 1;
                for (i, p) in params.iter().enumerate() {
                    init_lines.push(format!("        {p}{}", if i == last { "" } else { "," }));
                }
                init_lines.push("    ) {".to_owned());
            }
        }
        let mut extra = Vec::new();
        if form_only {
            extra.push(
                "Sent as a form body only (multipart or form-urlencoded); it has no JSON encoding."
                    .to_owned(),
            );
        }
        self.cx.render(
            "codable/struct.swift.jinja",
            &StructView {
                doc: self.doc("", def, &extra),
                vis,
                name,
                form_only,
                fields,
                additional,
                init_lines,
                after: self.deprecated_alias(def),
            },
        )
    }

    // -- aliases ---------------------------------------------------------------

    fn alias_item(&self, def: &TypeDef, target: &TypeRef) -> Result<String> {
        let name = self.real_name(def);
        let vis = self.vis;
        let ty = self.ty(target);
        if def.recursive_via.is_empty() {
            return self.cx.render(
                "codable/alias.swift.jinja",
                &AliasView {
                    doc: self.doc("", def, &[]),
                    line: format!("{vis}typealias {name} = {ty}"),
                    after: self.deprecated_alias(def),
                },
            );
        }
        // A recursive alias cannot be a `typealias` in Swift: a struct.
        let indirect =
            matches!(target, TypeRef::Named { .. }) && Self::direct_edge(def, &Slot::AliasTarget);
        let wrapper = if indirect { "@Indirect " } else { "" };
        let body = vec![
            format!("    {wrapper}{vis}var value: {ty}"),
            String::new(),
            format!("    {vis}init(_ value: {ty}) {{"),
            "        self.value = value".into(),
            "    }".into(),
            String::new(),
            format!("    {vis}init(from decoder: any Decoder) throws {{"),
            format!("        self.value = try decoder.singleValueContainer().decode({ty}.self)"),
            "    }".into(),
            String::new(),
            format!("    {vis}func encode(to encoder: any Encoder) throws {{"),
            "        var c = encoder.singleValueContainer()".into(),
            "        try c.encode(self.value)".into(),
            "    }".into(),
        ];
        self.cx.render(
            "codable/block.swift.jinja",
            &BlockView {
                doc: self.doc("", def, &[]),
                header: format!("{vis}struct {name}: Codable, Hashable, Sendable {{"),
                body,
                after: self.deprecated_alias(def),
            },
        )
    }

    // -- tuples ----------------------------------------------------------------

    /// A struct with one property per position whose Codable form is an
    /// unkeyed container (a JSON array) of exactly that many items.
    fn tuple_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Tuple(t) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.real_name(def);
        let vis = self.vis;
        let n = t.items.len();
        let mut props = Vec::new();
        let mut params = Vec::new();
        let mut body = Vec::new();
        for item in &t.items {
            let prop = self.naming().field_name(&item.name);
            let ty = self.ty(&item.ty);
            let mut notes = Vec::new();
            if let Some(c) = docs::constraints_line(&item.constraints) {
                notes.push(c);
            }
            for line in docs::comment("    ", &item.doc, &notes) {
                body.push(line);
            }
            body.push(format!("    {vis}var {prop}: {ty}"));
            params.push(format!("{prop}: {ty}"));
            props.push((prop, ty));
        }
        body.push(String::new());
        body.push(format!("    {vis}init({}) {{", params.join(", ")));
        for (prop, _) in &props {
            body.push(format!("        self.{prop} = {prop}"));
        }
        body.push("    }".into());
        body.push(String::new());
        body.push(format!(
            "    {vis}init(from decoder: any Decoder) throws {{"
        ));
        body.push("        var container = try decoder.unkeyedContainer()".into());
        for (prop, ty) in &props {
            body.push(format!(
                "        self.{prop} = try container.decode({ty}.self)"
            ));
        }
        body.push("        if !container.isAtEnd {".into());
        body.push(format!(
            "            throw DecodingError.dataCorruptedError(in: container, debugDescription: \"{name} must be an array of exactly {n} items\")"
        ));
        body.push("        }".into());
        body.push("    }".into());
        body.push(String::new());
        body.push(format!(
            "    {vis}func encode(to encoder: any Encoder) throws {{"
        ));
        body.push("        var container = encoder.unkeyedContainer()".into());
        for (prop, _) in &props {
            body.push(format!("        try container.encode(self.{prop})"));
        }
        body.push("    }".into());
        self.cx.render(
            "codable/block.swift.jinja",
            &BlockView {
                doc: self.doc(
                    "",
                    def,
                    &[format!(
                        "A JSON array of exactly {n} items; any other length fails to decode."
                    )],
                ),
                header: format!("{vis}struct {name}: Codable, Hashable, Sendable {{"),
                body,
                after: self.deprecated_alias(def),
            },
        )
    }

    // -- enums -----------------------------------------------------------------

    fn enum_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Enum(e) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.real_name(def);
        let vis = self.vis;
        let raw_ty = match e.repr {
            EnumRepr::String => "String".to_owned(),
            EnumRepr::Integer { bits, signed } => {
                SwiftTypes::primitive(&self.opts, &Primitive::Integer { bits, signed }).to_owned()
            }
        };
        let lit = |v: &EnumValue| match v {
            EnumValue::String(s) => self.naming().string_literal(s),
            EnumValue::Integer(i) => i.to_string(),
        };
        let mut taken: Vec<String> = Vec::new();
        let mut cases: Vec<(String, String, Vec<String>, bool)> = Vec::new();
        for v in &e.variants {
            let case = self.naming().variant_name(&v.name);
            if taken.contains(&case) {
                self.collision(&def.source, "enum cases", &case);
            }
            taken.push(case.clone());
            let implicit = matches!(&v.value, EnumValue::String(s) if s == unescape(&case));
            cases.push((
                case,
                lit(&v.value),
                docs::comment("    ", &v.doc, &[]),
                implicit,
            ));
        }
        let mut body = Vec::new();
        if !e.open {
            for (case, literal, doc, implicit) in &cases {
                body.extend(doc.iter().cloned());
                if *implicit {
                    body.push(format!("    case {case}"));
                } else {
                    body.push(format!("    case {case} = {literal}"));
                }
            }
            let header = format!("{vis}enum {name}: {raw_ty}, Codable, Hashable, Sendable {{");
            return self.cx.render(
                "codable/block.swift.jinja",
                &BlockView {
                    doc: self.doc("", def, &[]),
                    header,
                    body,
                    after: self.deprecated_alias(def),
                },
            );
        }
        let unknown = unique_name("unknown", &taken);
        for (case, _, doc, _) in &cases {
            body.extend(doc.iter().cloned());
            body.push(format!("    case {case}"));
        }
        body.push(
            "    /// A value this client does not know; it is kept and encoded unchanged.".into(),
        );
        body.push(format!("    case {unknown}({raw_ty})"));
        body.push(String::new());
        body.push(format!("    {vis}init(rawValue: {raw_ty}) {{"));
        body.push("        switch rawValue {".into());
        for (case, literal, _, _) in &cases {
            body.push(format!("        case {literal}: self = .{case}"));
        }
        body.push(format!("        default: self = .{unknown}(rawValue)"));
        body.push("        }".into());
        body.push("    }".into());
        body.push(String::new());
        body.push(format!("    {vis}var rawValue: {raw_ty} {{"));
        body.push("        switch self {".into());
        for (case, literal, _, _) in &cases {
            body.push(format!("        case .{case}: return {literal}"));
        }
        body.push(format!("        case .{unknown}(let value): return value"));
        body.push("        }".into());
        body.push("    }".into());
        body.push(String::new());
        body.push(format!(
            "    {vis}init(from decoder: any Decoder) throws {{"
        ));
        body.push("        let c = try decoder.singleValueContainer()".into());
        body.push(format!(
            "        self.init(rawValue: try c.decode({raw_ty}.self))"
        ));
        body.push("    }".into());
        body.push(String::new());
        body.push(format!(
            "    {vis}func encode(to encoder: any Encoder) throws {{"
        ));
        body.push("        var c = encoder.singleValueContainer()".into());
        body.push("        try c.encode(self.rawValue)".into());
        body.push("    }".into());
        let mut extra = Vec::new();
        extra.push(format!(
            "Open: values not listed here decode to ``{unknown}`` and are encoded unchanged."
        ));
        self.cx.render(
            "codable/block.swift.jinja",
            &BlockView {
                doc: self.doc("", def, &extra),
                header: format!(
                    "{vis}enum {name}: Codable, Hashable, Sendable, RawRepresentable {{"
                ),
                body,
                after: self.deprecated_alias(def),
            },
        )
    }
}

/// The name of the fallback case of an open enum or union (`unknown`, or
/// `unknown2` when a real case is called `unknown`); `None` for closed ones
/// and other kinds of types. The round-trip harness uses it.
pub fn fallback_case(naming: &dyn geirs_plugin::Naming, def: &TypeDef) -> Option<String> {
    let taken: Vec<String> = match &def.kind {
        TypeKind::Enum(e) if e.open => e
            .variants
            .iter()
            .map(|v| naming.variant_name(&v.name))
            .collect(),
        TypeKind::TaggedUnion(u) if u.open => u
            .variants
            .iter()
            .map(|v| naming.variant_name(&v.name))
            .collect(),
        _ => return None,
    };
    Some(unique_name("unknown", &taken))
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_testkit::views::assert_view;

    fn field(name: &str) -> FieldView {
        FieldView {
            name: name.to_owned(),
            storage: name.to_owned(),
            ty: "Int".to_owned(),
            doc: Vec::new(),
            deprecated: false,
            indirect: false,
            optional: false,
            nullable: false,
            read_only: false,
            param_default: "",
            fixed: String::new(),
            case: name.to_owned(),
            wire: String::new(),
            decode_ty: "Int".to_owned(),
        }
    }

    fn view(fields: Vec<FieldView>, additional: bool, form_only: bool) -> StructView {
        let mut init_lines = Vec::new();
        if !fields.is_empty() || additional {
            init_lines.push("    public init(a: Int) {".to_owned());
        }
        StructView {
            doc: vec!["/// A pet.".to_owned()],
            vis: "public ",
            name: "Pet".to_owned(),
            form_only,
            fields,
            additional: additional.then(|| AdditionalView {
                name: "additionalProperties".to_owned(),
                ty: "String".to_owned(),
            }),
            init_lines,
            after: vec![String::new(), "// after".to_owned()],
        }
    }

    #[test]
    fn struct_view_matches_its_template() {
        let set =
            geirs_plugin::TemplateSet::new(TEMPLATES, None, &mut Diagnostics::default()).unwrap();
        let fields = vec![
            field("a"),
            FieldView {
                storage: "_b".to_owned(),
                case: "_b".to_owned(),
                wire: "\"b\"".to_owned(),
                deprecated: true,
                indirect: true,
                doc: vec!["/// Docs.".to_owned()],
                optional: true,
                nullable: true,
                param_default: ".absent",
                decode_ty: "Int".to_owned(),
                ..field("b")
            },
            FieldView {
                optional: true,
                ..field("c")
            },
            FieldView {
                nullable: true,
                read_only: true,
                ..field("d")
            },
        ];
        let out = assert_view(
            &set,
            "codable/struct.swift.jinja",
            &view(fields, true, false),
            &[],
        );
        for needle in [
            "public struct Pet: Codable, Hashable, Sendable {\n    public var a: Int\n\n    @Indirect private var _b: Int\n\n    /// Docs.\n    @available(*, deprecated)\n    public var b: Int {\n        get { self._b }\n        set { self._b = newValue }\n    }\n    public var c: Int\n    public var d: Int\n\n",
            "    /// Properties not declared by the schema.\n    public var additionalProperties: [String: String]\n\n    public init(a: Int) {\n        self.a = a\n        self._b = b\n        self.c = c\n        self.d = d\n        self.additionalProperties = additionalProperties\n    }\n\n    private enum CodingKeys: String, CodingKey {\n        case a\n        case _b = \"b\"\n",
            "    public init(from decoder: any Decoder) throws {\n        try self.init(from: decoder, excluding: [])\n    }\n\n    init(from decoder: any Decoder, excluding: [String]) throws {\n",
            "        self._b = try c.decodeNullable(Int.self, forKey: ._b)\n        self.c = try c.decodeIfPresent(Int.self, forKey: .c)\n        self.d = try c.decodeIfPresent(Int.self, forKey: .d)\n",
            "for key in extra.allKeys where CodingKeys(stringValue: key.stringValue) == nil && !excluding.contains(key.stringValue) {",
            "        try c.encode(self.a, forKey: .a)\n        try c.encodeNullable(self._b, forKey: ._b)\n        try c.encodeIfPresent(self.c, forKey: .c)\n        var extra = encoder.container(keyedBy: DynamicKey.self)\n",
            "where CodingKeys(stringValue: key) == nil {",
            "}\n\n// after\n",
        ] {
            assert!(out.contains(needle), "{needle}\n{out}");
        }
        let empty = assert_view(
            &set,
            "codable/struct.swift.jinja",
            &view(Vec::new(), false, false),
            &[],
        );
        assert!(empty.contains("    public init() {}\n\n    public init(from decoder: any Decoder) throws {\n        _ = try decoder.container(keyedBy: DynamicKey.self)\n    }"), "{empty}");
        assert!(
            empty.contains("_ = encoder.container(keyedBy: DynamicKey.self)"),
            "{empty}"
        );
        let form = assert_view(
            &set,
            "codable/struct.swift.jinja",
            &view(vec![field("a")], false, true),
            &[],
        );
        assert!(
            form.contains("public struct Pet: Hashable, Sendable {"),
            "{form}"
        );
        assert!(!form.contains("CodingKeys"), "{form}");
    }
}
