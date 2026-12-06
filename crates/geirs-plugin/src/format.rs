//! The formatter hook helper.

use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use geirs_core::diag::codes;

use crate::{EmitCtx, Output};

/// How to run a formatter: on files in place, and on one file through
/// stdin (stdin → stdout).
#[derive(Debug, Clone, Copy)]
pub struct Formatter<'a> {
    pub program: &'a str,
    /// Arguments before the file paths, for a run that rewrites the files
    /// in place, e.g. `rustfmt --edition 2024 --quiet`, `gofmt -w`.
    pub in_place: &'a [&'a str],
    /// Arguments for a run that reads one file on stdin and prints it,
    /// e.g. `rustfmt --edition 2024 --emit stdout`, `ruff format -`.
    pub stdin: &'a [&'a str],
    /// Whether the in-place run sees each file at its own path. `false`
    /// gives every file a neutral name (`f0.py`, `f1.py`, …) in one
    /// directory, for tools whose rules depend on the file name (ruff
    /// treats `__init__.py` apart), so the result matches a stdin run.
    /// `rustfmt` needs `true` to resolve `mod` declarations.
    pub keep_paths: bool,
}

/// Most paths passed to one formatter process, to stay under the command
/// line limits of every platform.
const BATCH: usize = 200;

/// Formats every file of `out` accepted by `filter` with `formatter`.
///
/// The files are written with their relative paths into a private
/// temporary directory, formatted there by one process per [`BATCH`]
/// files, and read back. A batch that fails is run again one file at a
/// time through stdin, so each failure names its file.
///
/// - The tool is not on `PATH`: one `W-FORMATTER-MISSING` warning, files are
///   left as they are.
/// - The tool fails on a file: `W-FORMATTER-FAILED` with its stderr, that
///   file is left as it is (so the user can still inspect the output).
///
/// Formatting happens before writing, so the written tree and output
/// snapshots are the formatted text.
pub fn format_with(
    cx: &EmitCtx,
    out: &mut Output,
    formatter: &Formatter,
    filter: impl Fn(&str) -> bool,
) {
    let paths: Vec<String> = out
        .paths()
        .filter(|p| filter(p))
        .map(str::to_owned)
        .collect();
    if paths.is_empty() {
        return;
    }
    let program = formatter.program;
    let mut failed: Vec<String> = Vec::new();
    match TempDir::new() {
        Ok(dir) => {
            for batch in paths.chunks(BATCH) {
                match in_place(&dir, out, formatter, batch) {
                    Ok(formatted) => {
                        for (path, content) in out.files_mut() {
                            if let Some(text) = formatted.get(path) {
                                content.clone_from(text);
                            }
                        }
                    }
                    Err(Failure::Missing) => return missing(cx, program),
                    Err(Failure::Failed | Failure::Stderr(_)) => {
                        failed.extend(batch.iter().cloned())
                    }
                }
            }
        }
        Err(_) => failed = paths,
    }
    for (path, content) in out.files_mut() {
        if !failed.iter().any(|f| f == path) {
            continue;
        }
        match run_stdin(formatter, content) {
            Ok(formatted) => *content = formatted,
            Err(Failure::Missing) => return missing(cx, program),
            Err(e) => cx.warn(
                codes::W_FORMATTER_FAILED,
                Some(path),
                format!("`{program}` failed on `{path}`: {}", e.message()),
            ),
        }
    }
}

fn missing(cx: &EmitCtx, program: &str) {
    cx.warn(
        codes::W_FORMATTER_MISSING,
        None,
        format!("`{program}` is not on PATH; generated files are not formatted"),
    );
}

enum Failure {
    Missing,
    /// A batch failed; its files are run again one by one.
    Failed,
    Stderr(String),
}

impl Failure {
    fn message(&self) -> &str {
        match self {
            Failure::Stderr(s) => s,
            Failure::Missing | Failure::Failed => "",
        }
    }
}

/// Formats `batch` in place under `dir` and returns the formatted texts.
fn in_place(
    dir: &TempDir,
    out: &Output,
    formatter: &Formatter,
    batch: &[String],
) -> Result<std::collections::BTreeMap<String, String>, Failure> {
    let mut files = Vec::with_capacity(batch.len());
    for (path, content) in out.files() {
        if !batch.iter().any(|b| b == path) {
            continue;
        }
        let file = if formatter.keep_paths {
            dir.file(path)
        } else {
            let ext = path.rsplit_once('.').map_or("", |(_, e)| e);
            dir.file(&format!("f{}.{ext}", files.len()))
        };
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|_| Failure::Failed)?;
        }
        std::fs::write(&file, content).map_err(|_| Failure::Failed)?;
        files.push((path.to_owned(), file));
    }
    let status = Command::new(formatter.program)
        .args(formatter.in_place)
        .args(files.iter().map(|(_, f)| f))
        .current_dir(&dir.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                Failure::Missing
            } else {
                Failure::Failed
            }
        })?;
    if !status.success() {
        return Err(Failure::Failed);
    }
    files
        .into_iter()
        .map(|(path, file)| {
            std::fs::read_to_string(&file)
                .map(|text| (path, text))
                .map_err(|_| Failure::Failed)
        })
        .collect()
}

fn run_stdin(formatter: &Formatter, input: &str) -> Result<String, Failure> {
    let mut child = Command::new(formatter.program)
        .args(formatter.stdin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                Failure::Missing
            } else {
                Failure::Stderr(e.to_string())
            }
        })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| Failure::Stderr("no stdin".into()))?;
    let text = input.to_owned();
    // Write from another thread so a large file cannot deadlock on a full pipe.
    let writer = std::thread::spawn(move || stdin.write_all(text.as_bytes()));
    let output = child
        .wait_with_output()
        .map_err(|e| Failure::Stderr(e.to_string()))?;
    let _ = writer.join();
    if !output.status.success() {
        return Err(Failure::Stderr(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| Failure::Stderr(e.to_string()))
}

/// A directory under the system temp dir, removed on drop. Its name is
/// unique per process and call, so parallel generations never share one.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("geirs-format-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(TempDir(dir))
    }

    fn file(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.0.clone(), |p, s| p.join(s))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
