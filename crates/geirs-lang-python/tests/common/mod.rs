//! The Python checks' environments and type checkers: an interpreter with
//! the packages a check needs (`uv_python_env`), and `ty` and strict mypy
//! runs once per Python version.

#![allow(dead_code)] // each test binary uses a part

use std::path::{Path, PathBuf};
use std::process::Command;

use geirs_testkit::toolchain::{CommandOutput, Toolchain, run_in};

/// `ty`, Astral's Python type checker.
pub const TY: Toolchain = Toolchain {
    name: "ty",
    program: "ty",
    probe_args: &["--version"],
};

/// The ty rules that are off by default and that [`ty_check`] turns on.
pub const TY_STRICT_RULES: &[&str] = &[
    "disjoint-cast",
    "dynamic-function-decorator-return",
    "unsound-assignment",
    "unsound-return",
    "unsound-yield",
];

/// `mypy`, the Python type checker most projects run on their own code.
pub const MYPY: Toolchain = Toolchain {
    name: "mypy",
    program: "mypy",
    probe_args: &["--version"],
};

/// Runs `uv <args> <dir>`; `true` on success.
fn uv(args: &[&str], dir: &Path) -> bool {
    Command::new("uv")
        .args(args)
        .arg(dir)
        .status()
        .is_ok_and(|s| s.success())
}

/// `uv pip install` into `python`. `fresh`: without uv's cache, which
/// remembers what it learnt about an interpreter path: after a venv lost
/// its `pyvenv.cfg`, uv records `<venv>/bin/python` as the system Python and
/// keeps refusing to install into the venv recreated at the same path
/// ("externally managed").
fn uv_pip_install(python: &Path, requirements: &[&str], fresh: bool) -> bool {
    let mut cmd = Command::new("uv");
    cmd.args(["pip", "install", "--quiet"]);
    if fresh {
        cmd.arg("--no-cache");
    }
    cmd.arg("--python")
        .arg(python)
        .args(requirements)
        .status()
        .is_ok_and(|s| s.success())
}

/// A virtual environment of exactly Python `version` (`"3.10"`) made by
/// `uv` in `dir`, with `requirements` installed. `None` when `uv` cannot
/// provide it (no network, no such version).
pub fn uv_python_env(dir: &Path, version: &str, requirements: &[&str]) -> Option<PathBuf> {
    let python = dir.join("bin").join("python");
    let make = |fresh: bool| -> bool {
        (python.exists() || uv(&["venv", "--quiet", "--python", version], dir))
            && uv_pip_install(&python, requirements, fresh)
    };
    // A venv restored half-way (a CI cache that pruned files, an interrupted
    // install) fails to install into: recreate it once.
    if make(false) || (std::fs::remove_dir_all(dir).is_ok() && make(true)) {
        Some(python)
    } else {
        None
    }
}

fn failed(command: String, stderr: String) -> CommandOutput {
    CommandOutput {
        command,
        success: false,
        stdout: String::new(),
        stderr,
    }
}

/// Runs `ty check` over Python packages in `root`, once per Python version:
/// `packages` are `(source root relative to root, version)`. The default
/// rules and [`TY_STRICT_RULES`] are errors, warnings fail
/// (`--error-on-warning`), except `deprecated`, which is off: generated code
/// refers to what the spec marks deprecated, the one suppression the
/// generated-code rule allows. `missing-override-decorator` stays off: it
/// would need `typing_extensions.override` before Python 3.12, which the
/// dependency-free models cannot import.
///
/// `python` is the interpreter whose site-packages resolve third-party
/// imports (`None`: none, the packages must not need any). Returns the
/// first failing run, or the last one.
pub fn ty_check(root: &Path, packages: &[(&str, &str)], python: Option<&Path>) -> CommandOutput {
    let mut versions: Vec<&str> = packages.iter().map(|(_, v)| *v).collect();
    versions.sort_unstable();
    versions.dedup();
    let mut last = None;
    for version in versions {
        let mine: Vec<&str> = packages
            .iter()
            .filter(|(_, v)| *v == version)
            .map(|(src, _)| *src)
            .collect();
        let mut args: Vec<String> = [
            "check",
            "--no-progress",
            "--output-format",
            "concise",
            "--error-on-warning",
            "--ignore",
            "deprecated",
            "--python-version",
            version,
        ]
        .iter()
        .map(|a| (*a).to_owned())
        .collect();
        for rule in TY_STRICT_RULES {
            args.push("--error".to_owned());
            args.push((*rule).to_owned());
        }
        if let Some(python) = python {
            args.push("--python".to_owned());
            args.push(python.display().to_string());
        }
        for src in &mine {
            args.push("--extra-search-path".to_owned());
            args.push((*src).to_owned());
        }
        args.extend(mine.iter().map(|s| (*s).to_owned()));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = run_in(root, "ty", &args, &[]);
        if !out.success {
            return out;
        }
        last = Some(out);
    }
    last.unwrap_or_else(|| failed("ty check".to_owned(), "no package to check".to_owned()))
}

/// Runs `mypy --strict` over Python packages in `root`, once per Python
/// version (as [`ty_check`], same `packages`). `python` is the
/// interpreter whose site-packages resolve third-party imports (`None`:
/// mypy's own, the packages must not need any). Returns the first failing
/// run, or the last one.
pub fn mypy_strict(root: &Path, packages: &[(&str, &str)], python: Option<&Path>) -> CommandOutput {
    let mut versions: Vec<&str> = packages.iter().map(|(_, v)| *v).collect();
    versions.sort_unstable();
    versions.dedup();
    let python = python.map(|p| p.display().to_string());
    let mut last = None;
    for version in versions {
        let mut args = vec!["--strict", "--no-incremental", "--python-version", version];
        if let Some(python) = &python {
            args.extend(["--python-executable", python.as_str()]);
        }
        args.extend(
            packages
                .iter()
                .filter(|(_, v)| *v == version)
                .map(|(src, _)| *src),
        );
        let out = run_in(root, "mypy", &args, &[]);
        if !out.success {
            return out;
        }
        last = Some(out);
    }
    last.unwrap_or_else(|| failed("mypy".to_owned(), "no package to check".to_owned()))
}
