//! `geirs generate` and `geirs check`.

use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Context, Result};
use geirs_core::Severity;
use geirs_plugin::{FileDrift, Generated, Registry};

use crate::cli::{CheckArgs, GenerateArgs};
use crate::project::{self, Prepared, Selected};
use crate::ui::{self, Ui};

/// How many drifted files `check` lists per target before summarizing.
const CHECK_LIST_LIMIT: usize = 20;
/// Longest line `check` quotes from a changed file.
const QUOTE_LIMIT: usize = 100;

/// Runs the plugins for one target; `None` when it failed (reported).
fn run_target(prepared: &Prepared, s: &Selected, registry: &Registry, ui: Ui) -> Option<Generated> {
    let target = &prepared.config.targets[s.index];
    match geirs_plugin::generate(&prepared.ir, target, registry) {
        Ok(generated) => {
            ui.diagnostics(&prepared.locate(generated.diagnostics.clone()), false);
            Some(generated)
        }
        Err(geirs_plugin::GenerateError::Diagnostics(d)) => {
            let d = prepared.locate(d);
            ui.diagnostics(&d, false);
            ui.error(format!("{}: {}", s.label, ui::diag_summary(&d, false)));
            None
        }
        Err(e) => {
            ui.error(format!("{}: {e}", s.label));
            None
        }
    }
}

pub fn generate(args: GenerateArgs, ui: Ui) -> Result<ExitCode> {
    let start = Instant::now();
    let registry = geirs_registry::registry();
    let Some(prepared) = project::prepare(&args.targets, &registry, ui)? else {
        return Ok(ExitCode::FAILURE);
    };
    let mut failed = 0;
    let mut warned = prepared.warned;
    for s in &prepared.selected {
        let target = &prepared.config.targets[s.index];
        let Some(generated) = run_target(&prepared, s, &registry, ui) else {
            failed += 1;
            continue;
        };
        warned |= generated.diagnostics.count(Severity::Warning) > 0;
        let report = geirs_plugin::write_output(&target.out, &generated.output)
            .with_context(|| format!("writing {}", target.out.display()))?;
        if report.written.is_empty() && report.deleted.is_empty() {
            ui.status_styled(
                ui::DIM,
                "Unchanged",
                format!(
                    "{}: {}",
                    s.label,
                    ui::count(report.unchanged.len(), "file", "files")
                ),
            );
        } else {
            ui.status(
                "Generated",
                format!(
                    "{}: {} written, {} unchanged, {} deleted",
                    s.label,
                    report.written.len(),
                    report.unchanged.len(),
                    report.deleted.len()
                ),
            );
        }
    }
    let total = prepared.selected.len();
    if failed > 0 {
        ui.error(format!(
            "{} of {} failed",
            failed,
            ui::count(total, "target", "targets")
        ));
        return Ok(ExitCode::FAILURE);
    }
    ui.status(
        "Finished",
        format!(
            "{} in {}",
            ui::count(total, "target", "targets"),
            ui::elapsed(start.elapsed())
        ),
    );
    if args.deny_warnings && warned {
        ui.error("warnings are denied (--deny-warnings)");
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

pub fn check(args: CheckArgs, ui: Ui) -> Result<ExitCode> {
    let registry = geirs_registry::registry();
    let Some(prepared) = project::prepare(&args.targets, &registry, ui)? else {
        return Ok(ExitCode::FAILURE);
    };
    let mut failed = false;
    let mut stale = 0;
    for s in &prepared.selected {
        let target = &prepared.config.targets[s.index];
        let Some(generated) = run_target(&prepared, s, &registry, ui) else {
            failed = true;
            continue;
        };
        let report = geirs_plugin::check_output(&target.out, &generated.output)
            .with_context(|| format!("reading {}", target.out.display()))?;
        if report.is_up_to_date() {
            ui.status("Fresh", format!("{}: up to date", s.label));
            continue;
        }
        stale += 1;
        let count =
            |want: fn(&FileDrift) -> bool| report.files.iter().filter(|(_, d)| want(d)).count();
        // Problems are printed even under --quiet.
        anstream::eprintln!(
            "{} {}: {} changed, {} missing, {} no longer generated{}",
            ui::paint(ui::ERROR, format!("{:>12}", "Stale")),
            s.label,
            count(|d| matches!(d, FileDrift::Changed { .. })),
            count(|d| matches!(d, FileDrift::Missing)),
            count(|d| matches!(d, FileDrift::Stale)),
            if report.manifest_ok {
                ""
            } else {
                ", manifest out of date"
            }
        );
        for (path, drift) in report.files.iter().take(CHECK_LIST_LIMIT) {
            let what = match drift {
                FileDrift::Changed { line } => format!("changed (line {line})"),
                FileDrift::Missing => "missing".to_owned(),
                FileDrift::Stale => "no longer generated".to_owned(),
            };
            anstream::eprintln!("{:>12} {path}: {what}", "");
            if let FileDrift::Changed { line } = drift {
                let on_disk = std::fs::read_to_string(target.out.join(path)).unwrap_or_default();
                let expected = generated.output.get(path).unwrap_or_default();
                for (sign, style, text) in [
                    ('-', ui::ERROR, nth_line(&on_disk, *line)),
                    ('+', ui::OK, nth_line(expected, *line)),
                ] {
                    anstream::eprintln!(
                        "{:>14} {}",
                        "",
                        ui::paint(style, format!("{sign} {text}"))
                    );
                }
            }
        }
        if report.files.len() > CHECK_LIST_LIMIT {
            anstream::eprintln!(
                "{:>12} … and {} more",
                "",
                report.files.len() - CHECK_LIST_LIMIT
            );
        }
    }
    if stale > 0 {
        ui.error(format!(
            "{} stale",
            ui::count(stale, "target is", "targets are")
        ));
        ui.hint(format!(
            "run {} and commit the result",
            prepared.generate_command(&args.targets.target)
        ));
    }
    Ok(if failed || stale > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Line `n` (1-based) of `text`, shortened; `(end of file)` past the end.
fn nth_line(text: &str, n: usize) -> String {
    match text.lines().nth(n.saturating_sub(1)) {
        None => "(end of file)".to_owned(),
        Some(l) if l.chars().count() > QUOTE_LIMIT => {
            format!("{}…", l.chars().take(QUOTE_LIMIT).collect::<String>())
        }
        Some(l) => l.to_owned(),
    }
}
