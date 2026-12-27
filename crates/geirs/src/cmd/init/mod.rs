//! `geirs init`: write a `geirs.toml` with one target per language.
//!
//! In a terminal outside CI, it asks for everything the flags leave out
//! ([`prompt`]); otherwise it takes the defaults and fails on what has
//! none (the language).

mod prompt;

use std::io::IsTerminal;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use geirs_config::{Config, Target};
use geirs_core::Severity;
use geirs_normalize::{Options, normalize_path};
use geirs_plugin::Registry;
use indexmap::IndexMap;

use crate::cli::{AdHocArgs, GenerateArgs, InitArgs, TargetArgs};
use crate::project;
use crate::ui::{self, Ui, UserError, fail};
use prompt::{Cancelled, Choice, Clack, Prompter};

/// File names `init` offers as the spec.
fn is_spec_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some((stem, ext)) = lower.rsplit_once('.') else {
        return false;
    };
    matches!(ext, "yaml" | "yml" | "json")
        && (stem == "openapi"
            || stem == "swagger"
            || stem.ends_with(".openapi")
            || stem.ends_with("-openapi")
            || stem.ends_with("_openapi"))
}

/// Spec candidates in `root` and its direct subdirectories, relative to
/// `root` (sorted, hidden directories and `target`/`node_modules` skipped).
fn find_specs(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut dirs = vec![PathBuf::new()];
    if let Ok(entries) = std::fs::read_dir(root) {
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| PathBuf::from(e.file_name()))
            .filter(|p| {
                let n = p.to_string_lossy();
                !n.starts_with('.') && n != "target" && n != "node_modules"
            })
            .collect();
        subdirs.sort();
        dirs.extend(subdirs);
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(root.join(&dir)) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| is_spec_name(n))
            .collect();
        names.sort();
        found.extend(names.into_iter().map(|n| dir.join(n)));
    }
    found
}

/// `path` as seen from the process: under `root` unless absolute.
fn at(root: &Path, path: &Path) -> PathBuf {
    if root == Path::new(".") || path.is_absolute() {
        path.to_owned()
    } else {
        root.join(path)
    }
}

/// Whether to ask: a terminal on both ends, outside CI, without `--yes`.
fn interactive(args: &InitArgs) -> bool {
    !args.yes
        && !is_ci::cached()
        && std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal()
        && std::env::var_os("TERM").is_none_or(|t| t != "dumb")
}

pub fn init(args: InitArgs, ui: Ui) -> Result<ExitCode> {
    if !interactive(&args) {
        return run(&args, ui, Path::new("."), None);
    }
    let mut clack = Clack::default();
    match run(&args, ui, Path::new("."), Some(&mut clack)) {
        Err(e) if e.is::<Cancelled>() => {
            clack.cancel("Canceled: nothing written")?;
            Ok(ExitCode::FAILURE)
        }
        Err(e) => {
            // Close the rail before the error is printed.
            let _ = clack.cancel("Stopped");
            Err(e)
        }
        ok => ok,
    }
}

/// What `init` learned from the spec.
#[derive(Debug, Default)]
struct SpecInfo {
    title: String,
    operations: usize,
    types: usize,
    errors: usize,
    /// Tags with their operation count, in first-seen order.
    tags: IndexMap<String, usize>,
}

/// A client name from the spec's path, for a spec with no title (or none
/// yet): the file stem, or for a generic one (`openapi.yaml`) the spec's
/// directory, then the project's.
fn name_from_path(root: &Path, spec: &Path) -> String {
    let stem = spec
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = stem.to_ascii_lowercase();
    let stem = ["openapi", "swagger"]
        .iter()
        .find_map(|g| {
            let rest = lower.strip_suffix(g)?;
            (rest.is_empty() || rest.ends_with(['.', '-', '_']))
                .then(|| stem[..rest.len().saturating_sub(1)].to_owned())
        })
        .unwrap_or(stem);
    if !stem.is_empty() {
        return stem;
    }
    let file = std::path::absolute(at(root, spec)).unwrap_or_else(|_| spec.to_owned());
    file.ancestors()
        .skip(1)
        .filter_map(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .find(|n| !n.is_empty())
        .unwrap_or_default()
}

fn read_spec(root: &Path, spec: &Path) -> SpecInfo {
    let (output, diags) = normalize_path(&at(root, spec), &Options::default());
    let stem = || name_from_path(root, spec);
    let mut info = SpecInfo {
        errors: diags.count(Severity::Error),
        ..SpecInfo::default()
    };
    match output {
        Some(o) => {
            info.title = o.ir.info.title.clone();
            info.operations = o.ir.operations.len();
            info.types = o.ir.types.len();
            for op in &o.ir.operations {
                for t in &op.tags {
                    *info.tags.entry(t.clone()).or_default() += 1;
                }
            }
        }
        None => info.title = stem(),
    }
    if info.title.trim().is_empty() {
        info.title = stem();
    }
    info
}

struct Init<'a, 'p> {
    args: &'a InitArgs,
    ui: Ui,
    /// The directory relative paths (spec, config) are read from.
    root: &'a Path,
    registry: &'a Registry,
    prompt: Option<&'p mut dyn Prompter>,
}

/// The whole command; `prompt` is `None` when nothing may be asked.
fn run(
    args: &InitArgs,
    ui: Ui,
    root: &Path,
    prompt: Option<&mut dyn Prompter>,
) -> Result<ExitCode> {
    let registry = geirs_registry::registry();
    let mut init = Init {
        args,
        ui,
        root,
        registry: &registry,
        prompt,
    };
    init.run()
}

impl Init<'_, '_> {
    fn asking(&self) -> bool {
        self.prompt.is_some()
    }

    /// The prompter; only called after [`Init::asking`].
    fn p(&mut self) -> Result<&mut dyn Prompter> {
        match self.prompt.as_deref_mut() {
            Some(p) => Ok(p),
            None => anyhow::bail!("asked a question without a terminal (a geirs bug)"),
        }
    }

    fn config_path(&self) -> PathBuf {
        at(self.root, &self.args.config)
    }

    fn run(&mut self) -> Result<ExitCode> {
        let config = self.config_path();
        if self.asking() {
            self.p()?.intro("geirs init")?;
        }
        if config.exists() && !self.args.force {
            let question = format!(
                "{} already exists. Overwrite it?",
                self.args.config.display()
            );
            if !self.asking() {
                return Err(UserError::new(format!(
                    "{} already exists",
                    self.args.config.display()
                ))
                .hint("pass --force to overwrite it, or -c <path> to write another file")
                .into());
            }
            if !self.p()?.confirm(&question, false)? {
                return Err(Cancelled.into());
            }
        }

        let spec = self.pick_spec()?;
        let spec_file = at(self.root, &spec);
        let missing = !spec_file.is_file();
        if missing && !self.asking() {
            return Err(UserError::new(format!("spec `{}` not found", spec.display()))
                .hint("check the path; in a terminal, `geirs init` can write a config for a spec that is not there yet")
                .into());
        }
        let info = if missing {
            SpecInfo {
                title: name_from_path(self.root, &spec),
                ..SpecInfo::default()
            }
        } else {
            self.read(&spec)?
        };

        let languages = self.pick_languages()?;
        let several = languages.len() > 1;
        let mut targets: Vec<Target> = Vec::new();
        for language in &languages {
            let outs: Vec<PathBuf> = targets.iter().map(|t| t.out.clone()).collect();
            targets.push(self.target(language, several, &info.title, &outs)?);
        }
        let tags = self.pick_tags(&info)?;

        let spec_in_config = relative_to_config(&spec_file, &config);
        let text = render(&spec_in_config, &tags, &targets);
        Config::parse(&text).context("the generated config does not parse (a geirs bug)")?;

        if self.asking() {
            let summary = summary(&spec, &tags, &targets);
            let question = format!("Write {}?", self.args.config.display());
            let p = self.p()?;
            p.note("Summary", &summary)?;
            if !p.confirm(&question, true)? {
                return Err(Cancelled.into());
            }
        }
        if let Some(dir) = config.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        std::fs::write(&config, &text)
            .with_context(|| format!("writing {}", self.args.config.display()))?;

        let config_flag = if self.args.config == Path::new(project::CONFIG_FILE) {
            String::new()
        } else {
            format!(" -c {}", self.args.config.display())
        };
        if !self.asking() {
            self.report(&targets);
            self.ui.detail(format!(
                "next: `geirs generate{config_flag}`; `geirs check{config_flag}` in CI"
            ));
            return Ok(ExitCode::SUCCESS);
        }

        let wrote = format!("Wrote {}", self.args.config.display());
        let p = self.p()?;
        p.info(&wrote)?;
        if missing {
            p.outro(&format!(
                "Next: put the spec at {}, then `geirs generate{config_flag}`",
                spec.display()
            ))?;
            return Ok(ExitCode::SUCCESS);
        }
        if !p.confirm("Run `geirs generate` now?", true)? {
            p.outro(&format!(
                "Next: `geirs generate{config_flag}`, and `geirs check{config_flag}` in CI"
            ))?;
            return Ok(ExitCode::SUCCESS);
        }
        let code = crate::cmd::generate::generate(
            GenerateArgs {
                targets: TargetArgs {
                    spec: None,
                    url: None,
                    config: Some(config),
                    target: Vec::new(),
                    adhoc: AdHocArgs {
                        language: None,
                        models: None,
                        transport: None,
                        out: None,
                        options: Vec::new(),
                    },
                },
                deny_warnings: false,
            },
            self.ui,
        )?;
        let config_name = self.args.config.display().to_string();
        let p = self.p()?;
        if code == ExitCode::SUCCESS {
            p.outro(&format!(
                "Done. `geirs check{config_flag}` in CI keeps the clients up to date"
            ))?;
        } else {
            p.cancel(&format!(
                "{config_name} is written, but generation failed (see above)"
            ))?;
        }
        Ok(code)
    }

    /// The spec path; when asking, a path that does not exist yet is kept
    /// only once the user says so.
    fn pick_spec(&mut self) -> Result<PathBuf> {
        if let Some(given) = &self.args.spec {
            let given = given.clone();
            if self.asking() && !at(self.root, &given).is_file() && !self.keep_missing(&given)? {
                return self.ask_path();
            }
            return Ok(given);
        }
        let found = find_specs(self.root);
        if !self.asking() {
            return match found.as_slice() {
                [one] => Ok(one.clone()),
                [] => Err(UserError::new("no spec given and none found here")
                    .hint("pass it: `geirs init path/to/openapi.yaml --language <id>`")
                    .into()),
                many => Err(UserError::new(format!(
                    "several specs found: {}",
                    many.iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
                .hint("pass the one to use: `geirs init <spec>`")
                .into()),
            };
        }
        const OTHER: &str = "\u{0}other";
        if found.is_empty() {
            return self.ask_path();
        }
        let p = self.p()?;
        let mut choices: Vec<Choice> = found
            .iter()
            .map(|f| Choice::new(f.display().to_string(), ""))
            .collect();
        choices.push(Choice::labelled(OTHER, "Another path…", ""));
        let picked = p.select("Which OpenAPI spec?", &choices, 0)?;
        if picked == OTHER {
            return self.ask_path();
        }
        Ok(PathBuf::from(picked))
    }

    /// Asks for the spec's path until it exists or the user keeps a
    /// missing one.
    fn ask_path(&mut self) -> Result<PathBuf> {
        loop {
            let check: prompt::Validator = Box::new(|s: &str| {
                if s.is_empty() {
                    Err("enter the path of an OpenAPI document".into())
                } else {
                    Ok(())
                }
            });
            let path = PathBuf::from(self.p()?.input("Path to the OpenAPI spec", "", check)?);
            if at(self.root, &path).is_file() || self.keep_missing(&path)? {
                return Ok(path);
            }
        }
    }

    fn keep_missing(&mut self, spec: &Path) -> Result<bool> {
        let question = format!(
            "{} does not exist yet. Continue anyway? (`geirs generate` reads it from there)",
            spec.display()
        );
        self.p()?.confirm(&question, true)
    }

    fn read(&mut self, spec: &Path) -> Result<SpecInfo> {
        let root = self.root;
        if !self.asking() {
            let info = read_spec(root, spec);
            if info.errors > 0 {
                self.ui.note(lint_note(spec, info.errors));
            }
            return Ok(info);
        }
        let p = self.p()?;
        p.start(&format!("Reading {}", spec.display()));
        let info = read_spec(root, spec);
        p.stop(&format!(
            "Read “{}” ({}, {})",
            info.title,
            ui::count(info.operations, "operation", "operations"),
            ui::count(info.types, "type", "types")
        ));
        if info.errors > 0 {
            p.warning(&lint_note(spec, info.errors))?;
        }
        Ok(info)
    }

    /// Whether a flag that only fits one target is set.
    fn single_target_flags(&self) -> bool {
        let a = self.args;
        a.models.is_some() || a.transport.is_some() || a.out.is_some() || !a.options.is_empty()
    }

    fn pick_languages(&mut self) -> Result<Vec<String>> {
        let mut given: Vec<String> = Vec::new();
        for l in &self.args.language {
            if !given.contains(l) {
                given.push(l.clone());
            }
        }
        if given.len() > 1 && self.single_target_flags() {
            return Err(UserError::new(
                "--models, --transport, --out and --option need a single --language",
            )
            .hint("run `geirs init` once per language with -c, or edit geirs.toml afterwards")
            .into());
        }
        for l in &given {
            if self.registry.language(l).is_none() {
                fail!(
                    "unknown language `{l}` ({})",
                    project::language_ids(self.registry)
                );
            }
        }
        if !given.is_empty() {
            return Ok(given);
        }
        if !self.asking() {
            return Err(UserError::new("--language is required without a terminal")
                .hint(project::language_ids(self.registry))
                .into());
        }
        let choices: Vec<Choice> = self
            .registry
            .languages
            .iter()
            .map(|l| Choice::new(l.id(), l.description()))
            .collect();
        let single = self.single_target_flags();
        let p = self.p()?;
        if single {
            return Ok(vec![p.select("Language", &choices, 0)?]);
        }
        p.multiselect("Languages", &choices, &[], true)
    }

    /// One language's target: its backends, extensions, package name
    /// and output directory. `outs` are the directories already taken.
    fn target(
        &mut self,
        language: &str,
        several: bool,
        title: &str,
        outs: &[PathBuf],
    ) -> Result<Target> {
        let registry = self.registry;
        let Some(lang) = registry.language(language) else {
            fail!(
                "unknown language `{language}` ({})",
                project::language_ids(registry)
            );
        };
        if several && self.asking() {
            self.p()?.section(language)?;
        }

        let models = match &self.args.models {
            Some(m) => Some(m.clone()),
            None if self.asking() && lang.model_backends().len() > 1 => {
                let choices: Vec<Choice> = lang
                    .model_backends()
                    .iter()
                    .map(|m| Choice::new(m.id(), m.description()))
                    .collect();
                Some(self.p()?.select("Models", &choices, 0)?)
            }
            None => None,
        };
        let transport = match &self.args.transport {
            Some(t) => Some(t.clone()),
            None if self.asking() && !lang.transport_backends().is_empty() => {
                let mut choices: Vec<Choice> = lang
                    .transport_backends()
                    .iter()
                    .map(|t| Choice::new(t.id(), t.description()))
                    .collect();
                choices.push(Choice::new(
                    geirs_plugin::TRANSPORT_NONE,
                    "No client: models only",
                ));
                Some(self.p()?.select("HTTP client", &choices, 0)?)
            }
            None => None,
        };
        let default_out = match &self.args.out {
            Some(o) => o.clone(),
            None if several => PathBuf::from(format!("clients/{language}")),
            None => PathBuf::from("clients"),
        };
        let mut target = project::adhoc_target(
            registry,
            language,
            models.as_deref(),
            transport.as_deref(),
            &default_out,
            &self.args.options,
        )?;

        if self.asking() && target.transport != geirs_plugin::TRANSPORT_NONE {
            let choices: Vec<Choice> = registry
                .extensions
                .iter()
                .filter(|e| e.languages().is_empty() || e.languages().contains(&language))
                .map(|e| Choice::new(e.id(), e.description()))
                .collect();
            if !choices.is_empty() {
                for id in self.p()?.multiselect("Extensions", &choices, &[], false)? {
                    target.extensions.insert(id, toml::Table::new());
                }
            }
        }

        let schema = geirs_plugin::select(registry, &target)?
            .options_schema()
            .map_err(anyhow::Error::msg)?;
        let unset = |key: &str| target.options.get(key).is_none();
        if let Some((key, value)) =
            geirs_registry::naming_option(language, title).filter(|(key, _)| unset(key))
        {
            let value = if self.asking() {
                let question = format!("{} (`{key}`)", option_question(&schema, key));
                let check = option_validator(&schema, &target.options, key);
                self.p()?.input(&question, &value, check)?
            } else {
                value
            };
            if let toml::Value::Table(t) = &mut target.options {
                t.insert(key.to_owned(), toml::Value::String(value));
            }
        }

        if self.args.out.is_none() && self.asking() {
            let taken = outs.to_vec();
            let check: prompt::Validator = Box::new(move |s: &str| {
                if s.is_empty() {
                    return Err("enter a directory".into());
                }
                match taken.iter().find(|o| overlaps(o, Path::new(s))) {
                    Some(o) => Err(format!(
                        "overlaps the output of another target ({})",
                        o.display()
                    )),
                    None => Ok(()),
                }
            });
            let answer = self.p()?.input(
                "Output directory",
                &default_out.display().to_string(),
                check,
            )?;
            target.out = PathBuf::from(answer);
        }
        if let Some(o) = outs.iter().find(|o| overlaps(o, &target.out)) {
            fail!(
                "`{}` overlaps the output of another target ({})",
                target.out.display(),
                o.display()
            );
        }
        if self.asking() {
            let dir = at(
                self.config_path().parent().unwrap_or(Path::new("")),
                &target.out,
            );
            let non_empty = std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some());
            if non_empty {
                let message = format!(
                    "{} is not empty: `geirs generate` overwrites the files it writes and leaves the others",
                    target.out.display()
                );
                self.p()?.warning(&message)?;
            }
        }
        validate(registry, &target)?;
        Ok(target)
    }

    /// `[filter] include_tags`, when the spec has tags and the user wants
    /// only some.
    fn pick_tags(&mut self, info: &SpecInfo) -> Result<Vec<String>> {
        if !self.asking() || info.tags.is_empty() {
            return Ok(Vec::new());
        }
        let p = self.p()?;
        if !p.confirm("Generate only some tags?", false)? {
            return Ok(Vec::new());
        }
        let choices: Vec<Choice> = info
            .tags
            .iter()
            .map(|(t, n)| Choice::new(t.clone(), ui::count(*n, "operation", "operations")))
            .collect();
        p.multiselect("Tags to include", &choices, &[], true)
    }

    /// The non-interactive status line(s).
    fn report(&self, targets: &[Target]) {
        let describe = |t: &Target| {
            format!(
                "{}/{}/{} → {}",
                t.language,
                t.models,
                t.transport,
                t.out.display()
            )
        };
        match targets {
            [one] => self.ui.status(
                "Created",
                format!(
                    "{} {}",
                    self.args.config.display(),
                    ui::paint(ui::DIM, format!("({})", describe(one)))
                ),
            ),
            many => {
                self.ui.status(
                    "Created",
                    format!(
                        "{} {}",
                        self.args.config.display(),
                        ui::paint(ui::DIM, format!("({} targets)", many.len()))
                    ),
                );
                for t in many {
                    self.ui.detail(describe(t));
                }
            }
        }
    }
}

fn lint_note(spec: &Path, errors: usize) -> String {
    format!(
        "{} has {}; `geirs lint {}` shows them (the config is written anyway)",
        spec.display(),
        ui::count(errors, "error", "errors"),
        spec.display()
    )
}

/// The question for an option: its description's first sentence.
fn option_question(schema: &serde_json::Value, key: &str) -> String {
    let description = schema["properties"][key]["description"]
        .as_str()
        .unwrap_or_default();
    let first = description
        .split_once(". ")
        .map_or(description, |(head, _)| head)
        .trim_end_matches('.');
    // Keep the question short: drop a parenthesized example.
    let first = first.split_once(" (").map_or(first, |(head, _)| head);
    if first.is_empty() || first.chars().count() > 60 {
        key.to_owned()
    } else {
        first.to_owned()
    }
}

/// Checks one option's value against the target's options schema.
fn option_validator(
    schema: &serde_json::Value,
    options: &toml::Value,
    key: &str,
) -> prompt::Validator {
    let schema = schema.clone();
    let options = options.clone();
    let key = key.to_owned();
    Box::new(move |s: &str| {
        let mut options = options.clone();
        if let toml::Value::Table(t) = &mut options {
            t.insert(key.clone(), toml::Value::String(s.to_owned()));
        }
        let prefix = format!("/{key}: ");
        match geirs_plugin::validate_options(&schema, &options) {
            Ok(_) => Ok(()),
            Err(errors) => match errors.iter().find_map(|e| e.strip_prefix(&prefix)) {
                Some(e) => Err(e.to_owned()),
                None => Ok(()),
            },
        }
    })
}

/// Whether two output directories are the same or one holds the other.
fn overlaps(a: &Path, b: &Path) -> bool {
    let clean = |p: &Path| -> PathBuf {
        p.components()
            .filter(|c| !matches!(c, Component::CurDir))
            .collect()
    };
    let (a, b) = (clean(a), clean(b));
    a.starts_with(&b) || b.starts_with(&a)
}

fn validate(registry: &Registry, target: &Target) -> Result<()> {
    let sel = geirs_plugin::select(registry, target)?;
    let schema = sel.options_schema().map_err(anyhow::Error::msg)?;
    let mut errors = Vec::new();
    if let Err(e) = geirs_plugin::validate_options(&schema, &target.options) {
        errors.extend(e);
    }
    match geirs_plugin::select_extensions(registry, target, &sel) {
        Ok(_) => {}
        Err(geirs_plugin::GenerateError::Options(e)) => errors.extend(e),
        Err(e) => return Err(e.into()),
    }
    if !errors.is_empty() {
        return Err(
            UserError::new(format!("invalid options:\n  {}", errors.join("\n  ")))
                .hint(format!(
                    "`geirs plugins {}` lists the options",
                    target.language
                ))
                .into(),
        );
    }
    Ok(())
}

/// The spec path as the config should hold it (relative to the config's
/// directory when it is under it).
fn relative_to_config(spec: &Path, config: &Path) -> PathBuf {
    let dir = config.parent().unwrap_or_else(|| Path::new(""));
    if dir.as_os_str().is_empty() && spec.is_relative() {
        return spec.to_owned();
    }
    match (std::path::absolute(spec), std::path::absolute(dir)) {
        (Ok(s), Ok(d)) => s
            .strip_prefix(&d)
            .map(Path::to_owned)
            .unwrap_or_else(|_| spec.to_owned()),
        _ => spec.to_owned(),
    }
}

fn quote(s: &str) -> String {
    toml::Value::String(s.to_owned()).to_string()
}

fn path_str(p: &Path) -> String {
    // Forward slashes on every platform keep the file portable.
    quote(&p.to_string_lossy().replace('\\', "/"))
}

/// A TOML key, quoted when it is not bare.
fn key(k: &str) -> String {
    if !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        k.to_owned()
    } else {
        quote(k)
    }
}

fn render(spec: &Path, tags: &[String], targets: &[Target]) -> String {
    let mut s = String::new();
    s.push_str("# geirs: `geirs generate` writes every target, `geirs check` verifies them.\n");
    s.push_str(
        "# Every key: `geirs config schema`. A language's options: `geirs plugins <language>`.\n\n",
    );
    s.push_str(&format!("input = {}\n\n", path_str(spec)));
    if tags.is_empty() {
        s.push_str("# [filter]\n# include_tags = [\"pets\"]\n# standalone = \"keep\"\n");
    } else {
        let list: Vec<String> = tags.iter().map(|t| quote(t)).collect();
        s.push_str(&format!("[filter]\ninclude_tags = [{}]\n", list.join(", ")));
    }
    for target in targets {
        s.push_str("\n[[targets]]\n");
        s.push_str(&format!("language = {}\n", quote(&target.language)));
        s.push_str(&format!("models = {}\n", quote(&target.models)));
        s.push_str(&format!("transport = {}\n", quote(&target.transport)));
        s.push_str(&format!("out = {}\n", path_str(&target.out)));
        if let Some(options) = target.options.as_table().filter(|t| !t.is_empty()) {
            s.push_str("\n[targets.options]\n");
            for (k, v) in options {
                s.push_str(&format!("{} = {v}\n", key(k)));
            }
        }
        for (id, options) in &target.extensions {
            s.push_str(&format!("\n[targets.extensions.{}]\n", key(id)));
            for (k, v) in options {
                s.push_str(&format!("{} = {v}\n", key(k)));
            }
        }
    }
    s
}

/// The summary shown before writing.
fn summary(spec: &Path, tags: &[String], targets: &[Target]) -> String {
    let width = targets
        .iter()
        .map(|t| t.language.len())
        .chain([4, 6])
        .max()
        .unwrap_or(4);
    let mut lines = vec![format!("{:<width$}  {}", "spec", spec.display())];
    if !tags.is_empty() {
        lines.push(format!("{:<width$}  tags {}", "filter", tags.join(", ")));
    }
    for t in targets {
        lines.push(format!(
            "{:<width$}  {} / {} → {}",
            t.language,
            t.models,
            t.transport,
            t.out.display()
        ));
        let mut extra: Vec<String> = t
            .options
            .as_table()
            .into_iter()
            .flatten()
            .map(|(k, v)| {
                format!(
                    "{k} {}",
                    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
                )
            })
            .collect();
        if !t.extensions.is_empty() {
            let ids: Vec<&str> = t.extensions.keys().map(String::as_str).collect();
            extra.insert(0, format!("+ {}", ids.join(", ")));
        }
        if !extra.is_empty() {
            lines.push(format!("{:<width$}  {}", "", extra.join(", ")));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests;
