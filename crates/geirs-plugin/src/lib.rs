//! The plugin contracts and the generation pipeline.
//!
//! A *target* (`[[targets]]` in `geirs.toml`) is one language plugin plus
//! one of its model backends plus one of its transport backends (or
//! `transport = "none"`). The roles (ADR `plugin-language-model-transport`):
//!
//! | Role | Trait | Owns |
//! |---|---|---|
//! | language | [`LanguagePlugin`] | naming ([`Naming`]), type mapping ([`TypeMapper`]), project files (`Cargo.toml`, `pyproject.toml`, …), file headers, the formatter hook |
//! | model backend | [`ModelBackend`] | type declarations and their (de)serialization; exposes a [`CodecContract`] |
//! | transport backend | [`TransportBackend`] | the client: requests, auth, errors; sees the models **only** through [`CodecContract`] |
//! | extension | [`Extension`] | optional add-ons at named hook points (ADR `config-extension-options`) |
//!
//! [`generate`] runs the pipeline (see its docs for the exact order) and
//! returns a virtual file tree ([`Output`]); [`write_output`] writes it with
//! a manifest so stale files can be cleaned up safely.
//!
//! Plugins receive an [`EmitCtx`]: the target's copy of the IR (with
//! per-target renames applied), validated options, type overrides, the
//! template environment and a diagnostics sink. Templates receive view
//! models computed in Rust, never the IR.
//!
//! `docs/writing-a-plugin.md` is the step-by-step guide; `geirs-lang-rust`
//! is the worked example.

#![forbid(unsafe_code)]

mod capabilities;
pub mod client;
mod code;
mod ctx;
pub mod docs;
mod format;
pub mod json_kinds;
pub mod layout;
mod options;
mod output;
mod package_name;
mod pipeline;
mod templates;
mod type_overrides;
pub mod untagged;
pub mod view;
mod wrap;

use geirs_core::{Feature, FormPart, Name, Operation, TypeDef, TypeId, TypeRef};

pub use capabilities::check_capabilities;
/// The rule that makes a taken name unique, for every kind of name.
pub use client::Dedupe;
pub use code::{Code, Piece};
pub use ctx::{EmitCtx, with_emit_ctx};
pub use format::{Formatter, format_with};
pub use options::{
    CommonOptions, Validation, merged_options_schema, validate_extension_options, validate_options,
};
pub use output::{
    CheckReport, CommentStyle, FileDrift, MANIFEST_FILE, Manifest, Output, WriteReport,
    check_output, header_lines, read_manifest, write_output,
};
pub use package_name::{api_name, client_name};
pub use pipeline::{
    GenerateError, Generated, Registry, Selection, generate, select, select_extensions,
};
pub use templates::{
    Template, TemplateSet, eject_templates, template_min_version, template_version,
};
pub use type_overrides::TypeOverrides;
pub use wrap::{WrapStyle, wrap_parts};

/// Version of the generator, stamped into file headers and manifests.
pub const GENERATOR_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The major version of geirs, as generated file headers print it (`v0`).
pub const GENERATOR_MAJOR: &str = env!("CARGO_PKG_VERSION_MAJOR");

/// The `transport` value meaning "models only" (no client).
pub const TRANSPORT_NONE: &str = "none";

/// Errors a plugin returns from an emit step.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    /// A template failed to load or render (a template bug, or a broken
    /// user override).
    #[error("template `{name}`: {message}")]
    Template { name: String, message: String },
    /// Two emitters produced the same file.
    #[error("file `{0}` is produced twice")]
    DuplicateFile(String),
    /// A path that is absolute, contains `..`, or is otherwise unsafe.
    #[error("invalid output path `{0}`: paths must be relative, `/`-separated, without `..`")]
    InvalidPath(String),
    /// Two emitters require the same dependency with different specs.
    #[error("dependency `{name}` is required as `{first}` and as `{second}`")]
    DependencyConflict {
        name: String,
        first: String,
        second: String,
    },
    /// Options did not deserialize into the plugin's options type (the
    /// schema check passed, so this is a plugin bug).
    #[error("options: {0}")]
    Options(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T, E = PluginError> = std::result::Result<T, E>;

// ---------------------------------------------------------------------------
// Roles
// ---------------------------------------------------------------------------

/// A target language: `rust`, `python`, `go`, …
///
/// Register an implementation in `geirs-registry` (`languages()`). Use a
/// unit struct so it can live in a `static`.
pub trait LanguagePlugin: Send + Sync {
    /// The id used in `[[targets]] language = "…"`.
    fn id(&self) -> &'static str;
    /// One line for `geirs plugins`.
    fn description(&self) -> &'static str;
    /// Case, reserved words and escaping.
    fn naming(&self) -> &dyn Naming;
    /// `TypeRef` → target type expression.
    fn type_mapper(&self) -> &dyn TypeMapper;
    /// Every model backend of this language. The first one is the default
    /// shown in docs; there is no implicit default in config.
    fn model_backends(&self) -> &[&'static dyn ModelBackend];
    /// Every transport backend of this language (not including `"none"`,
    /// which the core provides).
    fn transport_backends(&self) -> &[&'static dyn TransportBackend];
    /// JSON Schema (an object schema with `properties`) of the options this
    /// language reads from `[targets.options]`. Merged with
    /// [`CommonOptions`] and the selected backends' schemas; see
    /// [`merged_options_schema`].
    fn options_schema(&self) -> schemars::Schema;
    /// Embedded default templates owned by the language (project files).
    /// Names are prefixed with the language id (`rust/Cargo.toml.jinja`).
    fn templates(&self) -> &'static [Template];
    /// How to write the generated-file header in `path`, or `None` for
    /// files that cannot hold a comment (JSON). Called for every file.
    fn comment_style(&self, path: &str) -> Option<CommentStyle>;
    /// Project files (manifest, root module, …). Runs **after** the model
    /// and transport backends, so it can see their files and
    /// [`Output::dependencies`].
    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()>;
    /// Formatter hook, run on the finished tree (headers included). Use
    /// [`format_with`]: it warns (`W-FORMATTER-MISSING`) instead of
    /// failing when the tool is not on `PATH`.
    fn format(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let _ = (cx, out);
        Ok(())
    }
}

/// What a model backend offers a transport. A transport lists the ones it
/// needs in [`TransportBackend::requires`]; the core checks
/// `requires ⊆ provides` before emitting.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ModelCap {
    /// [`CodecContract::encode_json`] / [`CodecContract::decode_json`] work
    /// for every type with `usage.json`.
    JsonCodec,
    /// [`CodecContract::encode_text`] / [`CodecContract::decode_text`] work
    /// for parameter types (scalars, enums, arrays of them).
    TextCodec,
    /// Form-only types (`usage.form && !usage.json`) are emitted as plain
    /// models with a file type for bytes fields, and
    /// [`CodecContract::form_field`] / [`CodecContract::form_part`] work.
    FormModels,
    /// Optional nullable fields keep absent ≠ `null` (the four-state
    /// matrix, `docs/ir.md` §6).
    TriStateNull,
    /// Open enums and unions keep unknown values and re-encode them.
    OpenEnums,
    /// [`CodecContract::validate`] returns a check when `validation = "on"`.
    Validation,
}

impl ModelCap {
    pub const ALL: &'static [ModelCap] = &[
        ModelCap::JsonCodec,
        ModelCap::TextCodec,
        ModelCap::FormModels,
        ModelCap::TriStateNull,
        ModelCap::OpenEnums,
        ModelCap::Validation,
    ];
}

/// Declares types and how they are (de)serialized.
pub trait ModelBackend: Send + Sync {
    /// The id used in `[[targets]] models = "…"`.
    fn id(&self) -> &'static str;
    fn description(&self) -> &'static str;
    /// What it offers transports.
    fn provides(&self) -> &'static [ModelCap];
    /// The **type** features ([`Feature::is_type_feature`]) it can emit.
    /// A spec using another type feature fails with `E-CAPABILITY-MISSING`.
    fn supports(&self) -> &'static [Feature];
    /// Schema of the options it reads, merged into the target's options
    /// schema. `None`: no options of its own.
    fn options_schema(&self) -> Option<schemars::Schema> {
        None
    }
    /// Embedded templates, prefixed with the backend id (`serde/…`).
    fn templates(&self) -> &'static [Template];
    /// Emits every type in `cx.ir.types` (standalone ones included) except
    /// those replaced by a `[targets.types]` override
    /// ([`EmitCtx::type_override`]). Call [`EmitCtx::after_type`] for each
    /// emitted type and append what it returns.
    fn emit_models(&self, cx: &EmitCtx, out: &mut Output) -> Result<()>;
    /// How a transport encodes and decodes values of these models.
    fn codec(&self) -> &dyn CodecContract;
}

/// Builds the client.
pub trait TransportBackend: Send + Sync {
    /// The id used in `[[targets]] transport = "…"`. Never `"none"`.
    fn id(&self) -> &'static str;
    fn description(&self) -> &'static str;
    /// What it needs from the model backend.
    fn requires(&self) -> &'static [ModelCap];
    /// The **operation** features (not [`Feature::is_type_feature`]) it
    /// can emit: bodies, responses, parameter styles, auth schemes.
    fn supports(&self) -> &'static [Feature];
    fn options_schema(&self) -> Option<schemars::Schema> {
        None
    }
    /// Embedded templates, prefixed with the backend id (`reqwest/…`).
    fn templates(&self) -> &'static [Template];
    /// Emits the client. Encode and decode values only through
    /// [`EmitCtx::codec`]; call [`EmitCtx::after_operation`] per operation.
    fn emit_client(&self, cx: &EmitCtx, out: &mut Output) -> Result<()>;
}

/// An optional add-on (query helpers, retries, extra files).
///
/// Hook points, in pipeline order: [`before_models`](Extension::before_models),
/// [`after_type`](Extension::after_type) (called by the model backend for
/// each type), [`after_operation`](Extension::after_operation) (called by
/// the transport for each operation),
/// [`extra_files`](Extension::extra_files). v1 defines the hooks and ships
/// no extension; targets enable extensions with a `[targets.extensions.<id>]` table.
///
/// An extension owns the table `[targets.extensions.<id>]` (its presence
/// enables the extension):
/// [`options_schema`](Extension::options_schema) describes it (unknown keys
/// are rejected) and [`EmitCtx::extension_options`] reads it. Its
/// [`templates`](Extension::templates) join the target's template set; their
/// names start with the extension id.
pub trait Extension: Send + Sync {
    fn id(&self) -> &'static str;
    fn description(&self) -> &'static str;
    /// Languages it applies to; empty means all.
    fn languages(&self) -> &'static [&'static str] {
        &[]
    }
    /// The schema of `[targets.extensions.<id>]`: an object schema with
    /// `properties` (a `schemars` root schema of a struct). `None`: the
    /// extension has no options.
    fn options_schema(&self) -> Option<schemars::Schema> {
        None
    }
    /// Embedded templates, named `<id>/<file>`. They can be overridden like
    /// any other.
    fn templates(&self) -> &'static [Template] {
        &[]
    }
    /// Before the model backend runs.
    fn before_models(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let _ = (cx, out);
        Ok(())
    }
    /// Code appended right after a type's declaration, in the same file.
    fn after_type(&self, cx: &EmitCtx, id: &TypeId, def: &TypeDef) -> Result<Option<String>> {
        let _ = (cx, id, def);
        Ok(None)
    }
    /// Code appended after an operation's method, in the same file.
    fn after_operation(&self, cx: &EmitCtx, op: &Operation) -> Result<Option<String>> {
        let _ = (cx, op);
        Ok(None)
    }
    /// After the transport, before the language's project files.
    fn extra_files(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let _ = (cx, out);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Naming and type mapping (language-owned)
// ---------------------------------------------------------------------------

/// Turns IR [`Name`]s (word lists) into identifiers. Implementations case
/// the words, prefix names that start with a digit, and escape reserved
/// words. Every method must be a pure function of its input (determinism)
/// and must return a valid identifier for any non-empty word list.
pub trait Naming: Send + Sync {
    /// A type (`BlockObject`).
    fn type_name(&self, name: &Name) -> String;
    /// A struct field / property (`block_id`, `r#type`).
    fn field_name(&self, name: &Name) -> String;
    /// A union or enum variant (`TextInsert`).
    fn variant_name(&self, name: &Name) -> String;
    /// An operation's function or method (`list_documents`).
    fn operation_name(&self, name: &Name) -> String;
    /// A function parameter (`page_size`).
    fn param_name(&self, name: &Name) -> String;
    /// A module, package or file stem (`block_object`).
    fn module_name(&self, name: &Name) -> String;
    /// A string literal holding `value` exactly (`"a\"b"`).
    fn string_literal(&self, value: &str) -> String;
}

/// A type expression in the target language and what it needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct TypeExpr {
    /// The expression (`Vec<String>`, `list[str]`, `[]string`). Model types
    /// it names are [`Piece::Model`]s, never plain text.
    pub code: Code,
    /// Imports the expression needs, in the language's own syntax (a Rust
    /// `use` path, a Python `from x import y` line, a Go import path).
    /// Deduplicated and sorted by whoever writes them out.
    pub imports: Vec<String>,
}

impl TypeExpr {
    pub fn new(code: impl Into<Code>) -> Self {
        Self {
            code: code.into(),
            imports: Vec::new(),
        }
    }

    /// The same expression with `prefix` and `suffix` around it and the
    /// same imports (`Vec<` `T` `>`).
    #[must_use]
    pub fn wrapped(self, prefix: &str, suffix: &str) -> Self {
        Self {
            code: Code::wrap(prefix, &self.code, suffix),
            imports: self.imports,
        }
    }

    /// The model types the expression names.
    pub fn models(&self) -> Vec<(&TypeId, &str)> {
        self.code.models()
    }
}

/// Maps a [`TypeRef`] to a type expression.
///
/// The mapping is for a *value* position: presence and the `nullable` flag
/// of fields/params are applied by the model backend on top
/// ([`docs/ir.md` §6](../../docs/ir.md)). [`TypeRef::Nullable`] (nested
/// positions) is mapped here.
///
/// **Always recurse through [`EmitCtx::type_expr`]**, not `self.map`, so
/// `[targets.types]` overrides apply to nested positions too
/// (`Vec<OverriddenType>`).
pub trait TypeMapper: Send + Sync {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr;
}

// ---------------------------------------------------------------------------
// CodecContract
// ---------------------------------------------------------------------------

/// A code fragment handed to a transport.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct Snippet {
    /// An expression in the target language; model types it names are
    /// [`Piece::Model`]s.
    pub code: Code,
    /// Imports it needs (same syntax as [`TypeExpr::imports`]).
    pub imports: Vec<String>,
    /// `true` when the expression can fail: in Rust it evaluates to a
    /// `Result<_, E>` (the transport applies `?`/`map_err`); in Python it
    /// may raise; in Go it is a `(value, error)` call.
    pub fallible: bool,
}

impl Snippet {
    pub fn new(code: impl Into<Code>) -> Self {
        Self {
            code: code.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn fallible(mut self) -> Self {
        self.fallible = true;
        self
    }

    #[must_use]
    pub fn import(mut self, import: impl Into<String>) -> Self {
        self.imports.push(import.into());
        self
    }
}

/// How one multipart part is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    /// A file: the snippet evaluates to the language's file/upload value
    /// (Rust: `model_runtime::FileUpload`), carrying bytes and optionally a file
    /// name and a content type.
    File,
    /// A text part: the snippet evaluates to a string.
    Text,
    /// A JSON part: the snippet evaluates to JSON bytes; send it with
    /// content type `application/json` unless the part declares another.
    Json,
}

/// How one multipart part (or form-urlencoded field) is encoded.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PartSnippet {
    pub kind: PartKind,
    /// Evaluates to the part's value (see [`PartKind`]). For an array part
    /// ([`TypeRef::Array`]) it encodes **one item**: the transport loops
    /// and sends one part per item.
    pub value: Snippet,
    /// The declared `encoding.<part>.contentType`, if any.
    pub content_type: Option<String>,
}

/// The only thing a transport knows about the model backend.
///
/// Every method returns target-language code as a [`Snippet`]: an
/// expression plus the imports it needs. Inputs named `value`, `bytes`,
/// `text` and `form` are **expressions** (variable names, field accesses)
/// supplied by the transport. Types are IR [`TypeRef`]s; for a body or
/// response with `nullable: true`, pass [`TypeRef::nullable`] of its type.
///
/// Byte and text representations are deliberately neutral (bytes are the
/// language's byte string type, text its string type), so every HTTP
/// library can send them. **Example (Python):** `pydantic2` returns
/// `TypeAdapter(T).dump_json(value, by_alias=True, exclude_unset=True)` for
/// [`encode_json`](CodecContract::encode_json) and
/// `TypeAdapter(T).validate_json(bytes)` for
/// [`decode_json`](CodecContract::decode_json). `httpx2` sends the bytes
/// with `content=…` and decodes `response.content`; `aiohttp` sends them
/// with `data=…` and decodes `await response.read()`. Neither transport
/// knows it is pydantic, so `aiohttp` needs no change to `pydantic2`, and a
/// `msgspec` backend needs no change to either transport.
///
/// **Rust (`serde`):** see `geirs_lang_rust::serde_backend::SerdeCodec`,
/// whose unit tests show every snippet.
///
/// Rules for implementors:
/// - snippets must not depend on the transport (no HTTP types);
/// - `decode_*` snippets evaluate to a value of exactly the type
///   [`EmitCtx::type_expr`] gives for `ty`;
/// - when `validation = "off"` (the default), [`validate`](CodecContract::validate)
///   returns `None`.
pub trait CodecContract: Send + Sync {
    /// The media type `encode_json` produces (`application/json`).
    fn json_media_type(&self) -> &'static str {
        "application/json"
    }
    /// `value` (of type `ty`) → JSON bytes. Read-only fields are never
    /// written (`docs/ir.md` §4).
    fn encode_json(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet;
    /// JSON bytes `bytes` → a value of type `ty`. Fallible.
    fn decode_json(&self, cx: &EmitCtx, ty: &TypeRef, bytes: &str) -> Snippet;
    /// A parameter value or a form text field → its string form (enum →
    /// wire value, number → decimal, bool → `true`/`false`, date-time →
    /// RFC 3339). Only for scalars and enums; arrays and objects are
    /// serialized by the transport per the parameter's `style`/`explode`,
    /// calling this for each scalar.
    fn encode_text(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Snippet;
    /// A string (a response header) → a value of type `ty` (scalars and
    /// enums only). Fallible.
    fn decode_text(&self, cx: &EmitCtx, ty: &TypeRef, text: &str) -> Snippet;
    /// The value of `part` read from `form`, an expression of the form model
    /// `form_type` (the `schema` of a multipart/form body; a form-only
    /// struct). Evaluates to the field's value as declared in the model
    /// (presence wrapping included, e.g. an `Option` in Rust).
    fn form_field(&self, cx: &EmitCtx, form_type: &TypeId, part: &FormPart, form: &str) -> Snippet;
    /// How to send `value`, a present, non-null value of the part's type
    /// (one item for an array part).
    fn form_part(&self, cx: &EmitCtx, part: &FormPart, value: &str) -> PartSnippet;
    /// A check of `value` against the constraints of `ty`, when the target
    /// has `validation = "on"`; `None` when validation is off or `ty` has
    /// nothing to check. Fallible; the transport runs it before sending.
    fn validate(&self, cx: &EmitCtx, ty: &TypeRef, value: &str) -> Option<Snippet>;
}
