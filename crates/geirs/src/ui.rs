//! Terminal output: styles, status lines, diagnostics, errors with hints.
//!
//! Everything goes through `anstream`, which strips colors when the stream
//! is not a terminal, under `NO_COLOR`, or with `--color never`. Status
//! lines and diagnostics go to stderr; command results (lint text, JSON,
//! ejected paths) go to stdout.

use std::fmt;
use std::time::Duration;

use anstyle::{AnsiColor, Style};
use geirs_core::{Diagnostic, Diagnostics, Severity};

pub const ERROR: Style = AnsiColor::Red.on_default().bold();
pub const WARNING: Style = AnsiColor::Yellow.on_default().bold();
pub const INFO: Style = AnsiColor::Cyan.on_default().bold();
pub const OK: Style = AnsiColor::Green.on_default().bold();
pub const ACCENT: Style = AnsiColor::Blue.on_default().bold();
pub const BOLD: Style = Style::new().bold();
pub const DIM: Style = Style::new().dimmed();

/// Applies `--color` for the whole process.
pub fn set_color(when: crate::cli::ColorWhen) {
    use crate::cli::ColorWhen;
    let choice = match when {
        ColorWhen::Auto => anstream::ColorChoice::Auto,
        ColorWhen::Always => anstream::ColorChoice::Always,
        ColorWhen::Never => anstream::ColorChoice::Never,
    };
    choice.write_global();
    // The `init` prompts draw with `console`.
    match when {
        ColorWhen::Auto => {}
        ColorWhen::Always => console::set_colors_enabled_stderr(true),
        ColorWhen::Never => console::set_colors_enabled_stderr(false),
    }
}

/// `style` around `text`.
pub fn paint(style: Style, text: impl fmt::Display) -> String {
    format!("{style}{text}{style:#}")
}

/// Status output (stderr). `quiet` hides progress, not problems.
#[derive(Debug, Clone, Copy)]
pub struct Ui {
    pub quiet: bool,
}

impl Ui {
    /// A cargo-style line: a right-aligned verb, then the message.
    pub fn status(&self, verb: &str, message: impl fmt::Display) {
        self.status_styled(OK, verb, message);
    }

    pub fn status_styled(&self, style: Style, verb: &str, message: impl fmt::Display) {
        if !self.quiet {
            anstream::eprintln!("{style}{verb:>12}{style:#} {message}");
        }
    }

    /// An indented detail line under a status line.
    pub fn detail(&self, message: impl fmt::Display) {
        if !self.quiet {
            anstream::eprintln!("{:>12} {message}", "");
        }
    }

    pub fn note(&self, message: impl fmt::Display) {
        if !self.quiet {
            anstream::eprintln!("{}: {message}", paint(INFO, "note"));
        }
    }

    pub fn error(&self, message: impl fmt::Display) {
        anstream::eprintln!("{}: {message}", paint(ERROR, "error"));
    }

    pub fn hint(&self, message: impl fmt::Display) {
        anstream::eprintln!("  {} {message}", paint(ACCENT, "= hint:"));
    }

    /// Diagnostics on stderr (infos only when `verbose`).
    pub fn diagnostics(&self, diags: &Diagnostics, verbose: bool) {
        anstream::eprint!("{}", render_diagnostics(diags, verbose));
    }
}

/// `n thing(s)` with the right plural.
pub fn count(n: usize, singular: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { singular } else { plural })
}

/// `0.42s`, `1m 03s`.
pub fn elapsed(d: Duration) -> String {
    let secs = d.as_secs_f64();
    if secs < 60.0 {
        format!("{secs:.2}s")
    } else {
        format!("{}m {:02}s", d.as_secs() / 60, d.as_secs() % 60)
    }
}

/// `1 error, 2 warnings` (infos too when there are any and `infos`).
pub fn diag_summary(diags: &Diagnostics, infos: bool) -> String {
    let mut parts = vec![
        count(diags.count(Severity::Error), "error", "errors"),
        count(diags.count(Severity::Warning), "warning", "warnings"),
    ];
    if infos {
        parts.push(count(diags.count(Severity::Info), "info", "infos"));
    }
    parts.join(", ")
}

fn severity_style(s: Severity) -> Style {
    match s {
        Severity::Error => ERROR,
        Severity::Warning => WARNING,
        Severity::Info => INFO,
    }
}

/// Same layout as [`Diagnostic::render`], in color.
pub fn render_diagnostic(d: &Diagnostic) -> String {
    let style = severity_style(d.severity);
    let mut out = format!(
        "{}{}",
        paint(style, format!("{}[{}]", d.severity.label(), d.code)),
        paint(BOLD, format!(": {}", d.message)),
    );
    if let Some(p) = &d.location {
        out.push_str(&format!("\n  {} {p}", paint(ACCENT, "-->")));
    }
    if let Some(h) = &d.hint {
        out.push_str(&format!("\n  {} {h}", paint(ACCENT, "= hint:")));
    }
    out
}

pub fn render_diagnostics(diags: &Diagnostics, verbose: bool) -> String {
    let mut text = String::new();
    for d in diags.iter() {
        if d.severity == Severity::Info && !verbose {
            continue;
        }
        text.push_str(&render_diagnostic(d));
        text.push_str("\n\n");
    }
    text
}

/// An error meant for the user, with an optional next step.
#[derive(Debug)]
pub struct UserError {
    pub message: String,
    pub hint: Option<String>,
}

impl UserError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            hint: None,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl fmt::Display for UserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UserError {}

/// `bail!` with a [`UserError`].
macro_rules! fail {
    ($($arg:tt)*) => {
        return Err($crate::ui::UserError::new(format!($($arg)*)).into())
    };
}
pub(crate) use fail;

/// The message of an error and its causes, each cause once: libraries often
/// repeat their source in their own message, which `{:#}` would print twice.
pub fn error_message(e: &anyhow::Error) -> String {
    let mut msg = String::new();
    for cause in e.chain() {
        let text = cause.to_string();
        let text = text.trim_end();
        if text.is_empty() || msg.contains(text) {
            continue;
        }
        if !msg.is_empty() {
            msg.push_str(if text.contains('\n') { ":\n" } else { ": " });
        }
        msg.push_str(text);
    }
    msg
}

/// The first hint in an error's chain.
pub fn error_hint(e: &anyhow::Error) -> Option<String> {
    e.chain().find_map(|c| {
        if let Some(u) = c.downcast_ref::<UserError>() {
            return u.hint.clone();
        }
        match c.downcast_ref::<geirs_config::ConfigError>() {
            Some(geirs_config::ConfigError::Parse { .. }) => Some(
                "`geirs config schema` prints every key; each `[[targets]]` needs `language`, \
                 `models` and `out`"
                    .to_owned(),
            ),
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_causes_are_printed_once() {
        let io = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        let e = anyhow::Error::new(geirs_config::ConfigError::Io {
            path: "geirs.toml".into(),
            source: io,
        });
        assert_eq!(error_message(&e), "cannot read `geirs.toml`: gone");
        let e = anyhow::anyhow!("inner").context("outer");
        assert_eq!(error_message(&e), "outer: inner");
        let e = anyhow::anyhow!("inner").context("outer: inner");
        assert_eq!(error_message(&e), "outer: inner");
    }

    #[test]
    fn plurals() {
        assert_eq!(count(1, "file", "files"), "1 file");
        assert_eq!(count(0, "file", "files"), "0 files");
    }
}
