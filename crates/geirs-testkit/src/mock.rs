//! `geirs-mock` as a child process, for the conformance runners.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// A running `geirs-mock`, killed when dropped.
#[derive(Debug)]
pub struct Mock {
    child: Child,
    /// The base URL it listens on (`http://127.0.0.1:<port>`).
    pub base: String,
}

impl Drop for Mock {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts `geirs-mock` (built with `cargo run`) on a free port and waits
/// until it listens.
///
/// # Panics
///
/// When it cannot be started or its first line is not the listening line.
pub fn start_mock() -> Mock {
    let mut child = Command::new("cargo")
        .args(["run", "--quiet", "-p", "geirs-mock", "--"])
        .arg("--exit-on-stdin-close")
        .current_dir(crate::workspace_root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("cannot start geirs-mock: {e}"));
    let mut line = String::new();
    let stdout = child.stdout.take();
    if let Some(out) = stdout {
        let _ = BufReader::new(out).read_line(&mut line);
    }
    let base = line
        .trim()
        .strip_prefix("geirs-mock listening on ")
        .unwrap_or_else(|| panic!("unexpected first line of geirs-mock: {line:?}"))
        .to_owned();
    Mock { child, base }
}
