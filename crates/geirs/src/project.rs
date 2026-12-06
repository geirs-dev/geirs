//! Where the CLI's work comes from: a discovered or given `geirs.toml`, or a
//! spec plus flags (an ad-hoc target), and which targets to run.

use std::fmt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use geirs_config::{Config, Target};
use geirs_core::{Diagnostics, Severity};
use geirs_normalize::Options;
use geirs_openapi::Format;
use geirs_plugin::Registry;

use crate::cli::{AdHocArgs, Input, TargetArgs};
use crate::ui::{self, Ui, UserError, fail};

pub const CONFIG_FILE: &str = "geirs.toml";
/// Discovered like `geirs.toml`, which wins when a directory has both.
pub const HIDDEN_CONFIG_FILE: &str = ".geirs.toml";

/// `path` when given, else the nearest `geirs.toml` (or `.geirs.toml`) from
/// the current directory upwards (as a relative path: `geirs.toml`,
/// `../.geirs.toml`).
pub fn find_config(explicit: Option<&Path>, ui: Ui) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p.to_owned());
    }
    match discover() {
        Some(p) => {
            if p.parent().is_some_and(|d| !d.as_os_str().is_empty()) {
                ui.note(format!("using {}", p.display()));
            }
            Ok(p)
        }
        None => Err(no_config_error().into()),
    }
}

fn discover() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let mut rel = PathBuf::new();
    for dir in cwd.ancestors() {
        for name in [CONFIG_FILE, HIDDEN_CONFIG_FILE] {
            if dir.join(name).is_file() {
                return Some(rel.join(name));
            }
        }
        rel.push("..");
    }
    None
}

fn no_config_error() -> UserError {
    UserError::new(format!(
        "no `{CONFIG_FILE}` or `{HIDDEN_CONFIG_FILE}` in this directory or any parent"
    ))
    .hint(
        "run `geirs init` to create one, pass `-c <path>`, or generate without one: \
         `geirs generate <spec> --language <id> --out <dir>`",
    )
}

/// `lint` / `ir dump`: an explicit spec is used as is (a config applies
/// only with `-c`); without one, the config's `input`.
pub fn resolve_input(input: &Input, ui: Ui) -> Result<(PathBuf, Options)> {
    let config_path = match (&input.spec, &input.config) {
        (_, Some(c)) => Some(c.clone()),
        (Some(_), None) => None,
        (None, None) => Some(find_config(None, ui).map_err(|_| {
            UserError::new("no spec given and no `geirs.toml` found")
                .hint("pass a spec path, or `-c <geirs.toml>` with an `input`")
        })?),
    };
    let config = config_path.as_deref().map(Config::load).transpose()?;
    let spec = match (&input.spec, config.as_ref().and_then(|c| c.input.clone())) {
        (Some(s), _) => s.clone(),
        (None, Some(s)) => s,
        (None, None) => {
            return Err(UserError::new("no spec given")
                .hint("pass a spec path, or set `input` in the config")
                .into());
        }
    };
    let options = config
        .as_ref()
        .map(Options::from_config)
        .unwrap_or_default();
    Ok((spec, options))
}

/// One target to run.
#[derive(Debug)]
pub struct Selected {
    pub index: usize,
    /// `clients/rust (rust/serde/reqwest)`.
    pub label: String,
}

/// Where the targets came from (for "run this next" hints).
#[derive(Debug)]
pub enum Origin {
    /// A config file; `explicit` when given with `-c`.
    Config {
        path: PathBuf,
        explicit: bool,
    },
    AdHoc,
}

/// A config (or an ad-hoc one) with the targets to run, its spec normalized.
#[derive(Debug)]
pub struct Prepared {
    pub config: Config,
    pub ir: geirs_core::Ir,
    /// The loaded spec, to map bundled pointers back to the files written.
    document: Option<geirs_openapi::Document>,
    pub selected: Vec<Selected>,
    pub warned: bool,
    pub origin: Origin,
}

impl Prepared {
    /// Plugin diagnostics point into the bundled spec; name the files the
    /// user wrote instead.
    pub fn locate(&self, diags: Diagnostics) -> Diagnostics {
        match &self.document {
            Some(doc) => doc.locate_diagnostics(diags),
            None => diags,
        }
    }

    /// `geirs generate` with the arguments that select the same targets.
    pub fn generate_command(&self, selectors: &[String]) -> String {
        match &self.origin {
            Origin::AdHoc => "`geirs generate` with the same arguments".to_owned(),
            Origin::Config { path, explicit } => {
                let mut cmd = "geirs generate".to_owned();
                if *explicit {
                    cmd.push_str(&format!(" -c {}", path.display()));
                }
                for s in selectors {
                    cmd.push_str(&format!(" -t {s}"));
                }
                format!("`{cmd}`")
            }
        }
    }
}

/// Loads the config (or builds the ad-hoc target), selects targets,
/// checks their plugins and options, normalizes the spec. `Ok(None)` when
/// something failed and was already reported.
pub fn prepare(args: &TargetArgs, registry: &Registry, ui: Ui) -> Result<Option<Prepared>> {
    let given = match (&args.spec, &args.url) {
        (Some(path), _) => Some(Spec::Path(path.clone())),
        (None, Some(url)) => Some(Spec::Url(url.clone())),
        (None, None) => None,
    };
    if let Some(spec) = &given
        && (args.spec.is_some() || args.adhoc.is_set())
    {
        return prepare_adhoc(spec, &args.adhoc, registry, ui);
    }
    let path = find_config(args.config.as_deref(), ui)?;
    let mut config = Config::load(&path)?;
    for target in &mut config.targets {
        if target.transport.is_empty() {
            target.transport = default_transport(registry, &target.language).to_owned();
        }
    }
    let Some(spec) = given.or_else(|| config.input.clone().map(Spec::Path)) else {
        return Err(
            UserError::new(format!("{}: `input` is not set", path.display()))
                .hint("add `input = \"path/to/openapi.json\"` (relative to the config), or pass `--url`")
                .into(),
        );
    };
    if config.targets.is_empty() {
        return Err(
            UserError::new(format!("{}: no `[[targets]]`", path.display()))
                .hint("`geirs init` writes one; `geirs plugins` lists the ids")
                .into(),
        );
    }
    // `out` as written, for labels and `-t` (the loaded config has it resolved).
    let raw = Config::parse(&std::fs::read_to_string(&path)?)
        .with_context(|| format!("reading {}", path.display()))?;
    let outs: Vec<String> = raw
        .targets
        .iter()
        .map(|t| t.out.display().to_string())
        .collect();
    let indices = select_targets(&config.targets, &outs, &args.target)?;
    let selected = labels(&config.targets, &outs, &indices);
    if !preflight(&config.targets, &selected, registry, ui) {
        return Ok(None);
    }
    if let Spec::Path(file) = &spec
        && !file.exists()
    {
        let written = raw.input.as_deref().unwrap_or(file);
        return Err(UserError::new(format!(
            "spec `{}` not found (`input` in {})",
            written.display(),
            path.display()
        ))
        .hint(format!(
            "put the OpenAPI document there, or point `input` at it (relative to {})",
            path.display()
        ))
        .into());
    }
    let options = Options::from_config(&config);
    let Some((ir, warned, document)) = normalize(&spec, &options, ui) else {
        return Ok(None);
    };
    Ok(Some(Prepared {
        config,
        ir,
        document,
        selected,
        warned,
        origin: Origin::Config {
            path,
            explicit: args.config.is_some(),
        },
    }))
}

fn prepare_adhoc(
    spec: &Spec,
    adhoc: &AdHocArgs,
    registry: &Registry,
    ui: Ui,
) -> Result<Option<Prepared>> {
    let Some(language) = &adhoc.language else {
        fail!(
            "--language is required with a spec ({})",
            language_ids(registry)
        );
    };
    let Some(out) = &adhoc.out else {
        fail!("--out is required with a spec");
    };
    let mut target = adhoc_target(
        registry,
        language,
        adhoc.models.as_deref(),
        adhoc.transport.as_deref(),
        out,
        &adhoc.options,
    )?;
    let config = Config {
        input: match spec {
            Spec::Path(p) => Some(p.clone()),
            Spec::Url(_) => None,
        },
        ..Config::default()
    };
    if let Spec::Path(file) = spec
        && !file.exists()
    {
        fail!("spec `{}` not found", file.display());
    }
    let Some((ir, warned, document)) = normalize(spec, &Options::from_config(&config), ui) else {
        return Ok(None);
    };
    for (key, value) in default_required_options(registry, &target, &ir.info.title) {
        ui.note(format!(
            "using {key} = \"{value}\" (set it with --option {key}=…)"
        ));
        if let toml::Value::Table(t) = &mut target.options {
            t.insert(key, toml::Value::String(value));
        }
    }
    let outs = vec![out.display().to_string()];
    let selected = labels(std::slice::from_ref(&target), &outs, &[0]);
    let targets = vec![target];
    if !preflight(&targets, &selected, registry, ui) {
        return Ok(None);
    }
    Ok(Some(Prepared {
        config: Config { targets, ..config },
        ir,
        document,
        selected,
        warned,
        origin: Origin::AdHoc,
    }))
}

/// A target from flags; `models` and `transport` default to the
/// language's first backend.
pub fn adhoc_target(
    registry: &Registry,
    language: &str,
    models: Option<&str>,
    transport: Option<&str>,
    out: &Path,
    options: &[String],
) -> Result<Target> {
    let Some(lang) = registry.language(language) else {
        fail!("unknown language `{language}` ({})", language_ids(registry));
    };
    let models = match models {
        Some(m) => m.to_owned(),
        None => match lang.model_backends().first() {
            Some(m) => m.id().to_owned(),
            None => fail!("language `{language}` has no model backend"),
        },
    };
    let transport = match transport {
        Some(t) => t.to_owned(),
        None => default_transport(registry, language).to_owned(),
    };
    Ok(Target {
        language: language.to_owned(),
        models,
        transport,
        out: out.to_owned(),
        templates: None,
        options: toml::Value::Table(parse_options(options)?),
        types: Default::default(),
        names: Default::default(),
        extensions: Default::default(),
        streaming: Default::default(),
    })
}

/// The transport a target gets when it names none: the language's first
/// transport, or `none` for a language without one (or an unknown language,
/// which preflight reports).
pub fn default_transport<'a>(registry: &'a Registry, language: &str) -> &'a str {
    registry
        .language(language)
        .and_then(|l| l.transport_backends().first())
        .map_or(geirs_plugin::TRANSPORT_NONE, |t| t.id())
}

/// `key=value` pairs; a value that is not valid TOML is a string.
pub fn parse_options(pairs: &[String]) -> Result<toml::Table> {
    let mut table = toml::Table::new();
    for pair in pairs {
        let Some((key, value)) = pair.split_once('=') else {
            fail!("--option `{pair}` must look like `key=value`");
        };
        let key = key.trim();
        if key.is_empty() {
            fail!("--option `{pair}` has an empty key");
        }
        let value = value.trim();
        let parsed = toml::from_str::<toml::Table>(&format!("v = {value}"))
            .ok()
            .and_then(|mut t| t.remove("v"))
            .unwrap_or_else(|| toml::Value::String(value.to_owned()));
        table.insert(key.to_owned(), parsed);
    }
    Ok(table)
}

/// Required string options the target does not set, with a value derived
/// from the API title (`snake_case` for Python packages, `kebab-case`
/// otherwise).
pub fn default_required_options(
    registry: &Registry,
    target: &Target,
    title: &str,
) -> Vec<(String, String)> {
    let Ok(sel) = geirs_plugin::select(registry, target) else {
        return Vec::new();
    };
    let Ok(schema) = sel.options_schema() else {
        return Vec::new();
    };
    let name = geirs_core::Name::new(if title.trim().is_empty() {
        "api client"
    } else {
        title
    });
    let set = target.options.as_table();
    schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k.as_str())
        .filter(|k| set.is_none_or(|t| !t.contains_key(*k)))
        .filter(|k| schema["properties"][*k]["type"] == "string")
        .map(|k| {
            let value = if target.language == "python" {
                name.snake()
            } else {
                name.kebab()
            };
            (k.to_owned(), value)
        })
        .collect()
}

pub fn language_ids(registry: &Registry) -> String {
    let ids: Vec<_> = registry.languages.iter().map(|l| l.id()).collect();
    format!("available: {}", ids.join(", "))
}

/// Indices (config order, no duplicates) matching the selectors; every
/// target when there are none.
fn select_targets(targets: &[Target], outs: &[String], selectors: &[String]) -> Result<Vec<usize>> {
    if selectors.is_empty() {
        return Ok((0..targets.len()).collect());
    }
    let mut picked = std::collections::BTreeSet::new();
    for s in selectors {
        let found = matching(targets, outs, s);
        if found.is_empty() {
            let list: Vec<String> = (0..targets.len())
                .map(|i| format!("{i}: {}", label(&targets[i], &outs[i])))
                .collect();
            return Err(UserError::new(format!("no target `{s}`"))
                .hint(format!(
                    "use an index, an `out` path, a language or language/models[/transport]; \
                     targets:\n      {}",
                    list.join("\n      ")
                ))
                .into());
        }
        picked.extend(found);
    }
    Ok(picked.into_iter().collect())
}

fn matching(targets: &[Target], outs: &[String], s: &str) -> Vec<usize> {
    if let Ok(i) = s.parse::<usize>()
        && i < targets.len()
    {
        return vec![i];
    }
    let clean = |p: &str| p.trim_start_matches("./").trim_end_matches('/').to_owned();
    let by_out: Vec<usize> = (0..targets.len())
        .filter(|i| clean(&outs[*i]) == clean(s))
        .collect();
    if !by_out.is_empty() {
        return by_out;
    }
    let parts: Vec<&str> = s.split('/').collect();
    (0..targets.len())
        .filter(|i| {
            let t = &targets[*i];
            let ids = [t.language.as_str(), t.models.as_str(), t.transport.as_str()];
            parts.len() <= 3 && parts.iter().zip(ids).all(|(p, id)| *p == id)
        })
        .collect()
}

fn label(t: &Target, out: &str) -> String {
    format!(
        "{} {}",
        ui::paint(ui::BOLD, out),
        ui::paint(
            ui::DIM,
            format!("({}/{}/{})", t.language, t.models, t.transport)
        )
    )
}

fn labels(targets: &[Target], outs: &[String], indices: &[usize]) -> Vec<Selected> {
    indices
        .iter()
        .map(|&i| Selected {
            index: i,
            label: label(&targets[i], &outs[i]),
        })
        .collect()
}

/// Plugin ids and options of every selected target, before the (slower)
/// normalization. Reports every problem; `false` if there was one.
fn preflight(targets: &[Target], selected: &[Selected], registry: &Registry, ui: Ui) -> bool {
    let mut ok = true;
    for s in selected {
        let target = &targets[s.index];
        let problem = match geirs_plugin::select(registry, target) {
            Err(e) => Some((e.to_string(), "`geirs plugins` lists the ids".to_owned())),
            Ok(sel) => match geirs_plugin::select_extensions(registry, target, &sel) {
                Err(e) => Some((
                    e.to_string(),
                    format!("`geirs plugins {}` lists the extensions", target.language),
                )),
                Ok(_) => match sel.options_schema() {
                    Err(e) => Some((e, String::new())),
                    Ok(schema) => geirs_plugin::validate_options(&schema, &target.options)
                        .err()
                        .map(|errors| {
                            (
                                format!("invalid [targets.options]:\n  {}", errors.join("\n  ")),
                                format!("`geirs plugins {}` lists the options", target.language),
                            )
                        }),
                },
            },
        };
        if let Some((message, hint)) = problem {
            ok = false;
            ui.error(format!("{}: {message}", s.label));
            if !hint.is_empty() {
                ui.hint(hint);
            }
        }
    }
    ok
}

/// Where the spec comes from.
#[derive(Debug, Clone)]
pub enum Spec {
    Path(PathBuf),
    Url(String),
}

impl fmt::Display for Spec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(p) => p.display().fmt(f),
            Self::Url(u) => f.write_str(u),
        }
    }
}

/// Specs are rarely above a few MiB; this only stops a runaway download.
const MAX_SPEC_BYTES: u64 = 256 * 1024 * 1024;

fn fetch(url: &str) -> Result<Vec<u8>> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        fail!("--url `{url}` must start with https:// or http://");
    }
    let mut response = ureq::get(url).call().map_err(|e| {
        UserError::new(format!("cannot fetch {url}: {e}"))
            .hint("check the URL, or download the spec and pass its path")
    })?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_SPEC_BYTES)
        .read_to_vec()
        .map_err(|e| UserError::new(format!("cannot read {url}: {e}")))?;
    Ok(bytes)
}

/// `.json` / `.yaml` / `.yml` at the end of the URL's path; otherwise the
/// loader sniffs the content.
fn url_format(url: &str) -> Option<Format> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    if path.ends_with(".json") {
        Some(Format::Json)
    } else if path.ends_with(".yaml") || path.ends_with(".yml") {
        Some(Format::Yaml)
    } else {
        None
    }
}

/// The normalized IR, whether there were warnings and the loaded document;
/// `None` (diagnostics printed) when the spec has errors or cannot be
/// fetched.
pub fn normalize(
    spec: &Spec,
    options: &Options,
    ui: Ui,
) -> Option<(geirs_core::Ir, bool, Option<geirs_openapi::Document>)> {
    let loaded = match spec {
        Spec::Path(path) => geirs_openapi::load_path(path),
        Spec::Url(url) => {
            let bytes = match fetch(url) {
                Ok(bytes) => bytes,
                Err(e) => {
                    ui.error(ui::error_message(&e));
                    if let Some(hint) = ui::error_hint(&e) {
                        ui.hint(hint);
                    }
                    return None;
                }
            };
            geirs_openapi::load_bytes(&bytes, url_format(url))
        }
    };
    let mut diags = loaded.diagnostics;
    let output = loaded.document.as_ref().map(|doc| {
        let out = geirs_normalize::normalize_loaded(doc, std::mem::take(&mut diags), options);
        diags = out.diagnostics.clone();
        out
    });
    ui.diagnostics(&diags, false);
    match output.filter(|_| !diags.has_errors()) {
        Some(output) => Some((
            output.ir,
            diags.count(Severity::Warning) > 0,
            loaded.document,
        )),
        None => {
            ui.error(format!("{spec}: {}", ui::diag_summary(&diags, false)));
            None
        }
    }
}
