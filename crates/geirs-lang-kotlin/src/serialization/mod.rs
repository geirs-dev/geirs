//! The `kotlinx-serialization` model backend.
//!
//! Every IR type becomes one declaration in the file of its split unit
//! (`<Root>.kt`, see [`crate::layout`]); the helpers the
//! declarations use go to `ModelRuntime.kt`. Rust code here builds finished
//! lines of Kotlin; the templates in `templates/kotlinx-serialization/` only lay them out.
//!
//! The models do not depend on how the caller configures `Json`: unknown
//! properties are ignored per class (`@JsonIgnoreUnknownKeys`), absent
//! optional properties are never written (`@EncodeDefault(NEVER)`), and
//! unions, enums, extra properties and read-only fields have hand-written
//! serializers. `defaultJson` (in `ModelRuntime.kt`) is a ready-made instance.
//!
//! # Mapping
//!
//! | IR | Kotlin |
//! |---|---|
//! | struct | `@Serializable data class` (a plain `class` with `equals`/`hashCode` when it has no properties); unknown properties are ignored; `additional` ones are kept in a `@Transient additionalProperties` map filled by a hand-written `Serializer` that wraps the generated one (`@KeepGeneratedSerializer`) |
//! | read-only field | decoded, never encoded (the class's `Serializer` drops it) |
//! | enum, closed | `enum class X(val value: T)` with a `Serializer` (string and integer values alike) |
//! | enum, open | `sealed interface X { val value: T }` with one `data object` per value, `data class Unknown(value)`, and `X.of(value)` |
//! | tagged union | `sealed interface X` with one nested `data class V(val value: Payload)` (or `data object V`) per variant and, when open, `data class Unknown(val tag: String, val raw: JsonElement)`; a hand-written `Serializer` per tag style |
//! | untagged union | `sealed interface X` decoding variant by variant, in order |
//! | tuple | `data class X(val item0: A, val item1: B)` with a hand-written `Serializer` over a `JsonArray` (exactly that many items) |
//! | alias | `typealias`; a recursive alias becomes a `@JvmInline value class` |
//! | form-only struct with a bytes field | plain `data class` (no serializer), bytes as `FileUpload` |
//!
//! # Nullable matrix (`docs/ir.md` §6)
//!
//! | presence | nullable | Kotlin | decoding / encoding |
//! |---|---|---|---|
//! | required | no | `val x: T` | required / written |
//! | required | yes | `val x: T?` | required (may be `null`) / written, `null` included |
//! | optional | no | `val x: T? = null` | may be absent / not written when `null` (`@EncodeDefault(NEVER)`) |
//! | optional | yes | `val x: Nullable<T> = Nullable.Absent` (`Absent`, `Null`, `Value(T)`) | three states / `Absent` not written, `Null` written as `null` |
//!
//! # Recursion
//!
//! Kotlin classes are references: recursive structs and unions need no
//! indirection. A recursive alias (`typealias` cannot refer to itself) is a
//! value class around its target.
//!
//! # Deprecation
//!
//! Deprecated types and fields carry `@Deprecated`. The generated code that
//! mentions them (constructors, serializers) would warn, so a model file
//! with deprecated items starts with `@file:Suppress("DEPRECATION")`, the
//! Kotlin form of the one allowed suppression (`docs/writing-a-plugin.md`
//! §6.2). Callers who use a deprecated item still get the warning.

pub mod codec;
use crate::docs;
mod unions;

use std::collections::{BTreeMap, BTreeSet};

use geirs_core::{
    Diagnostic, EnumRepr, EnumValue, Feature, Field, Presence, Primitive, TypeDef, TypeId,
    TypeKind, TypeRef,
};
use geirs_plugin::client::has_bytes;
use geirs_plugin::{Code, EmitCtx, ModelBackend, ModelCap, Output, Result, Template};
use serde::Serialize;

pub use codec::SerializationCodec;

use crate::naming::{has_word, package_code, unescape};
use crate::options::KotlinOptions;
use crate::types::KotlinTypes;

/// The `kotlinx-serialization` model backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct SerializationBackend;

static TEMPLATES: &[Template] = &[
    Template {
        name: "kotlinx-serialization/models.kt.jinja",
        source: include_str!("../../templates/kotlinx-serialization/models.kt.jinja"),
    },
    Template {
        name: "kotlinx-serialization/struct.kt.jinja",
        source: include_str!("../../templates/kotlinx-serialization/struct.kt.jinja"),
    },
    Template {
        name: "kotlinx-serialization/_macros.kt.jinja",
        source: include_str!("../../templates/kotlinx-serialization/_macros.kt.jinja"),
    },
    Template {
        name: "kotlinx-serialization/block.kt.jinja",
        source: include_str!("../../templates/kotlinx-serialization/block.kt.jinja"),
    },
    Template {
        name: "kotlinx-serialization/model_runtime.kt.jinja",
        source: include_str!("../../templates/kotlinx-serialization/model_runtime.kt.jinja"),
    },
];

impl ModelBackend for SerializationBackend {
    fn id(&self) -> &'static str {
        "kotlinx-serialization"
    }

    fn description(&self) -> &'static str {
        "kotlinx.serialization data classes, enums and sealed interfaces, with custom serializers for unions, open enums, extra properties and nullable optional fields"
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
        &SerializationCodec
    }
}

/// The message of `@Deprecated` on deprecated types and fields.
pub const DEPRECATED_MESSAGE: &str = "this is deprecated in the API description";

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct ModelsView {
    file_annotations: Vec<String>,
    package: String,
    imports: Vec<String>,
    items: Vec<String>,
}

/// The view of `kotlinx-serialization/struct.kt.jinja`.
#[derive(Serialize)]
struct StructView {
    name: String,
    vis: String,
    doc: Vec<String>,
    deprecated: bool,
    deprecated_message: String,
    form_only: bool,
    custom: bool,
    fields: Vec<FieldView>,
    additional: Option<AdditionalView>,
    known: Vec<String>,
    read_only: Vec<String>,
    fixed: Vec<FixedView>,
    name_lit: String,
}

/// A field with a fixed value: a `@Transient` property the serializer writes.
#[derive(Serialize)]
struct FixedView {
    name: String,
    ty: String,
    value: String,
    wire: String,
}

/// One constructor parameter of a [`StructView`].
#[derive(Serialize)]
struct FieldView {
    name: String,
    ty: String,
    default: String,
    doc: Vec<String>,
    deprecated: bool,
    deprecated_message: String,
    renamed: bool,
    wire: String,
}

/// The map of properties the schema does not declare.
#[derive(Serialize)]
struct AdditionalView {
    name: String,
    ty: String,
    ser: String,
}

#[derive(Serialize)]
pub(crate) struct BlockView {
    /// KDoc and annotation lines.
    head: Vec<String>,
    /// The declaration line(s), without the body's opening brace.
    header: Vec<String>,
    /// Body lines (indented); empty: no braces.
    body: Vec<String>,
}

// ---------------------------------------------------------------------------
// Generator
// ---------------------------------------------------------------------------

pub(crate) struct Gen<'a> {
    pub(crate) cx: &'a EmitCtx<'a>,
    pub(crate) opts: KotlinOptions,
    pub(crate) vis: &'static str,
    /// The visibility prefix of members of an interface (`public ` or
    /// nothing: interface members cannot be `internal`, they inherit the
    /// interface's).
    pub(crate) ivis: &'static str,
    /// The package as Kotlin code (keyword segments in backticks).
    pub(crate) pkg: String,
}

/// A name not in `taken`: `base`, else `base` + a number.
pub(crate) fn unique_name(base: &str, taken: &[String]) -> String {
    geirs_plugin::Dedupe::Number.first_free(base, |c| taken.iter().any(|t| unescape(t) == c))
}

/// The `@file:` annotations and imports a file with this `body` needs.
fn file_header(body: &str, deprecated: bool) -> (Vec<String>, Vec<String>) {
    let has = |w: &str| has_word(body, w);
    let mut use_serializers = Vec::new();
    if has("OffsetDateTime") {
        use_serializers.push("OffsetDateTimeSerializer::class");
    }
    if has("UUID") {
        use_serializers.push("UuidSerializer::class");
    }
    if has("ByteArray") {
        use_serializers.push("Base64Serializer::class");
    }
    let experimental = [
        "EncodeDefault",
        "JsonIgnoreUnknownKeys",
        "KeepGeneratedSerializer",
        "SerialDescriptor",
    ]
    .iter()
    .any(|w| has(w));
    let mut file_annotations = Vec::new();
    if experimental {
        file_annotations.push("@file:OptIn(ExperimentalSerializationApi::class)".to_owned());
    }
    if deprecated {
        file_annotations.push("@file:Suppress(\"DEPRECATION\")".to_owned());
    }
    if !use_serializers.is_empty() {
        file_annotations.push(format!(
            "@file:UseSerializers({})",
            use_serializers.join(", ")
        ));
    }
    let mut imports: BTreeSet<&str> = BTreeSet::new();
    if experimental {
        imports.insert("kotlinx.serialization.ExperimentalSerializationApi");
    }
    if !use_serializers.is_empty() {
        imports.insert("kotlinx.serialization.UseSerializers");
    }
    for (word, import) in [
        ("EncodeDefault", "kotlinx.serialization.EncodeDefault"),
        (
            "KeepGeneratedSerializer",
            "kotlinx.serialization.KeepGeneratedSerializer",
        ),
        ("KSerializer", "kotlinx.serialization.KSerializer"),
        ("SerialName", "kotlinx.serialization.SerialName"),
        ("Serializable", "kotlinx.serialization.Serializable"),
        (
            "SerializationException",
            "kotlinx.serialization.SerializationException",
        ),
        ("Transient", "kotlinx.serialization.Transient"),
        (
            "ListSerializer",
            "kotlinx.serialization.builtins.ListSerializer",
        ),
        (
            "MapSerializer",
            "kotlinx.serialization.builtins.MapSerializer",
        ),
        (
            "SerialDescriptor",
            "kotlinx.serialization.descriptors.SerialDescriptor",
        ),
        ("Decoder", "kotlinx.serialization.encoding.Decoder"),
        ("Encoder", "kotlinx.serialization.encoding.Encoder"),
        (
            "JsonIgnoreUnknownKeys",
            "kotlinx.serialization.json.JsonIgnoreUnknownKeys",
        ),
        ("JsonElement", "kotlinx.serialization.json.JsonElement"),
        ("JsonArray", "kotlinx.serialization.json.JsonArray"),
        ("JsonObject", "kotlinx.serialization.json.JsonObject"),
        ("JsonNull", "kotlinx.serialization.json.JsonNull"),
        ("JsonPrimitive", "kotlinx.serialization.json.JsonPrimitive"),
        ("OffsetDateTime", "java.time.OffsetDateTime"),
        ("UUID", "java.util.UUID"),
    ] {
        if has(word) {
            imports.insert(import);
        }
    }
    if body.contains(".nullable)") || body.contains(".nullable,") {
        imports.insert("kotlinx.serialization.builtins.nullable");
    }
    // `String.serializer()` and friends are extensions.
    let builtin = [
        "String", "Boolean", "Byte", "Short", "Int", "Long", "Float", "Double", "UByte", "UShort",
        "UInt", "ULong",
    ]
    .iter()
    .any(|p| body.contains(&format!("{p}.serializer()")));
    if builtin {
        imports.insert("kotlinx.serialization.builtins.serializer");
    }
    (
        file_annotations,
        imports.into_iter().map(str::to_owned).collect(),
    )
}

impl<'a> Gen<'a> {
    pub(crate) fn new(cx: &'a EmitCtx<'a>) -> Result<Self> {
        let opts: KotlinOptions = cx.options()?;
        let vis = opts.vis();
        let ivis = if vis == "public " { "public " } else { "" };
        let pkg = package_code(&crate::project::package_name(cx, &opts));
        Ok(Self {
            cx,
            opts,
            vis,
            ivis,
            pkg,
        })
    }

    pub(crate) fn naming(&self) -> &dyn geirs_plugin::Naming {
        self.cx.naming()
    }

    pub(crate) fn name(&self, def: &TypeDef) -> String {
        self.naming().type_name(&def.name)
    }

    pub(crate) fn name_of(&self, id: &TypeId) -> String {
        match self.cx.ir.types.get(id) {
            Some(def) => self.name(def),
            None => self.naming().type_name(&geirs_core::Name::new(id.as_str())),
        }
    }

    /// The name of a variant (enum entry or union variant class) of the
    /// type `owner`: a nested class named like its enclosing type would
    /// shadow it, so that one gets a `Variant` suffix.
    pub(crate) fn variant(&self, owner: &str, name: &geirs_core::Name) -> String {
        let v = self.naming().variant_name(name);
        if v == owner { format!("{v}Variant") } else { v }
    }

    /// A string literal.
    pub(crate) fn lit(&self, s: &str) -> String {
        self.naming().string_literal(s)
    }

    /// The Kotlin type of `ty` (`[targets.types]` overrides applied).
    pub(crate) fn ty(&self, ty: &TypeRef) -> String {
        self.ty_in(ty, &[])
    }

    /// The Kotlin type of `ty` inside a declaration whose nested classes
    /// are named `scope`: a spec type with one of those names is qualified
    /// with the package.
    pub(crate) fn ty_in(&self, ty: &TypeRef, scope: &[String]) -> String {
        KotlinTypes::render_in(self.cx, &self.opts, &self.pkg, ty, scope)
    }

    fn qualified(&self, name: &str, scope: &[String]) -> String {
        if scope.iter().any(|s| s == name) {
            format!("{}.{name}", self.pkg)
        } else {
            name.to_owned()
        }
    }

    /// An expression evaluating to the `KSerializer` of `ty`.
    pub(crate) fn ser(&self, ty: &TypeRef, scope: &[String]) -> Code {
        if self.cx.is_overridden(ty) {
            return Code::wrap(
                "kotlinx.serialization.serializer<",
                &self.cx.type_expr(ty).code,
                ">()",
            );
        }
        match ty {
            TypeRef::Primitive(p) => Code::new(match KotlinTypes::primitive(&self.opts, p) {
                "ByteArray" => "Base64Serializer".to_owned(),
                "OffsetDateTime" => "OffsetDateTimeSerializer".to_owned(),
                "UUID" => "UuidSerializer".to_owned(),
                other => format!("{other}.serializer()"),
            }),
            TypeRef::Named { id } => match self.cx.ir.types.get(id).map(|d| (d, &d.kind)) {
                Some((d, TypeKind::Alias(a)))
                    if d.recursive_via.is_empty() && self.cx.type_override(id).is_none() =>
                {
                    self.ser(&a.target, scope)
                }
                _ => Code::wrap(
                    "",
                    &Code::model(id, self.qualified(&self.name_of(id), scope)),
                    ".serializer()",
                ),
            },
            TypeRef::Array { items } => Code::wrap("ListSerializer(", &self.ser(items, scope), ")"),
            TypeRef::Map { values } => Code::wrap(
                "MapSerializer(String.serializer(), ",
                &self.ser(values, scope),
                ")",
            ),
            TypeRef::Nullable { inner } => Code::wrap("", &self.ser(inner, scope), ".nullable"),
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
            TypeRef::Array { items } => format!("List<{}>", self.form_ty(items)),
            TypeRef::Map { values } => format!("Map<String, {}>", self.form_ty(values)),
            TypeRef::Nullable { inner } => format!("{}?", self.form_ty(inner)),
            other => self.ty(other),
        }
    }

    pub(crate) fn doc(&self, indent: &str, def: &TypeDef, extra: &[String]) -> Vec<String> {
        let mut extra = extra.to_vec();
        if let Some(c) = docs::constraints_line(&def.constraints) {
            extra.push(c);
        }
        docs::comment(indent, &def.doc, &extra)
    }

    /// KDoc and `@Deprecated` lines of a declaration.
    pub(crate) fn head(&self, def: &TypeDef, extra: &[String]) -> Vec<String> {
        let mut head = self.doc("", def, extra);
        if def.deprecated {
            head.push(self.deprecated(""));
        }
        head
    }

    pub(crate) fn deprecated(&self, indent: &str) -> String {
        format!("{indent}@Deprecated({})", self.lit(DEPRECATED_MESSAGE))
    }

    pub(crate) fn collision(&self, pointer: &str, what: &str, name: &str) {
        self.cx.emit(
            Diagnostic::new(
                "E-NAME-COLLISION",
                Some(pointer),
                format!("two {what} are named `{name}` in Kotlin"),
            )
            .with_hint("rename one with `[targets.names]`"),
        );
    }

    pub(crate) fn render(&self, view: &BlockView) -> Result<String> {
        self.cx.render("kotlinx-serialization/block.kt.jinja", view)
    }

    fn emit(&self, out: &mut Output) -> Result<()> {
        let cx = self.cx;
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for (id, def) in &cx.ir.types {
            if cx.type_override(id).is_some() {
                continue;
            }
            let name = self.name(def);
            if let Some(prev) = seen.insert(name.clone(), id.as_str().to_owned()) {
                self.collision(&def.source, "types", &format!("{name}` (also `{prev}"));
            }
        }
        if cx.common_options().validation == geirs_plugin::Validation::On {
            cx.warn(
                "W-SPEC-IGNORED",
                None,
                "validation = \"on\" has no effect with the `kotlinx-serialization` models: constraints are documentation only",
            );
        }
        let package = crate::project::package_name(cx, &self.opts);
        let dir = format!("src/main/kotlin/{}", package.replace('.', "/"));
        let deprecated_types: Vec<String> = cx
            .ir
            .types
            .iter()
            .filter(|(id, def)| def.deprecated && cx.type_override(id).is_none())
            .map(|(_, def)| self.name(def))
            .collect();
        let mut body = String::new();
        let mut best_fit = false;
        for unit in crate::layout::layout(cx) {
            let mut items = Vec::new();
            let mut deprecated = false;
            for id in &unit.types {
                let Some(def) = cx.ir.types.get(id) else {
                    continue;
                };
                deprecated |= def.deprecated;
                if let TypeKind::Struct(s) = &def.kind {
                    deprecated |= s.fields.iter().any(|f| f.deprecated);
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
                items.push(code);
            }
            let unit_body = items.join("\n\n");
            deprecated |= deprecated_types.iter().any(|n| has_word(&unit_body, n));
            let (file_annotations, imports) = file_header(&unit_body, deprecated);
            let file = cx.render(
                "kotlinx-serialization/models.kt.jinja",
                &ModelsView {
                    file_annotations,
                    package: self.pkg.clone(),
                    imports,
                    items,
                },
            )?;
            out.add(format!("{dir}/{}.kt", unit.stem), file)?;
            body.push_str(&unit_body);
            body.push_str("\n\n");
        }
        let has = |w: &str| has_word(&body, w);
        // A transport's signatures and bodies use types the models may not
        // (a date-time parameter, a list body, an inline multipart body with
        // a file): the runtime then needs their serializers and `FileUpload`.
        let ops = if cx.target.transport == "none" {
            String::new()
        } else {
            self.operation_types()
        };
        let uses = |w: &str| has(w) || has_word(&ops, w);
        let runtime = cx.render(
            "kotlinx-serialization/model_runtime.kt.jinja",
            &serde_json::json!({
                "vis": self.vis,
                "ivis": self.ivis,
                "package": self.pkg,
                "nullable": body.contains("Nullable<"),
                "date_time": has("OffsetDateTimeSerializer") || has("OffsetDateTime") || uses("OffsetDateTimeSerializer"),
                "uuid": has("UuidSerializer") || has("UUID") || uses("UuidSerializer"),
                "base64": has("ByteArray") || has("Base64Serializer") || uses("Base64Serializer"),
                "file_upload": uses("FileUpload"),
                "json_decoder": has("jsonDecoder"),
                "json_encoder": has("jsonEncoder"),
                "json_object": has("jsonObject"),
                "json_tag": has("jsonTag"),
                "best_fit": best_fit,
            }),
        )?;
        out.add(format!("{dir}/ModelRuntime.kt"), runtime)?;
        Ok(())
    }

    /// The serializers of the types the operations encode and decode, and
    /// `FileUpload` when an inline form body has a file, as text (what
    /// `ModelRuntime.kt` must provide for a transport).
    fn operation_types(&self) -> String {
        use geirs_core::{BodyKind, ResponseKind};
        let mut out = String::new();
        let add = |out: &mut String, t: &TypeRef| {
            out.push_str(&self.ser(t, &[]).to_string());
            out.push('\n');
        };
        for op in &self.cx.ir.operations {
            for p in &op.params {
                add(&mut out, &p.ty);
            }
            for c in op.body.iter().flat_map(|b| &b.contents) {
                match &c.kind {
                    BodyKind::Json { ty, .. } => add(&mut out, ty),
                    BodyKind::Multipart { id, parts } | BodyKind::FormUrlEncoded { id, parts } => {
                        for part in parts {
                            let item = geirs_plugin::client::part_item(part);
                            if matches!(item, TypeRef::Primitive(Primitive::Binary)) {
                                if id.is_none() {
                                    out.push_str("FileUpload\n");
                                }
                            } else {
                                add(&mut out, item);
                            }
                        }
                    }
                    BodyKind::Binary | BodyKind::Text => {}
                }
            }
            for c in op.responses.iter().flat_map(|r| &r.contents) {
                if let ResponseKind::Json { ty, .. } = &c.kind {
                    add(&mut out, ty);
                }
            }
        }
        out
    }

    // -- structs ---------------------------------------------------------------

    fn struct_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Struct(s) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.name(def);
        // Form-only types holding files have no JSON codec (decision 15).
        let form_only =
            def.usage.form && !def.usage.json && s.fields.iter().any(|f| has_bytes(&f.ty));
        let vis = self.vis;

        let mut fields: Vec<FieldView> = Vec::new();
        let mut taken: Vec<String> = Vec::new();
        let mut wires: Vec<String> = Vec::new();
        let mut read_only: Vec<String> = Vec::new();
        let mut fixed: Vec<FixedView> = Vec::new();
        for f in &s.fields {
            let kt = self.naming().field_name(&f.name);
            if taken.contains(&kt) {
                self.collision(&f.source, "properties", &kt);
            }
            taken.push(kt.clone());
            wires.push(f.wire_name.clone());
            if let (Some(v), false) = (&f.fixed, form_only) {
                fixed.push(FixedView {
                    name: kt,
                    ty: self.ty(&f.ty),
                    value: self.fixed_literal(v),
                    wire: self.lit(&f.wire_name),
                });
                continue;
            }
            if f.read_only && !form_only {
                read_only.push(f.wire_name.clone());
            }
            let value = if form_only {
                self.form_ty(&f.ty)
            } else {
                self.field_ty(f)
            };
            let (ty, default) = match (f.presence, f.nullable) {
                (Presence::Required, false) => (value, None),
                (Presence::Required, true) => (format!("{value}?"), None),
                (Presence::Optional, false) => (format!("{value}?"), Some("null")),
                (Presence::Optional, true) => {
                    (format!("Nullable<{value}>"), Some("Nullable.Absent"))
                }
            };
            let notes = geirs_plugin::view::field_notes(f, &docs::code, "encoded");
            // The KDoc is laid out one level deep (its width rule counts the
            // indent); the template indents it again.
            let doc = docs::comment("    ", &f.doc, &notes)
                .into_iter()
                .map(|l| l.strip_prefix("    ").unwrap_or(&l).to_owned())
                .collect();
            fields.push(FieldView {
                name: kt.clone(),
                ty,
                default: default.unwrap_or_default().to_owned(),
                doc,
                deprecated: f.deprecated,
                deprecated_message: self.lit(DEPRECATED_MESSAGE),
                renamed: unescape(&kt) != f.wire_name,
                wire: self.lit(&f.wire_name),
            });
        }
        let additional = s.additional.as_ref().map(|a| {
            let value = if form_only {
                self.form_ty(a)
            } else {
                self.ty(a)
            };
            AdditionalView {
                name: unique_name("additionalProperties", &taken),
                ty: value,
                ser: self.ser(a, &[]).to_string(),
            }
        });

        let mut extra = Vec::new();
        if form_only {
            extra.push(
                "Sent as a form body only (multipart or form-urlencoded); it has no JSON encoding."
                    .to_owned(),
            );
        }
        let custom =
            !form_only && (additional.is_some() || !read_only.is_empty() || !fixed.is_empty());
        let lits = |ws: &[String]| ws.iter().map(|w| self.lit(w)).collect::<Vec<_>>();
        self.cx.render(
            "kotlinx-serialization/struct.kt.jinja",
            &StructView {
                vis: vis.to_owned(),
                name_lit: self.lit(&name),
                name,
                doc: self.doc("", def, &extra),
                deprecated: def.deprecated,
                deprecated_message: self.lit(DEPRECATED_MESSAGE),
                form_only,
                custom,
                fields,
                additional,
                known: lits(&wires),
                read_only: lits(&read_only),
                fixed,
            },
        )
    }

    fn fixed_literal(&self, v: &serde_json::Value) -> String {
        match v {
            serde_json::Value::String(s) => self.lit(s),
            other => other.to_string(),
        }
    }

    // -- aliases ---------------------------------------------------------------

    fn alias_item(&self, def: &TypeDef, target: &TypeRef) -> Result<String> {
        let name = self.name(def);
        let vis = self.vis;
        let ty = self.ty(target);
        if def.recursive_via.is_empty() {
            return self.render(&BlockView {
                head: self.head(def, &[]),
                header: vec![format!("{vis}typealias {name} = {ty}")],
                body: Vec::new(),
            });
        }
        // A `typealias` cannot refer to itself: a value class.
        let mut head = self.doc("", def, &[]);
        head.push("@Serializable".to_owned());
        head.push("@JvmInline".to_owned());
        if def.deprecated {
            head.push(self.deprecated(""));
        }
        self.render(&BlockView {
            head,
            header: vec![format!("{vis}value class {name}({vis}val value: {ty})")],
            body: Vec::new(),
        })
    }

    // -- enums -----------------------------------------------------------------

    /// A Kotlin literal of an enum value of type `raw`.
    fn enum_lit(&self, raw: &str, v: &EnumValue) -> String {
        match v {
            EnumValue::String(s) => self.lit(s),
            EnumValue::Integer(i) => match raw {
                "Long" if *i == i64::MIN => "Long.MIN_VALUE".to_owned(),
                "Long" => format!("{i}L"),
                "ULong" => format!("{i}uL"),
                "UInt" => format!("{i}u"),
                "UByte" | "UShort" => format!("{i}u"),
                _ => i.to_string(),
            },
        }
    }

    fn enum_item(&self, def: &TypeDef) -> Result<String> {
        let TypeKind::Enum(e) = &def.kind else {
            return Ok(String::new());
        };
        let name = self.name(def);
        let vis = self.vis;
        let raw = match e.repr {
            EnumRepr::String => "String".to_owned(),
            EnumRepr::Integer { bits, signed } => {
                KotlinTypes::primitive(&self.opts, &Primitive::Integer { bits, signed }).to_owned()
            }
        };
        let mut taken: Vec<String> = Vec::new();
        let mut entries: Vec<(String, String, Vec<String>)> = Vec::new();
        for v in &e.variants {
            let entry = self.variant(&name, &v.name);
            if taken.contains(&entry) {
                self.collision(&def.source, "enum entries", &entry);
            }
            taken.push(entry.clone());
            entries.push((
                entry,
                self.enum_lit(&raw, &v.value),
                docs::comment("    ", &v.doc, &[]),
            ));
        }
        let descriptor = format!(
            "        override val descriptor: SerialDescriptor = SerialDescriptor({}, {raw}.serializer().descriptor)",
            self.lit(&format!("{}.{name}", self.pkg.replace('`', "")))
        );
        let mut body = Vec::new();
        if !e.open {
            for (entry, literal, doc) in &entries {
                body.extend(doc.iter().cloned());
                body.push(format!("    {entry}({literal}),"));
            }
            body.push("    ;".to_owned());
            body.push(String::new());
            body.push(format!(
                "    internal object Serializer : KSerializer<{name}> {{"
            ));
            body.push(descriptor);
            body.push(String::new());
            body.push(format!(
                "        override fun deserialize(decoder: Decoder): {name} {{"
            ));
            body.push(format!(
                "            val value = decoder.decodeSerializableValue({raw}.serializer())"
            ));
            body.push(format!(
                "            return {name}.entries.firstOrNull {{ it.value == value }}"
            ));
            body.push(format!(
                "                ?: throw SerializationException(\"unknown value $value for {name}\")"
            ));
            body.push("        }".to_owned());
            body.push(String::new());
            body.push(format!(
                "        override fun serialize(encoder: Encoder, value: {name}) {{"
            ));
            body.push(format!(
                "            encoder.encodeSerializableValue({raw}.serializer(), value.value)"
            ));
            body.push("        }".to_owned());
            body.push("    }".to_owned());
            let mut head = self.doc("", def, &[]);
            head.push(format!("@Serializable(with = {name}.Serializer::class)"));
            if def.deprecated {
                head.push(self.deprecated(""));
            }
            return self.render(&BlockView {
                head,
                header: vec![format!("{vis}enum class {name}({vis}val value: {raw})")],
                body,
            });
        }
        let ivis = self.ivis;
        let unknown = unique_name("Unknown", &taken);
        body.push(format!("    {ivis}val value: {raw}"));
        for (entry, literal, doc) in &entries {
            body.push(String::new());
            body.extend(doc.iter().cloned());
            body.push(format!("    {ivis}data object {entry} : {name} {{"));
            body.push(format!(
                "        override val value: {raw} get() = {literal}"
            ));
            body.push("    }".to_owned());
        }
        body.push(String::new());
        body.push(
            "    /** A value this client does not know; it is kept and encoded unchanged. */"
                .to_owned(),
        );
        body.push(format!(
            "    {ivis}data class {unknown}(override val value: {raw}) : {name}"
        ));
        body.push(String::new());
        body.push(format!("    {ivis}companion object {{"));
        body.push(
            "        /** The entry of `value`, or the unknown entry holding it. */".to_owned(),
        );
        body.push(format!(
            "        {ivis}fun of(value: {raw}): {name} = when (value) {{"
        ));
        for (entry, literal, _) in &entries {
            body.push(format!("            {literal} -> {entry}"));
        }
        body.push(format!("            else -> {unknown}(value)"));
        body.push("        }".to_owned());
        body.push("    }".to_owned());
        body.push(String::new());
        body.push(format!(
            "    {ivis}object Serializer : KSerializer<{name}> {{"
        ));
        body.push(descriptor);
        body.push(String::new());
        body.push(format!(
            "        override fun deserialize(decoder: Decoder): {name} = of(decoder.decodeSerializableValue({raw}.serializer()))"
        ));
        body.push(String::new());
        body.push(format!(
            "        override fun serialize(encoder: Encoder, value: {name}) {{"
        ));
        body.push(format!(
            "            encoder.encodeSerializableValue({raw}.serializer(), value.value)"
        ));
        body.push("        }".to_owned());
        body.push("    }".to_owned());
        let mut head = self.doc(
            "",
            def,
            &[format!(
                "Open: values not listed here decode to [{unknown}] and are encoded unchanged."
            )],
        );
        head.push(format!("@Serializable(with = {name}.Serializer::class)"));
        if def.deprecated {
            head.push(self.deprecated(""));
        }
        self.render(&BlockView {
            head,
            header: vec![format!("{vis}sealed interface {name}")],
            body,
        })
    }
}

/// The name of the fallback variant of an open enum or union (`Unknown`, or
/// `Unknown2` when a real variant is called `Unknown`); `None` for closed
/// ones and other kinds of types. The round-trip harness uses it.
pub fn fallback_case(naming: &dyn geirs_plugin::Naming, def: &TypeDef) -> Option<String> {
    let owner = naming.type_name(&def.name);
    let variant = |n: &geirs_core::Name| {
        let v = naming.variant_name(n);
        if v == owner { format!("{v}Variant") } else { v }
    };
    let taken: Vec<String> = match &def.kind {
        TypeKind::Enum(e) if e.open => e.variants.iter().map(|v| variant(&v.name)).collect(),
        TypeKind::TaggedUnion(u) if u.open => u.variants.iter().map(|v| variant(&v.name)).collect(),
        _ => return None,
    };
    Some(unique_name("Unknown", &taken))
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_testkit::views::assert_view;

    fn field(name: &str) -> FieldView {
        FieldView {
            name: name.to_owned(),
            ty: "Int".to_owned(),
            default: String::new(),
            doc: Vec::new(),
            deprecated: false,
            deprecated_message: "\"old\"".to_owned(),
            renamed: false,
            wire: format!("\"{name}\""),
        }
    }

    fn view(
        fields: Vec<FieldView>,
        additional: bool,
        read_only: bool,
        form_only: bool,
    ) -> StructView {
        StructView {
            name: "Pet".to_owned(),
            vis: "internal ".to_owned(),
            doc: vec!["/** A pet. */".to_owned()],
            deprecated: true,
            deprecated_message: "\"old\"".to_owned(),
            form_only,
            custom: (additional || read_only) && !form_only,
            fields,
            additional: additional.then(|| AdditionalView {
                name: "additionalProperties".to_owned(),
                ty: "String".to_owned(),
                ser: "String.serializer()".to_owned(),
            }),
            known: vec!["\"a\"".to_owned()],
            fixed: Vec::new(),
            read_only: if read_only {
                vec!["\"b\"".to_owned()]
            } else {
                Vec::new()
            },
            name_lit: "\"Pet\"".to_owned(),
        }
    }

    #[test]
    fn struct_view_matches_its_template() {
        let set =
            geirs_plugin::TemplateSet::new(TEMPLATES, None, &mut Diagnostics::default()).unwrap();
        let fields = vec![
            field("a"),
            FieldView {
                renamed: true,
                default: "null".to_owned(),
                deprecated: true,
                doc: vec!["/** Docs. */".to_owned()],
                ..field("b")
            },
            field("c"),
        ];
        let out = assert_view(
            &set,
            "kotlinx-serialization/struct.kt.jinja",
            &view(fields, true, true, false),
            &[],
        );
        for needle in [
            "@Serializable(with = Pet.Serializer::class)\n@KeepGeneratedSerializer\n@JsonIgnoreUnknownKeys\n@Deprecated(\"old\")\ninternal data class Pet(\n    internal val a: Int,\n\n    /** Docs. */\n    @Deprecated(\"old\")\n    @SerialName(\"b\")\n    @EncodeDefault(EncodeDefault.Mode.NEVER)\n    internal val b: Int = null,\n\n    internal val c: Int,\n\n    /** Properties not declared by the schema. */\n    @Transient\n    internal val additionalProperties: Map<String, String> = emptyMap(),\n) {\n",
            "private val known: Set<String> = setOf(\"a\")\n        private val readOnly: Set<String> = setOf(\"b\")\n",
            "JsonObject(obj - readOnly + extra)",
        ] {
            assert!(out.contains(needle), "{needle}\n{out}");
        }
        // The other shapes render too.
        let plain = assert_view(
            &set,
            "kotlinx-serialization/struct.kt.jinja",
            &view(Vec::new(), false, false, false),
            &[],
        );
        assert!(
            plain.contains("internal class Pet {\n    override fun equals"),
            "{plain}"
        );
        let form = assert_view(
            &set,
            "kotlinx-serialization/struct.kt.jinja",
            &view(vec![field("a")], false, false, true),
            &[],
        );
        assert!(
            form.starts_with("/** A pet. */\n@Deprecated(\"old\")\ninternal data class Pet(\n"),
            "{form}"
        );
        let read_only_only = assert_view(
            &set,
            "kotlinx-serialization/struct.kt.jinja",
            &view(vec![field("a")], false, true, false),
            &[],
        );
        assert!(
            read_only_only.contains("JsonObject(obj - readOnly))"),
            "{read_only_only}"
        );
    }
}
