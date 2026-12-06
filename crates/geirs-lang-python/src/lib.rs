//! The Python language plugin (`language = "python"`) and its model
//! backends: `pydantic2` (`models = "pydantic2"`) and `dataclasses`
//! (`models = "dataclasses"`, standard library only).
//!
//! | Module | Role |
//! |---|---|
//! | [`naming`] | [`PythonNaming`]: case, reserved words, digit prefixes |
//! | [`types`] | [`PythonTypes`]: `TypeRef` → Python type |
//! | [`options`] | [`PythonOptions`]: `[targets.options]` of the language |
//! | [`pydantic2`] | [`Pydantic2Backend`] and [`PydanticCodec`]: models and the codec contract |
//! | [`dataclasses`] | [`DataclassesBackend`] and [`DataclassesCodec`]: dataclasses with generated JSON codecs |
//! | [`project`] | `pyproject.toml`, `__init__.py`, `py.typed` |
//! | [`roundtrip`] | the Python round-trip runner generator (tests) |
//! | `templates/` | the embedded minijinja templates |
//!
//! Generated package layout: `pyproject.toml` (hatchling),
//! `src/<package>/__init__.py`, `py.typed`, `models/` (one module per unit of
//! the split plan and a lazy `__init__.py` index) and `_model_runtime.py` (inlined helpers, only the parts used).
//! Formatted with `ruff format` after `ruff check --fix` (import order).

#![forbid(unsafe_code)]

#[cfg(feature = "test-support")]
pub mod conformance;
pub mod dataclasses;
pub mod docs;
pub mod imports;
mod model_plan;
pub mod naming;
pub mod options;
pub mod project;
pub mod pydantic2;
#[cfg(feature = "test-support")]
pub mod roundtrip;
mod shapes;
pub mod transports;
pub mod types;
mod units;

use geirs_plugin::{
    CommentStyle, EmitCtx, Formatter, LanguagePlugin, ModelBackend, Naming, Output, Result,
    Template, TransportBackend, TypeMapper, format_with,
};

pub use dataclasses::{DataclassesBackend, DataclassesCodec};
pub use naming::PythonNaming;
pub use options::PythonOptions;
pub use pydantic2::{Pydantic2Backend, PydanticCodec};
pub use types::PythonTypes;

/// The Python language plugin.
#[derive(Debug, Clone, Copy, Default)]
pub struct PythonLanguage;

/// The registered instance.
pub static PYTHON: PythonLanguage = PythonLanguage;

static MODEL_BACKENDS: &[&dyn ModelBackend] = &[&Pydantic2Backend, &DataclassesBackend];
static TRANSPORT_BACKENDS: &[&dyn TransportBackend] = &[
    &transports::httpx2::Httpx2Backend,
    &transports::aiohttp::AiohttpBackend,
];

static TEMPLATES: &[Template] = &[
    Template {
        name: "python/pyproject.toml.jinja",
        source: include_str!("../templates/python/pyproject.toml.jinja"),
    },
    Template {
        name: "python/__init__.py.jinja",
        source: include_str!("../templates/python/__init__.py.jinja"),
    },
    Template {
        name: "python/stream.py.jinja",
        source: include_str!("../templates/python/stream.py.jinja"),
    },
];

impl LanguagePlugin for PythonLanguage {
    fn id(&self) -> &'static str {
        "python"
    }

    fn description(&self) -> &'static str {
        "Python 3.11+ package with a hatchling pyproject.toml, src layout and py.typed, formatted with ruff"
    }

    fn naming(&self) -> &dyn Naming {
        &PythonNaming
    }

    fn type_mapper(&self) -> &dyn TypeMapper {
        &PythonTypes
    }

    fn model_backends(&self) -> &[&'static dyn ModelBackend] {
        MODEL_BACKENDS
    }

    fn transport_backends(&self) -> &[&'static dyn TransportBackend] {
        TRANSPORT_BACKENDS
    }

    fn options_schema(&self) -> schemars::Schema {
        let mut schema = schemars::schema_for!(PythonOptions);
        // `package` has no sensible default: it is required.
        if let Some(root) = schema.as_object_mut() {
            root.insert("required".to_owned(), serde_json::json!(["package"]));
            if let Some(package) = root
                .get_mut("properties")
                .and_then(|p| p.get_mut("package"))
                .and_then(|p| p.as_object_mut())
            {
                package.remove("default");
            }
        }
        schema
    }

    fn templates(&self) -> &'static [Template] {
        TEMPLATES
    }

    fn comment_style(&self, path: &str) -> Option<CommentStyle> {
        if path.ends_with(".py") || path.ends_with(".toml") {
            Some(CommentStyle::Line("#"))
        } else {
            None
        }
    }

    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        project::emit(cx, out)
    }

    fn format(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let options = PythonOptions::resolve(cx)?;
        let target = options.python.ruff_target();
        let is_py = |p: &str| p.ends_with(".py");
        // Import order and unused imports first, then the formatter, so the
        // result is stable under `ruff format --check`. `--isolated`: the
        // output must not depend on a configuration found on the way.
        let first_party = format!(
            "lint.isort.known-first-party=[{}]",
            serde_json::to_string(&options.package).unwrap_or_default()
        );
        let check = [
            "check",
            "--isolated",
            "--config",
            &first_party,
            "--fix",
            "--exit-zero",
            "--quiet",
            "--select",
            "I,F401",
            "--target-version",
            target,
        ];
        let format = [
            "format",
            "--isolated",
            "--quiet",
            "--target-version",
            target,
        ];
        let stdin = ["--stdin-filename", "generated.py", "-"];
        let check_stdin: Vec<&str> = check.iter().chain(&stdin).copied().collect();
        let format_stdin: Vec<&str> = format.iter().chain(&stdin).copied().collect();
        let ruff_check = Formatter {
            program: "ruff",
            in_place: &check,
            stdin: &check_stdin,
            keep_paths: false,
        };
        let ruff_format = Formatter {
            program: "ruff",
            in_place: &format,
            stdin: &format_stdin,
            keep_paths: false,
        };
        format_with(cx, out, &ruff_check, is_py);
        format_with(cx, out, &ruff_format, is_py);
        Ok(())
    }
}
