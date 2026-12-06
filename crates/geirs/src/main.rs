//! `geirs`: the command-line interface.
//!
//! Commands: `init`, `generate`, `check`, `lint`, `plugins`,
//! `templates eject`, `ir dump`, `ir schema`, `config schema`.
//! Exit codes: 0 success, 1 diagnostics with errors (or warnings under
//! `--deny-warnings`), a stale target or a fatal error, 2 command-line
//! usage error.
//!
//! Layout: `cli` (arguments), `ui` (colors, status lines, errors with
//! hints), `project` (config discovery, target selection, ad-hoc targets,
//! preflight), `cmd/*` (the commands).

#![forbid(unsafe_code)]

mod cli;
mod cmd;
mod project;
mod ui;

use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;

use cli::{Cli, Command, ConfigCommand, IrCommand, TemplatesCommand};

fn main() -> ExitCode {
    let cli = Cli::parse();
    ui::set_color(cli.global.color);
    let ui = ui::Ui {
        quiet: cli.global.quiet,
    };
    match run(cli.command, ui) {
        Ok(code) => code,
        Err(e) => {
            ui.error(ui::error_message(&e));
            if let Some(hint) = ui::error_hint(&e) {
                ui.hint(hint);
            }
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command, ui: ui::Ui) -> Result<ExitCode> {
    use cmd::inspect::print_json;
    match command {
        Command::Init(args) => cmd::init::init(args, ui),
        Command::Generate(args) => cmd::generate::generate(args, ui),
        Command::Check(args) => cmd::generate::check(args, ui),
        Command::Lint(args) => cmd::inspect::lint(args, ui),
        Command::Plugins(args) => cmd::inspect::plugins(args),
        Command::Templates(TemplatesCommand::Eject(args)) => cmd::inspect::eject(args),
        Command::Ir(IrCommand::Dump(args)) => cmd::inspect::dump(args, ui),
        Command::Ir(IrCommand::Schema) => {
            print_json(&geirs_core::ir_json_schema(), true)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Config(ConfigCommand::Schema) => {
            print_json(&geirs_config::config_json_schema(), true)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}
