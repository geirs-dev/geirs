//! `geirs lint`, `geirs ir dump`, `geirs plugins`, `geirs templates eject`.

use std::io::IsTerminal;
use std::process::ExitCode;

use anyhow::Result;
use geirs_core::Severity;
use geirs_normalize::normalize_path;
use serde_json::Value;

use crate::cli::{DumpArgs, EjectArgs, Format, LintArgs, PluginsArgs};
use crate::project;
use crate::ui::{self, Ui, fail};

pub fn print_json<T: serde::Serialize>(value: &T, pretty: bool) -> Result<()> {
    use std::io::Write;
    let text = if pretty {
        serde_json::to_string_pretty(value)?
    } else {
        serde_json::to_string(value)?
    };
    let mut out = std::io::stdout().lock();
    writeln!(out, "{text}")?;
    Ok(())
}

pub fn dump(args: DumpArgs, ui: Ui) -> Result<ExitCode> {
    let (spec, options) = project::resolve_input(&args.input, ui)?;
    let Some((ir, ..)) = project::normalize(&project::Spec::Path(spec), &options, ui) else {
        return Ok(ExitCode::FAILURE);
    };
    let pretty = args.pretty || (!args.compact && std::io::stdout().is_terminal());
    print_json(&ir, pretty)?;
    Ok(ExitCode::SUCCESS)
}

pub fn lint(args: LintArgs, ui: Ui) -> Result<ExitCode> {
    let (spec, options) = project::resolve_input(&args.input, ui)?;
    let (_, diags) = normalize_path(&spec, &options);
    let failed = diags.has_errors() || (args.deny_warnings && diags.count(Severity::Warning) > 0);
    match args.format {
        Format::Json => print_json(&diags, true)?,
        Format::Text => {
            anstream::print!("{}", ui::render_diagnostics(&diags, args.verbose));
            let style = if diags.has_errors() {
                ui::ERROR
            } else if diags.count(Severity::Warning) > 0 {
                ui::WARNING
            } else {
                ui::OK
            };
            anstream::println!(
                "{}: {}",
                ui::paint(ui::BOLD, spec.display()),
                ui::paint(style, ui::diag_summary(&diags, true))
            );
            if !args.verbose && diags.count(Severity::Info) > 0 {
                ui.note("pass -v to see the infos");
            }
        }
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

pub fn plugins(args: PluginsArgs) -> Result<ExitCode> {
    let registry = geirs_registry::registry();
    let report = geirs_registry::report(&registry);
    if let Some(id) = &args.language {
        let Some(lang) = report.languages.iter().find(|l| &l.id == id) else {
            fail!(
                "unknown language `{id}` ({})",
                project::language_ids(&registry)
            );
        };
        if args.json {
            print_json(lang, true)?;
        } else {
            let extensions: Vec<_> = report
                .extensions
                .iter()
                .filter(|e| e.languages.is_empty() || e.languages.contains(&lang.id))
                .collect();
            anstream::print!("{}", language_detail(lang, &extensions));
        }
        return Ok(ExitCode::SUCCESS);
    }
    if args.json {
        print_json(&report, true)?;
        return Ok(ExitCode::SUCCESS);
    }
    let mut out = String::new();
    for l in &report.languages {
        out.push_str(&format!(
            "{}  {}\n",
            ui::paint(ui::OK, &l.id),
            l.description
        ));
        for m in &l.models {
            out.push_str(&format!(
                "  models    {} {}\n",
                ui::paint(ui::INFO, format!("{:<14}", m.id)),
                m.description
            ));
        }
        for t in &l.transports {
            out.push_str(&format!(
                "  transport {} {}\n",
                ui::paint(ui::INFO, format!("{:<14}", t.id)),
                t.description
            ));
        }
    }
    if report.extensions.is_empty() {
        out.push_str("extensions: none\n");
    }
    for e in &report.extensions {
        out.push_str(&format!("extension {:<14} {}\n", e.id, e.description));
    }
    out.push_str(&format!(
        "\n{}\n",
        ui::paint(
            ui::DIM,
            "`geirs plugins <language>` shows a language's options"
        )
    ));
    anstream::print!("{out}");
    Ok(ExitCode::SUCCESS)
}

/// Backends and every option (language + backends) of one language.
fn language_detail(
    l: &geirs_registry::LanguageReport,
    extensions: &[&geirs_registry::ExtensionReport],
) -> String {
    let mut out = format!("{}  {}\n", ui::paint(ui::OK, &l.id), l.description);
    out.push_str(&format!("\n{}\n", ui::paint(ui::BOLD, "models")));
    for (i, m) in l.models.iter().enumerate() {
        out.push_str(&format!(
            "  {} {}{}\n",
            ui::paint(ui::INFO, format!("{:<14}", m.id)),
            m.description,
            if i == 0 { " (default)" } else { "" }
        ));
    }
    out.push_str(&format!("\n{}\n", ui::paint(ui::BOLD, "transports")));
    for (i, t) in l.transports.iter().enumerate() {
        out.push_str(&format!(
            "  {} {}{}\n",
            ui::paint(ui::INFO, format!("{:<14}", t.id)),
            t.description,
            if i == 0 { " (default)" } else { "" }
        ));
    }
    if !extensions.is_empty() {
        out.push_str(&format!("\n{}\n", ui::paint(ui::BOLD, "extensions")));
        for e in extensions {
            out.push_str(&format!(
                "  {} {}\n",
                ui::paint(ui::INFO, format!("{:<14}", e.id)),
                e.description
            ));
        }
        out.push_str(&format!(
            "  {}\n",
            ui::paint(
                ui::DIM,
                "enable with a `[targets.extensions.<id>]` table on the target"
            )
        ));
    }
    let table = "[targets.options]".to_owned();
    let mut schemas: Vec<(String, String, &Value)> =
        vec![("options".to_owned(), table.clone(), &l.options_schema)];
    schemas.extend(
        l.models
            .iter()
            .filter_map(|m| {
                m.options_schema
                    .as_ref()
                    .map(|s| (format!("options ({})", m.id), table.clone(), s))
            })
            .chain(l.transports.iter().filter_map(|t| {
                t.options_schema
                    .as_ref()
                    .map(|s| (format!("options ({})", t.id), table.clone(), s))
            }))
            .chain(extensions.iter().filter_map(|e| {
                e.options_schema.as_ref().map(|s| {
                    (
                        format!("options ({})", e.id),
                        format!("[targets.extensions.{}]", e.id),
                        s,
                    )
                })
            })),
    );
    for (title, table, schema) in schemas {
        let Some(props) = schema.get("properties").and_then(Value::as_object) else {
            continue;
        };
        if props.is_empty() {
            continue;
        }
        let required: Vec<&str> = schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        out.push_str(&format!(
            "\n{} {}\n",
            ui::paint(ui::BOLD, title),
            ui::paint(ui::DIM, table)
        ));
        for (key, p) in props {
            let p = resolve_ref(schema, p);
            let mut facts = vec![type_of(schema, p)];
            if required.contains(&key.as_str()) {
                facts.push("required".to_owned());
            }
            if let Some(d) = p.get("default").filter(|d| !d.is_null()) {
                facts.push(format!("default {d}"));
            }
            out.push_str(&format!(
                "  {} {}\n",
                ui::paint(ui::INFO, format!("{key:<14}")),
                ui::paint(ui::DIM, facts.join(", "))
            ));
            if let Some(desc) = p.get("description").and_then(Value::as_str) {
                for line in desc.lines() {
                    out.push_str(&format!("  {:<14} {line}\n", ""));
                }
            }
        }
    }
    out.push_str(&format!(
        "\n{}\n",
        ui::paint(
            ui::DIM,
            "every target also takes `validation = \"off\" | \"on\"` (default: \"on\" when the model backend validates)"
        )
    ));
    out
}

/// Follows a local `$ref` (`#/$defs/X`) once, keeping the property's own
/// `description` and `default`.
fn resolve_ref<'a>(root: &'a Value, p: &'a Value) -> &'a Value {
    if p.get("description").is_some() {
        return p;
    }
    p.get("$ref")
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix('#'))
        .and_then(|ptr| root.pointer(ptr))
        .unwrap_or(p)
}

/// `string`, `"a" | "b"`, `integer`, …
fn type_of(root: &Value, p: &Value) -> String {
    let p = p
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|r| r.strip_prefix('#'))
        .and_then(|ptr| root.pointer(ptr))
        .unwrap_or(p);
    if let Some(values) = p.get("enum").and_then(Value::as_array) {
        return values
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(" | ");
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(alts) = p.get(key).and_then(Value::as_array) {
            return alts
                .iter()
                .map(|a| {
                    a.get("const")
                        .map(Value::to_string)
                        .or_else(|| a.get("enum").map(|_| type_of(root, a)))
                        .unwrap_or_else(|| type_of(root, a))
                })
                .collect::<Vec<_>>()
                .join(" | ");
        }
    }
    match p.get("type") {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(ts)) => ts
            .iter()
            .filter_map(Value::as_str)
            .filter(|t| *t != "null")
            .collect::<Vec<_>>()
            .join(" | "),
        _ => "any".to_owned(),
    }
}

pub fn eject(args: EjectArgs) -> Result<ExitCode> {
    let registry = geirs_registry::registry();
    let Some(lang) = registry.language(&args.language) else {
        fail!(
            "unknown language `{}` ({})",
            args.language,
            project::language_ids(&registry)
        );
    };
    let mut templates = lang.templates().to_vec();
    let mut found_models = args.models.is_none();
    for m in lang.model_backends() {
        if args.models.as_deref().is_none_or(|id| id == m.id()) {
            templates.extend_from_slice(m.templates());
            found_models = true;
        }
    }
    if !found_models {
        fail!(
            "language `{}` has no model backend `{}`",
            lang.id(),
            args.models.unwrap_or_default()
        );
    }
    let mut found_transport = args.transport.is_none() || args.transport.as_deref() == Some("none");
    for t in lang.transport_backends() {
        if args.transport.as_deref().is_none_or(|id| id == t.id()) {
            templates.extend_from_slice(t.templates());
            found_transport = true;
        }
    }
    if !found_transport {
        fail!(
            "language `{}` has no transport `{}`",
            lang.id(),
            args.transport.unwrap_or_default()
        );
    }
    let all_extensions =
        args.extensions.is_empty() && args.models.is_none() && args.transport.is_none();
    for id in &args.extensions {
        let Some(e) = registry.extensions.iter().find(|e| e.id() == id) else {
            fail!("unknown extension `{id}`");
        };
        if !e.languages().is_empty() && !e.languages().contains(&lang.id()) {
            fail!("extension `{id}` does not support language `{}`", lang.id());
        }
    }
    for e in &registry.extensions {
        let applies = e.languages().is_empty() || e.languages().contains(&lang.id());
        if applies && (all_extensions || args.extensions.iter().any(|id| id == e.id())) {
            templates.extend_from_slice(e.templates());
        }
    }
    let written = geirs_plugin::eject_templates(&templates, &args.dir, args.force)?;
    for p in &written {
        println!("{}", p.display());
    }
    Ok(ExitCode::SUCCESS)
}
