//! The `jackson` model backend.
//!
//! Every IR type becomes one public top-level declaration in its own file,
//! `src/main/java/<package>/<Name>.java`; the helpers they use are
//! `GeirsJson.java` (package-private), `JsonDecodeException.java`, and,
//! when used, `Nullable.java` and `FileUpload.java`. Rust code here builds
//! finished lines of Java; `templates/jackson/file.java.jinja` lays them out.
//!
//! The models are immutable and carry their own codec: `toJson()` writes a
//! Jackson `JsonNode`, `decodeJson(node, path)` / `fromJson(node)` read one.
//! No reflection or annotation processing is involved, so absent ≠ `null`,
//! open enums and unions, read-only and extra properties behave exactly as
//! the IR says; `@JsonValue` / `@JsonCreator` on those methods also let any
//! `ObjectMapper` read and write the models.
//!
//! # Mapping
//!
//! | IR | Java |
//! |---|---|
//! | struct | `record X(…)` with a compact constructor checking required values, `toJson`, `decodeJson`, `fromJson`, and a `Builder`; unknown properties are ignored, `additional` ones are kept in `additionalProperties` (`java.util.Map<String, T>`) |
//! | enum, closed | `enum X` with the wire value (`value()`, `of(value)`) |
//! | enum, open | `sealed interface X permits X.Known, X.Unknown`: `enum Known` holds the values (also as constants of `X`: `X.ACTIVE`), `record Unknown(value)` keeps any other value |
//! | tagged union | `sealed interface X` with one nested `record` per variant (the payload as `value`; none for unit variants) and, when open, `record Unknown(String tag, JsonNode raw)` |
//! | untagged union | `sealed interface X` with one `record` per variant, decoded variant by variant |
//! | alias | `record X(T value)` (Java has no type aliases) |
//! | form-only struct with a bytes field | `record` without a JSON codec, bytes as `FileUpload` |
//!
//! # Nullable matrix (`docs/ir.md` §6)
//!
//! | presence | nullable | Java | decoding / encoding |
//! |---|---|---|---|
//! | required | no | `T` (a primitive for numbers and booleans); `null` is rejected by the constructor | missing or `null` is an error |
//! | required | yes | `T` (boxed), may be `null` | missing or `null` → `null`; `null` is written |
//! | optional | no | `T` (boxed), `null` when absent | missing (or `null`) → `null`; `null` is not written |
//! | optional | yes | `Nullable<T>` (`absent()`, `ofNull()`, `of(v)`; never `null` itself) | absent, `null` and values are kept apart |
//!
//! # Recursion
//!
//! Java references are already indirect: recursive types need nothing.
//!
//! # Deprecation
//!
//! `@Deprecated` (with a `@deprecated` Javadoc tag) on deprecated types and
//! record components; a generated class that names *another* deprecated
//! type carries `@SuppressWarnings("deprecation")`, the one suppression the
//! generated-code rule allows.

pub mod codec;
pub mod exprs;
pub mod flavor;
mod unions;

use std::collections::BTreeMap;

use geirs_core::{
    Diagnostic, EnumRepr, EnumValue, Feature, Field, Presence, Primitive, TypeDef, TypeKind,
    TypeRef,
};
use geirs_plugin::{EmitCtx, ModelBackend, ModelCap, Output, Result, Template};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use codec::JacksonCodec;
pub use exprs::Exprs;
pub use flavor::Flavor;

use crate::docs::{self, SUPPRESS_DEPRECATION};
use crate::naming::enum_constant;
use crate::types::{is_primitive, unboxed};

/// The `jackson` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct JacksonBackend;

/// Options of `models = "jackson"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct JacksonOptions {
    /// Jackson major version. `3` uses `tools.jackson`. `2` uses
    /// `com.fasterxml.jackson` and needs 2.15 or later. Both use the
    /// annotations in `com.fasterxml.jackson.annotation`. Default: `3`.
    pub jackson: JacksonMajor,
    /// Version of `jackson-databind` in the build file. Overrides the default
    /// of the major version: 3.2.4 for Jackson 3, 2.22.4 for Jackson 2.
    #[schemars(regex(pattern = r"^[23]\.\d+\.\d+([.-][A-Za-z0-9.-]+)?$"))]
    pub jackson_version: Option<String>,
    /// Records that get a nested `Builder`. `optional` covers records with an
    /// optional property or extra properties. Records whose properties are
    /// all required use their constructor. `all` and `none` cover every
    /// record or no record. Default: `optional`.
    pub builders: Builders,
}

/// Option `builders`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Builders {
    /// Every record.
    All,
    /// Records with an optional property or extra properties.
    Optional,
    /// No record.
    None,
}

impl Default for JacksonOptions {
    fn default() -> Self {
        Self {
            jackson: JacksonMajor::V3,
            jackson_version: None,
            builders: Builders::Optional,
        }
    }
}

/// A Jackson major version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum JacksonMajor {
    /// Jackson 3, with `tools.jackson.core` and `tools.jackson.databind`.
    #[serde(rename = "3")]
    V3,
    /// Jackson 2, with `com.fasterxml.jackson.core` and
    /// `com.fasterxml.jackson.databind`.
    #[serde(rename = "2")]
    V2,
}

static TEMPLATES: &[Template] = &[
    Template {
        name: "jackson/struct.java.jinja",
        source: include_str!("../../templates/jackson/struct.java.jinja"),
    },
    Template {
        name: "jackson/file.java.jinja",
        source: include_str!("../../templates/jackson/file.java.jinja"),
    },
    Template {
        name: "jackson/GeirsJson.java.jinja",
        source: include_str!("../../templates/jackson/GeirsJson.java.jinja"),
    },
    Template {
        name: "jackson/JsonDecodeException.java.jinja",
        source: include_str!("../../templates/jackson/JsonDecodeException.java.jinja"),
    },
    Template {
        name: "jackson/Nullable.java.jinja",
        source: include_str!("../../templates/jackson/Nullable.java.jinja"),
    },
    Template {
        name: "jackson/FileUpload.java.jinja",
        source: include_str!("../../templates/jackson/FileUpload.java.jinja"),
    },
];

impl ModelBackend for JacksonBackend {
    fn id(&self) -> &'static str {
        "jackson"
    }

    fn description(&self) -> &'static str {
        "Immutable records, enums and sealed interfaces with generated Jackson tree codecs for open enums, unions and nullable optional fields"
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

    fn options_schema(&self) -> Option<schemars::Schema> {
        Some(schemars::schema_for!(JacksonOptions))
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn emit_models(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        Gen::new(cx)?.emit(out)
    }

    fn codec(&self) -> &dyn geirs_plugin::CodecContract {
        &JacksonCodec
    }
}

/// The deprecation text of deprecated models and properties.
pub const DEPRECATED_MESSAGE: &str = "this is deprecated in the API description";

const JSON_VALUE: &str = "@com.fasterxml.jackson.annotation.JsonValue";
const JSON_CREATOR: &str = "@com.fasterxml.jackson.annotation.JsonCreator(mode = com.fasterxml.jackson.annotation.JsonCreator.Mode.DELEGATING)";

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

/// The view of `jackson/struct.java.jinja`.
#[derive(Serialize)]
struct StructView {
    package: String,
    name: String,
    doc: Vec<String>,
    annotations: Vec<String>,
    components: Vec<String>,
    builder: bool,
    form_only: bool,
    deprecated_message: &'static str,
    json_value: &'static str,
    json_node: String,
    object_node: String,
    creator: Vec<String>,
    decode_doc: Vec<String>,
    known_list: String,
    after: String,
    fixed: Vec<FixedView>,
    fields: Vec<FieldView>,
    additional: Option<AdditionalView>,
}

/// A field with one value (`Field::fixed`): not a record component; the
/// record has an accessor returning `lit` and `toJson` writes it.
#[derive(Serialize)]
struct FixedView {
    name: String,
    wire: String,
    wire_code: String,
    lit: String,
}

/// One record component of a [`StructView`].
#[derive(Serialize)]
struct FieldView {
    name: String,
    name_lit: String,
    wire: String,
    wire_code: String,
    decl: String,
    boxed: String,
    value: String,
    optional: bool,
    nullable: bool,
    primitive: bool,
    read_only: bool,
    deprecated: bool,
    enc_fn: String,
    enc_call: String,
    dec: String,
}

/// The map of properties the schema does not declare.
#[derive(Serialize)]
struct AdditionalView {
    name: String,
    ty: String,
    enc_fn: String,
    dec_fn: String,
}

/// A model file before the `after_type` extension is appended.
enum Built {
    File(FileView),
    Struct(Box<StructView>),
}

#[derive(Serialize)]
struct FileView {
    package: String,
    doc: Vec<String>,
    annotations: Vec<String>,
    header: String,
    body: Vec<String>,
    footer: String,
}

// ---------------------------------------------------------------------------
// Generator
// ---------------------------------------------------------------------------

pub(crate) struct Gen<'c, 'a> {
    pub(crate) cx: &'c EmitCtx<'a>,
    pub(crate) x: Exprs<'c, 'a>,
}

/// A name not in `taken`: `base`, else `base` + a number.
pub(crate) fn unique_name(base: &str, taken: &[String]) -> String {
    geirs_plugin::Dedupe::Number.first_free(base, |c| taken.iter().any(|t| t == c))
}

pub use geirs_plugin::client::mentions_deprecated;

/// The names of the nested types of an open enum: `(Known, Unknown)`.
pub fn enum_nested_names(naming: &dyn geirs_plugin::Naming, def: &TypeDef) -> (String, String) {
    let own = naming.type_name(&def.name);
    let known = unique_name("Known", std::slice::from_ref(&own));
    let unknown = unique_name("Unknown", &[own, known.clone()]);
    (known, unknown)
}

/// The class name of the fallback of an open enum or union, nested in the
/// type (`Unknown`, or `Unknown2` when a variant is called `Unknown`); `None`
/// for closed ones and other kinds of types. The round-trip harness uses it.
pub fn fallback_class(naming: &dyn geirs_plugin::Naming, def: &TypeDef) -> Option<String> {
    match &def.kind {
        TypeKind::Enum(e) if e.open => Some(enum_nested_names(naming, def).1),
        TypeKind::TaggedUnion(u) if u.open => {
            let names = unions::variant_names(naming, def);
            let mut taken = names;
            taken.push(naming.type_name(&def.name));
            Some(unique_name("Unknown", &taken))
        }
        _ => None,
    }
}

/// Every runtime file name the models may emit.
pub const RUNTIME_CLASSES: &[&str] =
    &["GeirsJson", "JsonDecodeException", "Nullable", "FileUpload"];

impl<'c, 'a> Gen<'c, 'a> {
    pub(crate) fn new(cx: &'c EmitCtx<'a>) -> Result<Self> {
        let _: crate::options::JavaOptions = cx.options()?;
        Ok(Self {
            cx,
            x: Exprs::new(cx),
        })
    }

    pub(crate) fn naming(&self) -> &dyn geirs_plugin::Naming {
        self.cx.naming()
    }

    pub(crate) fn lit(&self, s: &str) -> String {
        self.naming().string_literal(s)
    }

    pub(crate) fn type_name(&self, def: &TypeDef) -> String {
        self.naming().type_name(&def.name)
    }

    pub(crate) fn collision(&self, pointer: &str, what: &str, name: &str) {
        self.cx.emit(
            Diagnostic::new(
                "E-NAME-COLLISION",
                Some(pointer),
                format!("two {what} are named `{name}` in Java"),
            )
            .with_hint("rename one with `[targets.names]`"),
        );
    }

    /// Javadoc of a type: its doc, its constraints, `extra` paragraphs and
    /// `tags`; the `@deprecated` tag for a deprecated type.
    fn doc(&self, def: &TypeDef, extra: &[String], tags: &[String]) -> Vec<String> {
        let mut extra = extra.to_vec();
        if let Some(c) = docs::constraints_line(&def.constraints) {
            extra.push(c);
        }
        let mut tags = tags.to_vec();
        if def.deprecated {
            tags.push(format!("@deprecated {DEPRECATED_MESSAGE}"));
        }
        docs::javadoc("", &def.doc, &extra, &tags)
    }

    /// `@Deprecated` for a deprecated type, `@SuppressWarnings("deprecation")`
    /// for one that names another deprecated type.
    fn annotations(&self, def: &TypeDef) -> Vec<String> {
        if def.deprecated {
            return vec!["@Deprecated".to_owned()];
        }
        let mut refs: Vec<&TypeRef> = Vec::new();
        match &def.kind {
            TypeKind::Struct(s) => {
                refs.extend(s.fields.iter().map(|f| &f.ty));
                refs.extend(s.additional.iter());
            }
            TypeKind::Alias(a) => refs.push(&a.target),
            TypeKind::TaggedUnion(u) => {
                for v in &u.variants {
                    match &v.payload {
                        geirs_core::VariantPayload::Struct { id }
                        | geirs_core::VariantPayload::Union { id } => {
                            if self.cx.ir.types.get(id).is_some_and(|d| d.deprecated) {
                                return vec![SUPPRESS_DEPRECATION.to_owned()];
                            }
                        }
                        geirs_core::VariantPayload::Value { ty } => refs.push(ty),
                        geirs_core::VariantPayload::Unit => {}
                    }
                }
            }
            TypeKind::UntaggedUnion(u) => refs.extend(u.variants.iter().map(|v| &v.ty)),
            TypeKind::Tuple(t) => refs.extend(t.items.iter().map(|i| &i.ty)),
            TypeKind::Enum(_) => {}
        }
        if refs.iter().any(|t| mentions_deprecated(self.cx.ir, t)) {
            vec![SUPPRESS_DEPRECATION.to_owned()]
        } else {
            Vec::new()
        }
    }

    fn file(&self, name: &str, built: Built, out: &mut Output) -> Result<()> {
        let mut code = match &built {
            Built::File(view) => self.cx.render("jackson/file.java.jinja", view)?,
            Built::Struct(view) => self.cx.render("jackson/struct.java.jinja", view)?,
        };
        if !code.ends_with('\n') {
            code.push('\n');
        }
        out.add(
            crate::project::source_file(self.cx, &self.x.opts, name),
            code,
        )?;
        Ok(())
    }

    fn emit(&self, out: &mut Output) -> Result<()> {
        let cx = self.cx;
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let mut uses_nullable = false;
        let mut uses_best_fit = false;
        let mut uses_file = false;
        for (id, def) in &cx.ir.types {
            if cx.type_override(id).is_some() {
                continue;
            }
            let name = self.type_name(def);
            if let Some(prev) = seen.insert(name.to_lowercase(), id.as_str().to_owned()) {
                // One file per class: the second one is reported, not written.
                self.collision(&def.source, "types", &format!("{name}` (also `{prev}"));
                continue;
            }
            let mut built = match &def.kind {
                TypeKind::Struct(_) => {
                    let (v, n, f) = self.struct_file(def)?;
                    uses_nullable |= n;
                    uses_file |= f;
                    Built::Struct(Box::new(v))
                }
                TypeKind::Alias(a) => Built::File(self.alias_file(def, &a.target)?),
                TypeKind::Enum(_) => Built::File(self.enum_file(def)?),
                TypeKind::TaggedUnion(_) => Built::File(self.union_file(def)?),
                TypeKind::UntaggedUnion(_) => {
                    let (file, best_fit) = self.untagged_file(def)?;
                    uses_best_fit |= best_fit;
                    Built::File(file)
                }
                TypeKind::Tuple(_) => Built::File(self.tuple_file(def)?),
            };
            let extra = cx.after_type(id, def)?;
            if !extra.trim().is_empty() {
                match &mut built {
                    Built::File(view) => {
                        view.footer.push_str("\n\n");
                        view.footer.push_str(extra.trim_end());
                    }
                    Built::Struct(view) => view.after = extra.trim_end().to_owned(),
                }
            }
            self.file(&name, built, out)?;
        }
        if cx.common_options().validation == geirs_plugin::Validation::On {
            cx.warn(
                geirs_core::diag::codes::W_VALIDATION_UNSUPPORTED,
                None,
                "validation = \"on\" has no effect with the `jackson` models: constraints are documentation only",
            );
        }
        // A transport sends files of inline form bodies as `FileUpload` too.
        if cx.target.transport != geirs_plugin::TRANSPORT_NONE {
            uses_file |= cx.ir.operations.iter().any(|op| {
                op.body
                    .iter()
                    .flat_map(|b| &b.contents)
                    .any(|c| match &c.kind {
                        geirs_core::BodyKind::Multipart { parts, .. }
                        | geirs_core::BodyKind::FormUrlEncoded { parts, .. } => {
                            parts.iter().any(|p| geirs_core::contains_binary(&p.ty))
                        }
                        _ => false,
                    })
            });
        }
        let package = &self.x.package;
        let view = serde_json::json!({ "package": package, "nullable": uses_nullable, "best_fit": uses_best_fit, "j": self.x.flavor });
        let runtime = [
            ("GeirsJson", true),
            ("JsonDecodeException", true),
            ("Nullable", uses_nullable),
            ("FileUpload", uses_file),
        ];
        for (class, used) in runtime {
            if used {
                out.add(
                    crate::project::source_file(cx, &self.x.opts, class),
                    cx.render(&format!("jackson/{class}.java.jinja"), &view)?,
                )?;
            }
        }
        let o: JacksonOptions = cx.options()?;
        let flavor = Flavor::of(&o);
        let version = o
            .jackson_version
            .clone()
            .unwrap_or_else(|| flavor.default_version().to_owned());
        out.require_dependency(flavor.artifact(), version)?;
        Ok(())
    }

    // -- structs ---------------------------------------------------------------

    /// The view of a struct's file, and whether it uses `Nullable` and
    /// `FileUpload`.
    fn struct_file(&self, def: &TypeDef) -> Result<(StructView, bool, bool)> {
        let jn = self.x.flavor.json_node();
        let on = self.x.flavor.object_node();
        let TypeKind::Struct(s) = &def.kind else {
            return Err(geirs_plugin::PluginError::Other("not a struct".into()));
        };
        let name = self.type_name(def);
        let form_only = geirs_plugin::client::is_form_only_def(def);
        let shadow = vec!["Builder".to_owned()];
        let x = &self.x;

        struct Info<'f> {
            f: &'f Field,
            java: String,
            /// The value type (boxed).
            value: String,
            /// The component type.
            decl: String,
            /// The builder field type (boxed; `Nullable<T>` stays).
            boxed: String,
        }

        let mut infos: Vec<Info> = Vec::new();
        let mut taken: Vec<String> = Vec::new();
        let mut uses_nullable = false;
        let mut uses_file = false;
        for f in &s.fields {
            let java = self.naming().field_name(&f.name);
            if taken.contains(&java) {
                self.collision(&f.source, "properties", &java);
            }
            taken.push(java.clone());
            let value = if form_only {
                self.form_ty(&f.ty, &shadow)
            } else if self.cx.has_pointer_override(&f.source) {
                self.cx.field_type_expr(f).code.to_string()
            } else {
                x.ty(&f.ty, &shadow)
            };
            uses_file |= form_only && geirs_core::contains_binary(&f.ty);
            let (decl, boxed) = match (f.presence, f.nullable) {
                (Presence::Required, false) => (unboxed(&value).to_owned(), value.clone()),
                (Presence::Optional, true) => {
                    uses_nullable = true;
                    let t = format!("Nullable<{value}>");
                    (t.clone(), t)
                }
                _ => (value.clone(), value.clone()),
            };
            infos.push(Info {
                f,
                java,
                value,
                decl,
                boxed,
            });
        }
        let (fixed_infos, infos): (Vec<Info>, Vec<Info>) = infos
            .into_iter()
            .partition(|i| i.f.fixed.is_some() && !form_only);
        let fixed: Vec<FixedView> = fixed_infos
            .iter()
            .filter_map(|i| {
                Some(FixedView {
                    name: i.java.clone(),
                    wire: self.lit(&i.f.wire_name),
                    wire_code: docs::code(&i.f.wire_name),
                    lit: self.lit(i.f.fixed.as_ref()?.as_str()?),
                })
            })
            .collect();
        let additional = s.additional.as_ref().map(|a| {
            let value = if form_only {
                self.form_ty(a, &shadow)
            } else {
                x.ty(a, &shadow)
            };
            (
                unique_name("additionalProperties", &taken),
                format!("java.util.Map<String, {value}>"),
                a,
            )
        });

        // -- doc ------------------------------------------------------------------
        let mut params: Vec<String> = Vec::new();
        for i in &infos {
            let mut text: Vec<String> = Vec::new();
            let d = &i.f.doc;
            if let Some(t) = d.summary.as_deref().or(d.description.as_deref()) {
                let first = t.lines().map(str::trim).find(|l| !l.is_empty());
                if let Some(first) = first {
                    text.push(docs::escape(first));
                }
            }
            text.push(match (i.f.presence, i.f.nullable) {
                (Presence::Required, false) => {
                    format!("(JSON {}, required)", docs::code(&i.f.wire_name))
                }
                (Presence::Required, true) => format!(
                    "(JSON {}, required, may be {})",
                    docs::code(&i.f.wire_name),
                    docs::code("null")
                ),
                (Presence::Optional, false) => format!(
                    "(JSON {}, optional: {} when absent)",
                    docs::code(&i.f.wire_name),
                    docs::code("null")
                ),
                (Presence::Optional, true) => format!(
                    "(JSON {}, optional, may be {})",
                    docs::code(&i.f.wire_name),
                    docs::code("null")
                ),
            });
            text.extend(geirs_plugin::view::field_notes(i.f, &docs::code, "encoded"));
            if i.f.deprecated {
                text.push("Deprecated in the API description.".into());
            }
            params.push(format!("@param {} {}", i.java, text.join(" ")));
        }
        if let Some((n, _, _)) = &additional {
            params.push(format!(
                "@param {n} the properties the schema does not declare"
            ));
        }
        let mut extra = Vec::new();
        if form_only {
            extra.push(
                "Sent as a form body only (multipart or form-urlencoded); it has no JSON encoding."
                    .to_owned(),
            );
        }
        let doc = self.doc(def, &extra, &params);

        // -- the view ---------------------------------------------------------------
        let mut components: Vec<String> = infos
            .iter()
            .map(|i| format!("{} {}", i.decl, i.java))
            .collect();
        if let Some((n, t, _)) = &additional {
            components.push(format!("{t} {n}"));
        }
        let known: Vec<String> = s.fields.iter().map(|f| self.lit(&f.wire_name)).collect();
        let fields: Vec<FieldView> = infos
            .iter()
            .map(|i| {
                let (enc_fn, enc_call) = if form_only || i.f.read_only {
                    (String::new(), String::new())
                } else {
                    self.field_codec_enc(i.f, &format!("this.{}", i.java), &shadow)
                };
                FieldView {
                    name: i.java.clone(),
                    name_lit: self.lit(&i.java),
                    wire: self.lit(&i.f.wire_name),
                    wire_code: docs::code(&i.f.wire_name),
                    decl: i.decl.clone(),
                    boxed: i.boxed.clone(),
                    value: i.value.clone(),
                    optional: i.f.presence == Presence::Optional,
                    nullable: i.f.nullable,
                    primitive: is_primitive(&i.decl),
                    read_only: i.f.read_only,
                    deprecated: i.f.deprecated,
                    enc_fn,
                    enc_call,
                    dec: if form_only {
                        String::new()
                    } else {
                        self.field_codec_dec(i.f, &shadow)
                    },
                }
            })
            .collect();
        let additional_view = additional.as_ref().map(|(n, t, a)| AdditionalView {
            name: n.clone(),
            ty: t.clone(),
            enc_fn: if form_only {
                String::new()
            } else {
                x.enc_fn(a, &shadow)
            },
            dec_fn: if form_only {
                String::new()
            } else {
                x.dec_fn(a, &shadow)
            },
        });
        let view = StructView {
            package: x.package.clone(),
            doc,
            annotations: self.annotations(def),
            components,
            builder: self.wants_builder(s),
            form_only,
            deprecated_message: DEPRECATED_MESSAGE,
            json_value: JSON_VALUE,
            json_node: jn.to_string(),
            object_node: on.to_string(),
            creator: self.creator_lines(&name),
            decode_doc: self.decode_doc(&name),
            known_list: format!("java.util.List.of({})", known.join(", ")),
            after: String::new(),
            fixed,
            fields,
            additional: additional_view,
            name,
        };
        Ok((view, uses_nullable, uses_file))
    }

    /// Whether a struct gets a `Builder` (option `builders`).
    fn wants_builder(&self, s: &geirs_core::StructDef) -> bool {
        let o: JacksonOptions = self.cx.options().unwrap_or_default();
        match o.builders {
            Builders::All => true,
            Builders::None => false,
            Builders::Optional => {
                s.additional.is_some() || s.fields.iter().any(|f| f.presence == Presence::Optional)
            }
        }
    }

    /// The decoder of a field's value (its pointer override included).
    fn field_codec_dec(&self, f: &Field, shadow: &[String]) -> String {
        if self.cx.has_pointer_override(&f.source) {
            return self
                .x
                .override_dec(&self.cx.field_type_expr(f).code.to_string());
        }
        self.x.dec_fn(&f.ty, shadow)
    }

    /// `(encoder, call on this)` of a field's value.
    fn field_codec_enc(&self, f: &Field, this: &str, shadow: &[String]) -> (String, String) {
        if self.cx.has_pointer_override(&f.source) {
            let code = self.cx.field_type_expr(f).code.to_string();
            let e = self.x.override_enc(&code);
            let call = self.x.override_enc_call(&code, this);
            return (e, call);
        }
        (
            self.x.enc_fn(&f.ty, shadow),
            self.x.enc_call(&f.ty, this, shadow),
        )
    }

    /// The type of a form-only field: bytes become `FileUpload`.
    fn form_ty(&self, ty: &TypeRef, shadow: &[String]) -> String {
        match ty {
            TypeRef::Primitive(Primitive::Binary) => "FileUpload".to_owned(),
            TypeRef::Array { items } => format!("java.util.List<{}>", self.form_ty(items, shadow)),
            TypeRef::Map { values } => {
                format!("java.util.Map<String, {}>", self.form_ty(values, shadow))
            }
            TypeRef::Nullable { inner } => self.form_ty(inner, shadow),
            other => self.x.ty(other, shadow),
        }
    }

    pub(crate) fn creator_lines(&self, name: &str) -> Vec<String> {
        let jn = self.x.flavor.json_node();
        vec![
            format!(
                "    /** Reads a {{@link {name}}} from JSON; throws {{@link JsonDecodeException}} when it does not fit. */"
            ),
            format!("    {JSON_CREATOR}"),
            format!("    public static {name} fromJson({jn} node) {{"),
            "        return decodeJson(node, \"$\");".into(),
            "    }".into(),
        ]
    }

    pub(crate) fn decode_doc(&self, name: &str) -> Vec<String> {
        vec![format!(
            "    /** Reads a {{@link {name}}} from JSON at {{@code path}} (named in errors; {{@code $}} is the document). */"
        )]
    }

    // -- aliases ---------------------------------------------------------------

    fn alias_file(&self, def: &TypeDef, target: &TypeRef) -> Result<FileView> {
        let jn = self.x.flavor.json_node();
        let name = self.type_name(def);
        let x = &self.x;
        let value = x.ty(target, &[]);
        let nullable = matches!(target, TypeRef::Nullable { .. });
        let decl = if nullable {
            value.clone()
        } else {
            unboxed(&value).to_owned()
        };
        let mut body = Vec::new();
        if !nullable && !is_primitive(&decl) {
            body.push("    /**".into());
            body.push("     * Checks the value.".into());
            body.push("     *".into());
            body.push("     * @param value the value".into());
            body.push("     */".into());
            body.push(format!("    public {name} {{"));
            body.push("        java.util.Objects.requireNonNull(value, \"value\");".into());
            body.push("    }".into());
            body.push(String::new());
        }
        body.push("    /** This value as JSON. */".into());
        body.push(format!("    {JSON_VALUE}"));
        body.push(format!("    public {jn} toJson() {{"));
        body.push(format!(
            "        return {};",
            x.enc_call(target, "this.value", &[])
        ));
        body.push("    }".into());
        body.push(String::new());
        body.extend(self.creator_lines(&name));
        body.push(String::new());
        body.extend(self.decode_doc(&name));
        body.push(format!(
            "    public static {name} decodeJson({jn} node, String path) {{"
        ));
        body.push(format!(
            "        return new {name}({});",
            x.dec_call(target, "node", "path", &[])
        ));
        body.push("    }".into());
        let extra = vec![
            "A named type of the API description; Java has no type aliases, so the value is wrapped."
                .to_owned(),
        ];
        Ok(FileView {
            package: x.package.clone(),
            doc: self.doc(def, &extra, &["@param value the value".to_owned()]),
            annotations: self.annotations(def),
            header: format!("public record {name}({decl} value) {{"),
            body,
            footer: "}".into(),
        })
    }

    // -- tuples ----------------------------------------------------------------

    /// A record with one component per position; its tree codec reads and
    /// writes a JSON array of exactly that many items.
    fn tuple_file(&self, def: &TypeDef) -> Result<FileView> {
        let jn = self.x.flavor.json_node();
        let TypeKind::Tuple(t) = &def.kind else {
            return Err(geirs_plugin::PluginError::Other("not a tuple".into()));
        };
        let name = self.type_name(def);
        let x = &self.x;
        let n = t.items.len();
        let mut comps = Vec::new();
        let mut props = Vec::new();
        let mut tags = Vec::new();
        for item in &t.items {
            let prop = self.naming().field_name(&item.name);
            let value = x.ty(&item.ty, &[]);
            let decl = if matches!(item.ty, TypeRef::Nullable { .. }) {
                value
            } else {
                unboxed(&value).to_owned()
            };
            let text = item
                .doc
                .summary
                .as_deref()
                .or(item.doc.description.as_deref())
                .and_then(|t| t.lines().next())
                .map_or_else(|| format!("position {}", props.len()), docs::escape);
            tags.push(format!("@param {prop} {text}"));
            comps.push(format!("{decl} {prop}"));
            props.push(prop);
        }
        let mut body = Vec::new();
        body.push("    /** This value as JSON: an array of every position. */".into());
        body.push(format!("    {JSON_VALUE}"));
        body.push(format!("    public {jn} toJson() {{"));
        body.push("        return GeirsJson.array(".into());
        let last = n.saturating_sub(1);
        for (i, (item, prop)) in t.items.iter().zip(&props).enumerate() {
            let comma = if i == last { "" } else { "," };
            body.push(format!(
                "            {}{comma}",
                x.enc_call(&item.ty, &format!("this.{prop}"), &[])
            ));
        }
        body.push("        );".into());
        body.push("    }".into());
        body.push(String::new());
        body.extend(self.creator_lines(&name));
        body.push(String::new());
        body.extend(self.decode_doc(&name));
        body.push(format!(
            "    public static {name} decodeJson({jn} node, String path) {{"
        ));
        body.push(format!(
            "        {jn} items = GeirsJson.expectItems(node, path, {n});"
        ));
        body.push(format!("        return new {name}("));
        for (i, item) in t.items.iter().enumerate() {
            let comma = if i == last { "" } else { "," };
            body.push(format!(
                "            {}{comma}",
                x.dec_call(
                    &item.ty,
                    &format!("items.get({i})"),
                    &format!("path + \"[{i}]\""),
                    &[]
                )
            ));
        }
        body.push("        );".into());
        body.push("    }".into());
        let extra = vec![format!(
            "A JSON array of exactly {n} items; any other length fails to decode."
        )];
        Ok(FileView {
            package: x.package.clone(),
            doc: self.doc(def, &extra, &tags),
            annotations: self.annotations(def),
            header: format!("public record {name}({}) {{", comps.join(", ")),
            body,
            footer: "}".into(),
        })
    }

    // -- enums -----------------------------------------------------------------

    fn enum_file(&self, def: &TypeDef) -> Result<FileView> {
        let jn = self.x.flavor.json_node();
        let TypeKind::Enum(e) = &def.kind else {
            return Err(geirs_plugin::PluginError::Other("not an enum".into()));
        };
        let name = self.type_name(def);
        let (raw, raw_prim, suffix) = match e.repr {
            EnumRepr::String => ("String", "String", "String"),
            EnumRepr::Integer { bits, signed } => {
                let p = Primitive::Integer { bits, signed };
                let boxed = crate::types::JavaTypes::primitive(&self.x.opts, &p);
                (boxed, unboxed(boxed), self.x.primitive_suffix(&p))
            }
        };
        let lit = |v: &EnumValue| match v {
            EnumValue::String(s) => self.lit(s),
            EnumValue::Integer(i) => match raw_prim {
                "long" => format!("{i}L"),
                "short" => format!("(short) {i}"),
                "byte" => format!("(byte) {i}"),
                _ => i.to_string(),
            },
        };
        let mut taken: Vec<String> = Vec::new();
        let mut constants: Vec<(String, String, Vec<String>)> = Vec::new();
        for v in &e.variants {
            let c = enum_constant(&v.name);
            if taken.contains(&c) {
                self.collision(&def.source, "enum constants", &c);
            }
            taken.push(c.clone());
            constants.push((c, lit(&v.value), docs::javadoc("    ", &v.doc, &[], &[])));
        }
        let eq = |a: &str, b: &str| {
            if raw == "String" {
                format!("{a}.equals({b})")
            } else {
                format!("{a} == {b}")
            }
        };
        let x = &self.x;
        let package = x.package.clone();
        if !e.open {
            let mut body = Vec::new();
            let last = constants.len().saturating_sub(1);
            for (k, (c, l, doc)) in constants.iter().enumerate() {
                body.extend(doc.iter().cloned());
                let sep = if k == last { ";" } else { "," };
                body.push(format!("    {c}({l}){sep}"));
            }
            body.push(String::new());
            body.push(format!("    private final {raw_prim} value;"));
            body.push(String::new());
            body.push(format!("    {name}({raw_prim} value) {{"));
            body.push("        this.value = value;".into());
            body.push("    }".into());
            body.push(String::new());
            body.push("    /**".into());
            body.push("     * The wire value.".into());
            body.push("     *".into());
            body.push("     * @return the value sent in JSON".into());
            body.push("     */".into());
            body.push(format!("    public {raw_prim} value() {{"));
            body.push("        return this.value;".into());
            body.push("    }".into());
            body.push(String::new());
            body.push("    /**".into());
            body.push("     * The constant of a wire value.".into());
            body.push("     *".into());
            body.push("     * @param value the value sent in JSON".into());
            body.push("     * @return the constant".into());
            body.push(
                "     * @throws IllegalArgumentException when no constant has this value".into(),
            );
            body.push("     */".into());
            body.push(format!("    public static {name} of({raw_prim} value) {{"));
            body.push(format!("        for ({name} c : values()) {{"));
            body.push(format!("            if ({}) {{", eq("c.value", "value")));
            body.push("                return c;".into());
            body.push("            }".into());
            body.push("        }".into());
            body.push(format!(
                "        throw new IllegalArgumentException(\"not a value of {name}: \" + value);"
            ));
            body.push("    }".into());
            body.push(String::new());
            body.push("    /** This value as JSON. */".into());
            body.push(format!("    {JSON_VALUE}"));
            body.push(format!("    public {jn} toJson() {{"));
            body.push(format!(
                "        return GeirsJson.encode{suffix}(this.value);"
            ));
            body.push("    }".into());
            body.push(String::new());
            body.extend(self.creator_lines(&name));
            body.push(String::new());
            body.extend(self.decode_doc(&name));
            body.push(format!(
                "    public static {name} decodeJson({jn} node, String path) {{"
            ));
            body.push(format!(
                "        {raw_prim} v = GeirsJson.decode{suffix}(node, path);"
            ));
            body.push(format!("        for ({name} c : values()) {{"));
            body.push(format!("            if ({}) {{", eq("c.value", "v")));
            body.push("                return c;".into());
            body.push("            }".into());
            body.push("        }".into());
            body.push(format!(
                "        throw GeirsJson.error(path, \"not a value of {name}: \" + v);"
            ));
            body.push("    }".into());
            return Ok(FileView {
                package,
                doc: self.doc(def, &[], &[]),
                annotations: if def.deprecated {
                    vec!["@Deprecated".into()]
                } else {
                    Vec::new()
                },
                header: format!("public enum {name} {{"),
                body,
                footer: "}".into(),
            });
        }

        // Open: a sealed interface over the known values and the others.
        let (known, unknown) = enum_nested_names(self.naming(), def);
        let mut body = Vec::new();
        for (c, _, doc) in &constants {
            body.extend(doc.iter().cloned());
            body.push(format!("    {name} {c} = {known}.{c};"));
            body.push(String::new());
        }
        body.push("    /**".into());
        body.push("     * The wire value, known or not.".into());
        body.push("     *".into());
        body.push("     * @return the value sent in JSON".into());
        body.push("     */".into());
        body.push(format!("    {raw_prim} value();"));
        body.push(String::new());
        body.push("    /** This value as JSON. */".into());
        body.push(format!("    {JSON_VALUE}"));
        body.push(format!("    default {jn} toJson() {{"));
        body.push(format!("        return GeirsJson.encode{suffix}(value());"));
        body.push("    }".into());
        body.push(String::new());
        body.push("    /**".into());
        body.push(
            "     * The value of a wire value: a known constant, or an unknown value.".into(),
        );
        body.push("     *".into());
        body.push("     * @param value the value sent in JSON".into());
        body.push("     * @return the value".into());
        body.push("     */".into());
        body.push(format!("    static {name} of({raw_prim} value) {{"));
        if raw == "String" {
            body.push("        java.util.Objects.requireNonNull(value, \"value\");".into());
        }
        body.push(format!("        for ({known} c : {known}.values()) {{"));
        body.push(format!("            if ({}) {{", eq("c.value()", "value")));
        body.push("                return c;".into());
        body.push("            }".into());
        body.push("        }".into());
        body.push(format!("        return new {unknown}(value);"));
        body.push("    }".into());
        body.push(String::new());
        body.extend(self.creator_lines(&name));
        body.push(String::new());
        body.extend(self.decode_doc(&name));
        body.push(format!(
            "    static {name} decodeJson({jn} node, String path) {{"
        ));
        body.push(format!(
            "        return of(GeirsJson.decode{suffix}(node, path));"
        ));
        body.push("    }".into());
        body.push(String::new());
        body.push("    /** The values this client knows. */".into());
        body.push(format!("    enum {known} implements {name} {{"));
        let last = constants.len().saturating_sub(1);
        for (k, (c, l, doc)) in constants.iter().enumerate() {
            body.extend(doc.iter().map(|d| format!("    {d}")));
            let sep = if k == last { ";" } else { "," };
            body.push(format!("        {c}({l}){sep}"));
        }
        body.push(String::new());
        body.push(format!("        private final {raw_prim} value;"));
        body.push(String::new());
        body.push(format!("        {known}({raw_prim} value) {{"));
        body.push("            this.value = value;".into());
        body.push("        }".into());
        body.push(String::new());
        body.push("        @Override".into());
        body.push(format!("        public {raw_prim} value() {{"));
        body.push("            return this.value;".into());
        body.push("        }".into());
        body.push("    }".into());
        body.push(String::new());
        body.push("    /**".into());
        body.push(
            "     * A value this client does not know; it is kept and encoded unchanged.".into(),
        );
        body.push("     *".into());
        body.push("     * @param value the value sent in JSON".into());
        body.push("     */".into());
        body.push(format!(
            "    record {unknown}({raw_prim} value) implements {name} {{"
        ));
        if raw == "String" {
            body.push("        /**".into());
            body.push("         * Checks the value.".into());
            body.push("         *".into());
            body.push("         * @param value the value sent in JSON".into());
            body.push("         */".into());
            body.push(format!("        public {unknown} {{"));
            body.push("            java.util.Objects.requireNonNull(value, \"value\");".into());
            body.push("        }".into());
        }
        body.push("    }".into());
        let extra = vec![format!(
            "Open: values not listed here decode to {{@link {unknown}}} and are encoded unchanged."
        )];
        Ok(FileView {
            package,
            doc: self.doc(def, &extra, &[]),
            annotations: if def.deprecated {
                vec!["@Deprecated".into()]
            } else {
                Vec::new()
            },
            header: format!(
                "public sealed interface {name} permits {name}.{known}, {name}.{unknown} {{"
            ),
            body,
            footer: "}".into(),
        })
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_testkit::views::assert_view;

    fn field(name: &str) -> FieldView {
        FieldView {
            name: name.to_owned(),
            name_lit: format!("\"{name}\""),
            wire: format!("\"{name}\""),
            wire_code: format!("`{name}`"),
            decl: "String".to_owned(),
            boxed: "String".to_owned(),
            value: "String".to_owned(),
            optional: false,
            nullable: false,
            primitive: false,
            read_only: false,
            deprecated: false,
            enc_fn: "GeirsJson::str".to_owned(),
            enc_call: format!("GeirsJson.str(this.{name})"),
            dec: "GeirsJson::decodeString".to_owned(),
        }
    }

    fn view(
        fields: Vec<FieldView>,
        additional: bool,
        builder: bool,
        form_only: bool,
    ) -> StructView {
        StructView {
            package: "acme".to_owned(),
            name: "Pet".to_owned(),
            doc: vec!["/** A pet. */".to_owned()],
            annotations: vec!["@Deprecated".to_owned()],
            components: fields
                .iter()
                .map(|f| format!("{} {}", f.decl, f.name))
                .collect(),
            builder,
            form_only,
            deprecated_message: DEPRECATED_MESSAGE,
            json_value: JSON_VALUE,
            json_node: "tools.jackson.databind.JsonNode".to_owned(),
            object_node: "tools.jackson.databind.node.ObjectNode".to_owned(),
            creator: vec!["    // creator".to_owned()],
            decode_doc: vec!["    // decode doc".to_owned()],
            known_list: "java.util.List.of(\"a\")".to_owned(),
            after: "// after".to_owned(),
            fixed: Vec::new(),
            fields,
            additional: additional.then(|| AdditionalView {
                name: "additionalProperties".to_owned(),
                ty: "java.util.Map<String, String>".to_owned(),
                enc_fn: "GeirsJson::str".to_owned(),
                dec_fn: "GeirsJson::decodeString".to_owned(),
            }),
        }
    }

    #[test]
    fn struct_view_matches_its_template() {
        let set =
            geirs_plugin::TemplateSet::new(TEMPLATES, None, &mut Diagnostics::default()).unwrap();
        let fields = vec![
            field("a"),
            FieldView {
                optional: true,
                nullable: true,
                deprecated: true,
                ..field("b")
            },
            FieldView {
                optional: true,
                ..field("c")
            },
            FieldView {
                nullable: true,
                ..field("d")
            },
            FieldView {
                primitive: true,
                decl: "int".to_owned(),
                boxed: "Integer".to_owned(),
                read_only: true,
                enc_fn: String::new(),
                enc_call: String::new(),
                ..field("e")
            },
        ];
        let out = assert_view(
            &set,
            "jackson/struct.java.jinja",
            &view(fields, true, true, false),
            &[],
        );
        for needle in [
            "package acme;\n\n/** A pet. */\n@Deprecated\npublic record Pet(String a, String b, String c, String d, int e) {\n",
            "        java.util.Objects.requireNonNull(a, \"a\");\n        b = b == null ? Nullable.absent() : b;\n",
            "        additionalProperties = additionalProperties == null ? new java.util.LinkedHashMap<>() : additionalProperties;\n",
            "    @Deprecated\n    public String b() {\n        return this.b;\n    }\n",
            "        GeirsJson.putNullable(_o, \"b\", this.b, GeirsJson::str);\n        GeirsJson.putOptional(_o, \"c\", this.c, GeirsJson::str);\n        _o.set(\"d\", GeirsJson.orNull(this.d, GeirsJson::str));\n        GeirsJson.putAdditional(_o, this.additionalProperties,",
            "GeirsJson.optionalNullable(_o, \"b\", path, GeirsJson::decodeString),\n",
            "        private String b = Nullable.absent();\n",
            "        public Builder b(String b) {\n",
            "                    java.util.Objects.requireNonNull(this.e, \"e\"),\n                    this.additionalProperties);\n",
            "}\n\n// after\n",
        ] {
            assert!(out.contains(needle), "{needle}\n{out}");
        }
        // The shapes without fields, extras, builder and codec render too.
        let bare = assert_view(
            &set,
            "jackson/struct.java.jinja",
            &view(Vec::new(), false, true, true),
            &[],
        );
        assert!(bare.contains("public record Pet() {\n"), "{bare}");
        assert!(bare.contains("        return new Pet();\n"), "{bare}");
        assert!(!bare.contains("toJson"), "{bare}");
    }
}
