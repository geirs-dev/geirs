//! The Rust language plugin (`language = "rust"`) and its `serde` model
//! backend (`models = "serde"`).
//!
//! This crate is the **reference implementation** that
//! `docs/writing-a-plugin.md` walks through. Layout:
//!
//! | Module | Role |
//! |---|---|
//! | [`attrs`] | `#[deprecated]` / `#[allow(deprecated)]` rules shared by models and client methods |
//! | [`naming`] | [`RustNaming`]: case, keywords, digit prefixes |
//! | [`types`] | [`RustTypes`]: `TypeRef` → Rust type |
//! | [`options`] | [`RustOptions`]: `[targets.options]` of the language |
//! | [`serde_backend`] | [`SerdeBackend`] and [`SerdeCodec`]: models and the codec contract |
//! | [`transports::reqwest`] | [`ReqwestBackend`]: the async `reqwest` client (`src/client.rs`) |
//! | [`roundtrip`], [`conformance`] | generators of the test runners (round-trip cases, conformance scenarios) |
//! | [`project`] | `Cargo.toml` and `src/lib.rs` |
//! | `templates/` | the embedded minijinja templates |
//!
//! Generated crate layout: `Cargo.toml`, `src/lib.rs`, `src/models.rs`
//! (the index) with `src/models/<stem>.rs` per unit of the split plan (ADR
//! 0022), `src/model_runtime.rs` (inlined helpers; only the ones the models use)
//! and, with `transport = "reqwest"`, `src/client.rs`.

#![forbid(unsafe_code)]

pub mod attrs;
#[cfg(feature = "test-support")]
pub mod conformance;
pub mod deps;
pub mod docs;
pub mod layout;
pub mod naming;
pub mod options;
pub mod project;
#[cfg(feature = "test-support")]
pub mod roundtrip;
pub mod serde_backend;
pub mod size;
pub mod transports;
pub mod types;

use geirs_plugin::{
    CommentStyle, EmitCtx, Formatter, LanguagePlugin, ModelBackend, Naming, Output, Result,
    Template, TransportBackend, TypeMapper, format_with,
};

pub use naming::RustNaming;
pub use options::RustOptions;
pub use serde_backend::{SerdeBackend, SerdeCodec};
pub use transports::reqwest::ReqwestBackend;
pub use types::RustTypes;

/// The Rust language plugin.
#[derive(Debug, Clone, Copy, Default)]
pub struct RustLanguage;

/// The registered instance.
pub static RUST: RustLanguage = RustLanguage;

static MODEL_BACKENDS: &[&dyn ModelBackend] = &[&SerdeBackend];
static TRANSPORT_BACKENDS: &[&dyn TransportBackend] = &[&ReqwestBackend];

static TEMPLATES: &[Template] = &[
    Template {
        name: "rust/Cargo.toml.jinja",
        source: include_str!("../templates/rust/Cargo.toml.jinja"),
    },
    Template {
        name: "rust/lib.rs.jinja",
        source: include_str!("../templates/rust/lib.rs.jinja"),
    },
];

impl LanguagePlugin for RustLanguage {
    fn id(&self) -> &'static str {
        "rust"
    }

    fn description(&self) -> &'static str {
        "Rust 2021 or 2024 crate (Cargo.toml, src/lib.rs), formatted with rustfmt"
    }

    fn naming(&self) -> &dyn Naming {
        &RustNaming
    }

    fn type_mapper(&self) -> &dyn TypeMapper {
        &RustTypes
    }

    fn model_backends(&self) -> &[&'static dyn ModelBackend] {
        MODEL_BACKENDS
    }

    fn transport_backends(&self) -> &[&'static dyn TransportBackend] {
        TRANSPORT_BACKENDS
    }

    fn options_schema(&self) -> schemars::Schema {
        schemars::schema_for!(RustOptions)
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn comment_style(&self, path: &str) -> Option<CommentStyle> {
        if path.ends_with(".rs") {
            Some(CommentStyle::Line("//"))
        } else if path.ends_with(".toml") {
            Some(CommentStyle::Line("#"))
        } else {
            None
        }
    }

    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        project::emit(cx, out)
    }

    fn format(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let options: RustOptions = cx.options()?;
        let edition = options.edition.as_str();
        let rustfmt = Formatter {
            program: "rustfmt",
            in_place: &["--edition", edition, "--quiet"],
            stdin: &["--edition", edition, "--emit", "stdout", "--quiet"],
            keep_paths: true,
        };
        format_with(cx, out, &rustfmt, |p| p.ends_with(".rs"));
        Ok(())
    }
}
