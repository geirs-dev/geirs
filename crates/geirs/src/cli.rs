//! Command-line arguments (clap).

use std::path::PathBuf;

use clap::builder::styling::{AnsiColor, Styles};
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};

const AFTER_HELP: &str = "\
Getting started:
  geirs init                      create geirs.toml (asks for the spec, language and output)
  geirs generate                  generate every target of the nearest geirs.toml
  geirs check                     fail when committed clients are stale (for CI)
  geirs check --url <URL>         the same, with the spec fetched over HTTP(S)
  geirs generate api.yaml -l rust -o client
                                  generate one client without a config file

`geirs plugins` lists languages and backends; `geirs plugins <language>` shows its options.";

fn styles() -> Styles {
    Styles::styled()
        .header(AnsiColor::Green.on_default().bold())
        .usage(AnsiColor::Green.on_default().bold())
        .literal(AnsiColor::Cyan.on_default().bold())
        .placeholder(AnsiColor::Cyan.on_default())
        .error(AnsiColor::Red.on_default().bold())
        .valid(AnsiColor::Green.on_default())
        .invalid(AnsiColor::Yellow.on_default())
}

#[derive(Debug, Parser)]
#[command(
    name = "geirs",
    version,
    about = "Typed API clients from OpenAPI 3.0/3.1",
    after_help = AFTER_HELP,
    styles = styles(),
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Args)]
pub struct GlobalArgs {
    /// When to color the output (`auto` honors `NO_COLOR` and
    /// `CLICOLOR_FORCE`).
    #[arg(long, value_enum, default_value_t = ColorWhen::Auto, global = true)]
    pub color: ColorWhen,
    /// Print only errors and warnings.
    #[arg(long, short, global = true)]
    pub quiet: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorWhen {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a geirs.toml for a spec (interactive on a terminal).
    Init(InitArgs),
    /// Generate every target of a config, or one client from a spec.
    #[command(visible_alias = "gen")]
    Generate(GenerateArgs),
    /// Check that every target's output directory is up to date (writes nothing).
    Check(CheckArgs),
    /// Load and normalize a spec, print diagnostics only.
    Lint(LintArgs),
    /// List compiled-in languages and backends, or one language's options.
    Plugins(PluginsArgs),
    /// Template helpers.
    #[command(subcommand)]
    Templates(TemplatesCommand),
    /// Inspect the intermediate representation.
    #[command(subcommand)]
    Ir(IrCommand),
    /// Configuration file helpers.
    #[command(subcommand)]
    Config(ConfigCommand),
}

/// What to generate: the targets of a config, or one ad-hoc target.
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("source").args(["spec", "url"])))]
pub struct TargetArgs {
    /// Generate from this spec without a config file (with --language and
    /// --out).
    #[arg(value_name = "SPEC", conflicts_with_all = ["config", "target"])]
    pub spec: Option<PathBuf>,
    /// Fetch the spec from this http(s) URL: in place of the config's
    /// `input`, or of SPEC with --language and --out.
    #[arg(long, value_name = "URL", conflicts_with = "spec")]
    pub url: Option<String>,
    /// Path to geirs.toml (default: the nearest geirs.toml or .geirs.toml
    /// in this or a parent directory).
    #[arg(long, short)]
    pub config: Option<PathBuf>,
    /// Only these targets (repeatable): a 0-based index, an `out` directory
    /// as written in the config, a language id, or
    /// `language/models[/transport]`.
    #[arg(long, short, value_name = "TARGET")]
    pub target: Vec<String>,
    #[command(flatten)]
    pub adhoc: AdHocArgs,
}

#[derive(Debug, Args)]
#[command(next_help_heading = "Without a config file (with SPEC or --url)")]
pub struct AdHocArgs {
    /// Language id (`geirs plugins` lists them).
    #[arg(long, short, requires = "source", conflicts_with_all = ["config", "target"])]
    pub language: Option<String>,
    /// Model backend id (default: the language's first).
    #[arg(long, requires = "source", conflicts_with_all = ["config", "target"])]
    pub models: Option<String>,
    /// Transport id, or `none` for models only (default: the language's
    /// first transport).
    #[arg(long, requires = "source", conflicts_with_all = ["config", "target"])]
    pub transport: Option<String>,
    /// Output directory.
    #[arg(long, short, requires = "source", conflicts_with_all = ["config", "target"])]
    pub out: Option<PathBuf>,
    /// A `[targets.options]` entry (repeatable). The value is read as TOML,
    /// falling back to a string: `--option edition=2021`.
    #[arg(long = "option", value_name = "KEY=VALUE", requires = "source", conflicts_with_all = ["config", "target"])]
    pub options: Vec<String>,
}

impl AdHocArgs {
    /// Whether any flag asks for an ad-hoc target.
    pub fn is_set(&self) -> bool {
        self.language.is_some()
            || self.models.is_some()
            || self.transport.is_some()
            || self.out.is_some()
            || !self.options.is_empty()
    }
}

#[derive(Debug, Args)]
pub struct GenerateArgs {
    #[command(flatten)]
    pub targets: TargetArgs,
    /// Exit with status 1 on warnings too.
    #[arg(long)]
    pub deny_warnings: bool,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    #[command(flatten)]
    pub targets: TargetArgs,
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// The OpenAPI document (default: asked, or the only `openapi.*` /
    /// `swagger.*` file found here).
    pub spec: Option<PathBuf>,
    /// Language id, repeatable or comma-separated (`-l typescript,python`):
    /// one target each. Asked when left out on a terminal.
    #[arg(long, short, value_delimiter = ',')]
    pub language: Vec<String>,
    /// Model backend id (default: the language's first). Needs a single
    /// language, as do --transport, --out and --option.
    #[arg(long)]
    pub models: Option<String>,
    /// Transport id, or `none` for models only (default: the language's
    /// first transport).
    #[arg(long)]
    pub transport: Option<String>,
    /// Output directory (default: `clients`, or `clients/<language>` for
    /// several languages).
    #[arg(long, short)]
    pub out: Option<PathBuf>,
    /// A `[targets.options]` entry (repeatable): `--option crate=my-api`.
    #[arg(long = "option", value_name = "KEY=VALUE")]
    pub options: Vec<String>,
    /// Where to write the config.
    #[arg(long, short, default_value = "geirs.toml")]
    pub config: PathBuf,
    /// Overwrite an existing config.
    #[arg(long)]
    pub force: bool,
    /// Never prompt: take the defaults for everything not given.
    #[arg(long, short)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct PluginsArgs {
    /// Show this language's backends and options in detail.
    pub language: Option<String>,
    /// Print the full report as JSON (option schemas, capabilities, templates).
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum TemplatesCommand {
    /// Copy the default templates of a language (its backends and extensions) into a directory.
    Eject(EjectArgs),
}

#[derive(Debug, Args)]
pub struct EjectArgs {
    /// Language id (`rust`).
    pub language: String,
    /// Directory to write the templates to (use it as the target's `templates`).
    pub dir: PathBuf,
    /// Only this model backend's templates (default: every backend).
    #[arg(long)]
    pub models: Option<String>,
    /// Only this transport's templates (default: every transport).
    #[arg(long)]
    pub transport: Option<String>,
    /// Only this extension's templates; repeatable. With `--models` or
    /// `--transport` and no `--extension`, no extension templates.
    #[arg(long = "extension", value_name = "ID")]
    pub extensions: Vec<String>,
    /// Overwrite existing files.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Subcommand)]
pub enum IrCommand {
    /// Print the IR of a spec as JSON.
    Dump(DumpArgs),
    /// Print the JSON Schema of the IR.
    Schema,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print the JSON Schema of geirs.toml.
    Schema,
}

/// A spec, a config, or both.
#[derive(Debug, Args)]
pub struct Input {
    /// The OpenAPI document (JSON or YAML). Defaults to `input` from the
    /// config (given with -c, or the nearest geirs.toml).
    pub spec: Option<PathBuf>,
    /// Path to geirs.toml (filters and renames apply).
    #[arg(long, short)]
    pub config: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct DumpArgs {
    #[command(flatten)]
    pub input: Input,
    /// Pretty-print (the default when stdout is a terminal).
    #[arg(long, conflicts_with = "compact")]
    pub pretty: bool,
    /// Print on one line (the default when stdout is not a terminal).
    #[arg(long)]
    pub compact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Text,
    Json,
}

#[derive(Debug, Args)]
pub struct LintArgs {
    #[command(flatten)]
    pub input: Input,
    /// Exit with status 1 on warnings too.
    #[arg(long)]
    pub deny_warnings: bool,
    /// Also print info diagnostics.
    #[arg(long, short)]
    pub verbose: bool,
    /// Output format.
    #[arg(long, value_enum, default_value_t = Format::Text)]
    pub format: Format,
}
