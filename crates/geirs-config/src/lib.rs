//! `geirs.toml`: the configuration file.
//!
//! This crate parses the whole file shape (every key is in `docs/config.md`).
//! The normalizer applies the target-neutral parts (`[filter]`, top-level
//! `[names]`); `[[targets]]` are parsed and validated for shape here and
//! interpreted by the plugin layer.
//!
//! Every table uses `deny_unknown_fields`, except `[targets.options]`, which
//! is opaque here and validated against the plugin's options schema later.
//! Relative paths are resolved against the directory of the config file by
//! [`Config::load`].

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The root of `geirs.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The spec, in JSON or YAML. The path is relative to `geirs.toml`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<PathBuf>,
    /// Which operations and types to keep. Applies to every target.
    #[serde(default)]
    pub filter: Filter,
    /// How the spec is read. Applies to every target.
    #[serde(default, skip_serializing_if = "Normalize::is_default")]
    pub normalize: Normalize,
    /// Renames for every target. The keys are `type:<TypeId>`,
    /// `operation:<operationId>`, `field:<TypeId>.<wire_name>` (or
    /// `field:<TypeId>.<index>` for a tuple position),
    /// `variant:<TypeId>.<tag or enum value>` and
    /// `param:<operationId>.<wire_name>`. The value is the new name. geirs
    /// splits it into words like any name in the spec.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub names: IndexMap<String, String>,
    /// One entry per generated client.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<Target>,
}

/// How geirs reads the spec, for every target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Normalize {
    /// Read an integer with `minimum >= 0` as unsigned. utoipa marks Rust
    /// unsigned types this way. With `false`, only the formats `uint8` to
    /// `uint64` make an integer unsigned. Default: `true`.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub unsigned_from_minimum: bool,
}

impl Default for Normalize {
    fn default() -> Self {
        Self {
            unsigned_from_minimum: true,
        }
    }
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_true(b: &bool) -> bool {
    *b
}

impl Normalize {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Which operations and types every target keeps. An empty list doesn't
/// filter anything. Warnings and infos about what the filter drops are not
/// reported; `geirs lint` without a config reports the whole spec.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    /// Keep only operations with at least one of these tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_tags: Vec<String>,
    /// Drop operations with any of these tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_tags: Vec<String>,
    /// Keep only these operations (by `operationId`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_operations: Vec<String>,
    /// Drop these operations (by `operationId`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_operations: Vec<String>,
    /// Keep only operations whose path template matches one of these globs.
    /// `*` matches within one segment. `**` matches across segments
    /// (`/documents/**`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_paths: Vec<String>,
    /// What to do with component schemas that no operation reaches.
    #[serde(default)]
    pub standalone: Standalone,
    /// Types, by ID, to keep even when nothing reaches them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep_types: Vec<String>,
    /// What to do with operations marked `deprecated: true`. `"drop"` leaves
    /// them out of every client, so calls to them fail to type-check.
    /// `"keep"` generates them, marked deprecated. An operation named in
    /// `include_operations` is always kept. Default: `"drop"`.
    #[serde(default, skip_serializing_if = "DeprecatedOperations::is_default")]
    pub deprecated_operations: DeprecatedOperations,
}

/// `deprecated_operations = "drop" | "keep"`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DeprecatedOperations {
    /// Leave deprecated operations out.
    #[default]
    Drop,
    /// Generate them.
    Keep,
}

impl DeprecatedOperations {
    pub fn is_default(&self) -> bool {
        *self == Self::Drop
    }
}

/// `standalone = "keep" | "drop" | ["Name", …]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Standalone {
    Mode(StandaloneMode),
    /// Keep only these standalone schemas and the types they reference.
    Names(Vec<String>),
}

impl Default for Standalone {
    fn default() -> Self {
        Self::Mode(StandaloneMode::Keep)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StandaloneMode {
    /// Keep every standalone schema. This is the default.
    Keep,
    /// Drop every standalone schema.
    Drop,
}

/// One `[[targets]]` entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// The language plugin ID: `go`, `java`, `kotlin`, `python`, `rust`,
    /// `swift` or `typescript`. `geirs plugins` lists them.
    pub language: String,
    /// The model backend ID for that language: `encoding-json-v2`, `jackson`,
    /// `kotlinx-serialization`, `pydantic2`, `dataclasses`, `serde`,
    /// `codable`, `plain`, `zod` or `valibot`.
    pub models: String,
    /// The transport backend ID for that language: `nethttp`, `httpclient`,
    /// `okhttp`, `httpx2`, `aiohttp`, `reqwest`, `urlsession` or `fetch`.
    /// Default: the language's default transport. Set `"none"` to generate
    /// models only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub transport: String,
    /// The output directory, relative to `geirs.toml`. No two targets share
    /// one or nest one inside another; two targets may have the same language.
    pub out: PathBuf,
    /// The template override directory, relative to `geirs.toml`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub templates: Option<PathBuf>,
    /// Plugin options for the language, the model backend and the transport.
    /// geirs checks them against each plugin's options schema.
    #[serde(default = "empty_table")]
    #[schemars(with = "serde_json::Map<String, serde_json::Value>")]
    pub options: toml::Value,
    /// Type overrides. The key is `"<type>:<format>"`, `"<TypeId>"` or a JSON
    /// pointer. The value is the type to use instead.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub types: IndexMap<String, TypeOverride>,
    /// Renames for this target only. The keys are the same as in top-level
    /// `[names]`. They apply after the top-level renames.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub names: IndexMap<String, String>,
    /// Extensions to run for this target. The key is the extension ID
    /// (`tanstack-query`, `pinia-colada`; `geirs plugins` lists them) and the
    /// value is its options, so `[targets.extensions.tanstack-query]` enables
    /// it, with an empty table for the defaults. Extensions run in ID order.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[schemars(
        with = "std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>"
    )]
    pub extensions: std::collections::BTreeMap<String, toml::Table>,
    /// What to do with streaming responses (`text/event-stream`, JSON lines)
    /// when the transport can't stream them. `"warn"` skips those operations
    /// and logs `W-STREAM-UNSUPPORTED` for each. `"skip"` skips them without
    /// a warning. `"error"` fails with `E-CAPABILITY-MISSING`. An operation
    /// that offers JSON next to a stream keeps its JSON method in every mode.
    /// Default: `"warn"`.
    #[serde(default, skip_serializing_if = "StreamingMode::is_default")]
    pub streaming: StreamingMode,
}

/// See [`Target::streaming`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StreamingMode {
    /// Skip operations the transport can't stream and warn about each.
    #[default]
    Warn,
    /// Skip them without a warning.
    Skip,
    /// Fail with `E-CAPABILITY-MISSING`.
    Error,
}

impl StreamingMode {
    fn is_default(&self) -> bool {
        *self == Self::Warn
    }
}

impl Target {
    /// `transport = "none"`: models only.
    pub fn models_only(&self) -> bool {
        self.transport == "none"
    }
}

fn empty_table() -> toml::Value {
    toml::Value::Table(toml::Table::new())
}

/// A type override: the target-language type expression and what it needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TypeOverride {
    /// The type expression in the target language (`pendulum.DateTime`).
    #[serde(rename = "type")]
    pub ty: String,
    /// The import or imports the expression needs.
    #[serde(default, skip_serializing_if = "Imports::is_empty")]
    pub import: Imports,
}

/// One import or a list of imports.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Imports {
    #[default]
    #[serde(skip)]
    None,
    One(String),
    Many(Vec<String>),
}

impl Imports {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::None => true,
            Self::One(_) => false,
            Self::Many(v) => v.is_empty(),
        }
    }

    pub fn to_vec(&self) -> Vec<String> {
        match self {
            Self::None => Vec::new(),
            Self::One(s) => vec![s.clone()],
            Self::Many(v) => v.clone(),
        }
    }
}

/// Errors loading a config file. A cause is in `source()`, never in the message.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read `{path}`")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid config `{path}`")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("invalid config `{path}`: {message}")]
    Invalid { path: PathBuf, message: String },
}

impl Config {
    /// Parses TOML text (paths are left as written).
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Reads, parses and validates a config file, then resolves relative
    /// paths against its directory.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_owned(),
            source,
        })?;
        let mut config = Self::parse(&text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        config.validate().map_err(|message| ConfigError::Invalid {
            path: path.to_owned(),
            message,
        })?;
        let base = path.parent().unwrap_or_else(|| Path::new(""));
        let written: Vec<PathBuf> = config.targets.iter().map(|t| t.out.clone()).collect();
        config.resolve_paths(base);
        config
            .check_outs(&written)
            .map_err(|message| ConfigError::Invalid {
                path: path.to_owned(),
                message,
            })?;
        Ok(config)
    }

    /// Checks what serde cannot: name keys, non-empty plugin ids, options
    /// being a table.
    pub fn validate(&self) -> Result<(), String> {
        for key in self.names.keys() {
            NameKey::parse(key)?;
        }
        for (i, t) in self.targets.iter().enumerate() {
            // An absent `transport` is empty and means the language's default.
            for (field, value) in [
                ("language", &t.language),
                ("models", &t.models),
                ("transport", &t.transport),
            ] {
                if value.trim().is_empty() && !(field == "transport" && value.is_empty()) {
                    return Err(format!("targets[{i}].{field} must not be empty"));
                }
            }
            if !t.options.is_table() {
                return Err(format!("targets[{i}].options must be a table"));
            }
            for key in t.names.keys() {
                NameKey::parse(key).map_err(|e| format!("targets[{i}].names: {e}"))?;
            }
        }
        Ok(())
    }

    /// Rejects targets whose `out` directories are equal or nested. Runs on
    /// resolved paths, so `gen` and its absolute spelling collide.
    fn check_outs(&self, written: &[PathBuf]) -> Result<(), String> {
        let outs: Vec<PathBuf> = self.targets.iter().map(|t| comparable(&t.out)).collect();
        for i in 1..outs.len() {
            for j in 0..i {
                let (a, b) = (written[j].display(), written[i].display());
                if outs[i] == outs[j] {
                    return Err(format!(
                        "targets[{i}].out `{b}` is the output of targets[{j}]: each target needs its own directory"
                    ));
                }
                if outs[i].starts_with(&outs[j]) {
                    return Err(format!(
                        "targets[{i}].out `{b}` is inside targets[{j}].out `{a}`: output directories must not nest"
                    ));
                }
                if outs[j].starts_with(&outs[i]) {
                    return Err(format!(
                        "targets[{j}].out `{a}` is inside targets[{i}].out `{b}`: output directories must not nest"
                    ));
                }
            }
        }
        Ok(())
    }

    /// Makes `input`, `targets.out` and `targets.templates` absolute against
    /// `base` when they are relative.
    pub fn resolve_paths(&mut self, base: &Path) {
        let fix = |p: &mut PathBuf| {
            if p.is_relative() {
                *p = base.join(&*p);
            }
        };
        if let Some(i) = &mut self.input {
            fix(i);
        }
        for t in &mut self.targets {
            fix(&mut t.out);
            if let Some(tp) = &mut t.templates {
                fix(tp);
            }
        }
    }
}

/// `p` without `.` and with `dir/..` folded, so `./a/b/../c/` equals `a/c`.
/// Symlinks are not followed: the directories need not exist yet.
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
                if matches!(
                    out.components().next_back(),
                    Some(std::path::Component::Normal(_))
                ) =>
            {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// `p` made comparable: absolute (a config path without a directory leaves
/// `out` relative), lexically normalized, with the longest existing
/// ancestor canonicalized so symlinks and case-insensitive spellings agree.
fn comparable(p: &Path) -> PathBuf {
    let p = match std::env::current_dir() {
        Ok(cwd) if p.is_relative() => lexical(&cwd.join(p)),
        _ => lexical(p),
    };
    let mut tail = Vec::new();
    let mut head = p.as_path();
    loop {
        if let Ok(real) = std::fs::canonicalize(head) {
            return tail.iter().rev().fold(real, |acc, c| acc.join(c));
        }
        match (head.parent(), head.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name);
                head = parent;
            }
            _ => return p,
        }
    }
}

/// A parsed `[names]` key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameKey {
    Type(String),
    Operation(String),
    Field {
        type_id: String,
        wire_name: String,
    },
    Variant {
        type_id: String,
        value: String,
    },
    Param {
        operation: String,
        wire_name: String,
    },
}

impl NameKey {
    pub fn parse(key: &str) -> Result<Self, String> {
        let (kind, rest) = key
            .split_once(':')
            .ok_or_else(|| format!("name key `{key}` must look like `<kind>:<target>`"))?;
        let pair = |rest: &str| {
            rest.split_once('.')
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
                .filter(|(a, b)| !a.is_empty() && !b.is_empty())
                .ok_or_else(|| format!("name key `{key}` must look like `{kind}:<owner>.<member>`"))
        };
        if rest.is_empty() {
            return Err(format!("name key `{key}` has an empty target"));
        }
        Ok(match kind {
            "type" => Self::Type(rest.to_owned()),
            "operation" => Self::Operation(rest.to_owned()),
            "field" => {
                let (type_id, wire_name) = pair(rest)?;
                Self::Field { type_id, wire_name }
            }
            "variant" => {
                let (type_id, value) = pair(rest)?;
                Self::Variant { type_id, value }
            }
            "param" => {
                let (operation, wire_name) = pair(rest)?;
                Self::Param {
                    operation,
                    wire_name,
                }
            }
            other => {
                return Err(format!(
                    "name key `{key}`: unknown kind `{other}` (expected type, operation, field, variant, param)"
                ));
            }
        })
    }
}

/// The JSON Schema of `geirs.toml` (what `geirs config schema` prints).
pub fn config_json_schema() -> schemars::Schema {
    schemars::schema_for!(Config)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
input = "../acme/src/backend/openapi.json"

[filter]
include_tags = ["public"]
exclude_operations = ["delete_everything"]
include_paths = ["/documents/**"]
standalone = ["PubMessage", "ServerEvent"]
keep_types = ["Block"]

[names]
"type:BlockObject" = "Block"

[[targets]]
language  = "python"
models    = "pydantic2"
transport = "httpx2"
out       = "clients/python"
templates = "overrides/python"

[targets.options]
package = "acme_client"
sync    = true

[targets.types]
"string:date-time" = { type = "pendulum.DateTime", import = "pendulum" }

[targets.names]
"operation:list_documents_handler" = "list_documents"

[[targets]]
language  = "rust"
models    = "serde"
transport = "none"
out       = "clients/rust"
"#;

    #[test]
    fn errors_leave_their_cause_to_source() {
        let io = ConfigError::Io {
            path: "geirs.toml".into(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "gone"),
        };
        let parse = ConfigError::Parse {
            path: "geirs.toml".into(),
            source: Box::new(Config::parse("input = 1").unwrap_err()),
        };
        for (error, message) in [
            (io, "cannot read `geirs.toml`"),
            (parse, "invalid config `geirs.toml`"),
        ] {
            assert_eq!(error.to_string(), message);
            assert!(std::error::Error::source(&error).is_some());
        }
    }

    #[test]
    fn parses_the_plan_example() {
        let c = Config::parse(FULL).unwrap();
        c.validate().unwrap();
        assert_eq!(
            c.filter.standalone,
            Standalone::Names(vec!["PubMessage".into(), "ServerEvent".into()])
        );
        assert_eq!(c.targets.len(), 2);
        assert!(c.targets[1].models_only());
        assert_eq!(c.targets[1].options, empty_table());
        assert_eq!(
            c.targets[0].types["string:date-time"].import.to_vec(),
            ["pendulum"]
        );
    }

    #[test]
    fn deprecated_operations_default_to_drop() {
        assert_eq!(
            Config::default().filter.deprecated_operations,
            DeprecatedOperations::Drop
        );
        let c = Config::parse("[filter]\ndeprecated_operations = \"keep\"").unwrap();
        assert_eq!(c.filter.deprecated_operations, DeprecatedOperations::Keep);
        assert!(Config::parse("[filter]\ndeprecated_operations = \"maybe\"").is_err());
    }

    #[test]
    fn standalone_modes() {
        let c = Config::parse("[filter]\nstandalone = \"drop\"").unwrap();
        assert_eq!(c.filter.standalone, Standalone::Mode(StandaloneMode::Drop));
        assert!(Config::parse("[filter]\nstandalone = \"maybe\"").is_err());
    }

    #[test]
    fn denies_unknown_fields_except_options() {
        assert!(Config::parse("bogus = 1").is_err());
        assert!(Config::parse("[filter]\nbogus = 1").is_err());
        let t = "[[targets]]\nlanguage='a'\nmodels='b'\ntransport='c'\nout='d'\n";
        assert!(Config::parse(&format!("{t}bogus = 1")).is_err());
        assert!(
            Config::parse(&format!(
                "{t}[targets.options]\nanything = {{ nested = 1 }}"
            ))
            .is_ok()
        );
    }

    #[test]
    fn validates_name_keys() {
        assert!(NameKey::parse("type:Foo").is_ok());
        assert_eq!(
            NameKey::parse("field:Foo.bar_baz").unwrap(),
            NameKey::Field {
                type_id: "Foo".into(),
                wire_name: "bar_baz".into()
            }
        );
        assert!(NameKey::parse("Foo").is_err());
        assert!(NameKey::parse("field:Foo").is_err());
        assert!(NameKey::parse("thing:Foo").is_err());
        let c = Config::parse("[names]\n\"bad\" = \"x\"").unwrap();
        assert!(c.validate().is_err());
    }

    fn load_outs(tag: &str, outs: [&str; 2]) -> (PathBuf, Result<Config, ConfigError>) {
        let dir = std::env::temp_dir().join(format!("geirs-outs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let text: String = outs
            .iter()
            .map(|o| {
                let o = o.replace("<dir>", &dir.display().to_string());
                format!("[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\nout = \"{o}\"\n")
            })
            .collect();
        let path = dir.join("geirs.toml");
        std::fs::write(&path, text).unwrap();
        let loaded = Config::load(&path);
        (dir, loaded)
    }

    fn invalid(r: Result<Config, ConfigError>) -> String {
        match r {
            Err(ConfigError::Invalid { message, .. }) => message,
            other => panic!("expected an invalid config, got {other:?}"),
        }
    }

    #[test]
    fn rejects_targets_sharing_an_out() {
        for (tag, outs) in [
            ("ok1", ["gen/a", "gen/b"]),
            ("ok2", ["../gen", "../../gen"]),
            ("ok3", ["gen", "gen2"]),
        ] {
            let (dir, r) = load_outs(tag, outs);
            assert!(r.is_ok(), "{outs:?}");
            std::fs::remove_dir_all(dir).unwrap();
        }
        for (tag, outs) in [
            ("same", ["gen/a", "gen/a"]),
            ("dot", ["gen/a", "./gen/a/"]),
            ("dotdot", ["gen/a", "gen/b/../a"]),
            ("abs", ["gen", "<dir>/gen"]),
        ] {
            let (dir, r) = load_outs(tag, outs);
            let err = invalid(r);
            assert!(err.contains("targets[1].out"), "{outs:?}: {err}");
            assert!(err.contains("output of targets[0]"), "{outs:?}: {err}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn rejects_nested_outs() {
        let (dir, r) = load_outs("nest-in", ["gen", "gen/ts"]);
        let err = invalid(r);
        assert!(
            err.contains("targets[1].out `gen/ts` is inside targets[0].out `gen`"),
            "{err}"
        );
        std::fs::remove_dir_all(dir).unwrap();

        let (dir, r) = load_outs("nest-out", ["gen/ts", "gen"]);
        let err = invalid(r);
        assert!(
            err.contains("targets[0].out `gen/ts` is inside targets[1].out `gen`"),
            "{err}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_outs_that_meet_through_a_symlink() {
        let dir = std::env::temp_dir().join(format!("geirs-outs-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        let path = dir.join("geirs.toml");
        std::fs::write(
            &path,
            "[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\nout = \"real/a\"\n\
             [[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\nout = \"link/a\"\n",
        )
        .unwrap();
        let err = invalid(Config::load(&path));
        assert!(err.contains("output of targets[0]"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn resolves_relative_paths() {
        let dir = std::env::temp_dir().join(format!("geirs-config-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("geirs.toml");
        std::fs::write(&path, FULL).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(
            c.input.unwrap(),
            dir.join("../acme/src/backend/openapi.json")
        );
        assert_eq!(c.targets[0].out, dir.join("clients/python"));
        assert_eq!(
            c.targets[0].templates.as_ref().unwrap(),
            &dir.join("overrides/python")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn schema_generates() {
        let s = serde_json::to_value(config_json_schema()).unwrap();
        assert!(s["properties"]["filter"].is_object());
    }
}
