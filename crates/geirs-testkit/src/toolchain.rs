//! Language toolchains for compile checks and runners.
//!
//! The checks that run a language's toolchain (compile, round-trip,
//! behavior, conformance) are **opt-in**: a check first calls
//! [`Language::opted_in`], which is `true` under
//! `GEIRS_TOOLCHAIN_TESTS_<LANG>=1` (`…_RUST`, `…_PYTHON`, `…_GO`,
//! `…_SWIFT`, `…_TYPESCRIPT`, `…_KOTLIN`, `…_JAVA`), under
//! `GEIRS_TOOLCHAIN_TESTS=1` for every language, or under
//! `GEIRS_REQUIRE_TOOLCHAINS=1`. A language's own variable wins, so
//! `GEIRS_TOOLCHAIN_TESTS=1 GEIRS_TOOLCHAIN_TESTS_SWIFT=0` runs every
//! language but Swift.
//!
//! Then it calls [`Toolchain::ensure`]: when the tool is missing it
//! **skips** (prints why, returns `false`), or **fails** (panics) when
//! `GEIRS_REQUIRE_TOOLCHAINS=1`, which CI always sets.

use std::path::Path;
use std::process::{Command, Stdio};

/// `GEIRS_TOOLCHAIN_TESTS`: opts every language in.
const ALL_LANGUAGES_VAR: &str = "GEIRS_TOOLCHAIN_TESTS";

/// A language whose toolchain checks are opt-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    Python,
    Go,
    Swift,
    TypeScript,
    Kotlin,
    Java,
}

impl Language {
    pub const ALL: [Language; 7] = [
        Language::Rust,
        Language::Python,
        Language::Go,
        Language::Swift,
        Language::TypeScript,
        Language::Kotlin,
        Language::Java,
    ];

    /// The language's name in `geirs.toml` (`typescript`).
    pub fn id(self) -> &'static str {
        match self {
            Language::Rust => "rust",
            Language::Python => "python",
            Language::Go => "go",
            Language::Swift => "swift",
            Language::TypeScript => "typescript",
            Language::Kotlin => "kotlin",
            Language::Java => "java",
        }
    }

    /// The variable that opts this language in (`GEIRS_TOOLCHAIN_TESTS_GO`).
    pub fn var(self) -> &'static str {
        match self {
            Language::Rust => "GEIRS_TOOLCHAIN_TESTS_RUST",
            Language::Python => "GEIRS_TOOLCHAIN_TESTS_PYTHON",
            Language::Go => "GEIRS_TOOLCHAIN_TESTS_GO",
            Language::Swift => "GEIRS_TOOLCHAIN_TESTS_SWIFT",
            Language::TypeScript => "GEIRS_TOOLCHAIN_TESTS_TYPESCRIPT",
            Language::Kotlin => "GEIRS_TOOLCHAIN_TESTS_KOTLIN",
            Language::Java => "GEIRS_TOOLCHAIN_TESTS_JAVA",
        }
    }

    /// Whether this language's toolchain checks run (see the module
    /// docs); otherwise prints a skip message naming the variables.
    pub fn opted_in(self, what: &str) -> bool {
        let own = std::env::var(self.var()).ok();
        let all = std::env::var(ALL_LANGUAGES_VAR).ok();
        if opted_in(own.as_deref(), all.as_deref(), toolchains_required()) {
            return true;
        }
        eprintln!(
            "SKIPPED {what}: toolchain checks are opt-in; set {}=1 (or {ALL_LANGUAGES_VAR}=1 for every language)",
            self.var()
        );
        false
    }
}

/// A language's own variable, else the all-languages one, else
/// `GEIRS_REQUIRE_TOOLCHAINS` (a required check cannot skip).
fn opted_in(own: Option<&str>, all: Option<&str>, required: bool) -> bool {
    match own.or(all) {
        Some(v) => v == "1",
        None => required,
    }
}

/// A command-line toolchain (`cargo`, `uv`, `go`, `swift`, `gradle`).
#[derive(Debug, Clone, Copy)]
pub struct Toolchain {
    /// Shown in skip messages (`Rust (cargo)`).
    pub name: &'static str,
    /// The program probed on `PATH`.
    pub program: &'static str,
    /// Arguments of the probe (`--version`).
    pub probe_args: &'static [&'static str],
}

pub const CARGO: Toolchain = Toolchain {
    name: "Rust (cargo)",
    program: "cargo",
    probe_args: &["--version"],
};

pub const GO: Toolchain = Toolchain {
    name: "Go",
    program: "go",
    probe_args: &["version"],
};

/// Python (any `python3`; the checks create or find an environment with
/// the packages they need).
pub const PYTHON: Toolchain = Toolchain {
    name: "Python (python3)",
    program: "python3",
    probe_args: &["--version"],
};

/// `ruff`, the Python linter and formatter.
pub const RUFF: Toolchain = Toolchain {
    name: "ruff",
    program: "ruff",
    probe_args: &["--version"],
};

/// Swift 6 (`swift build`, `swift test`).
pub const SWIFT: Toolchain = Toolchain {
    name: "Swift (swift)",
    program: "swift",
    probe_args: &["--version"],
};

/// Gradle (the Kotlin checks build and run with it; it needs a JDK and
/// downloads the Kotlin plugin and kotlinx.serialization from Maven
/// Central on the first run).
pub const GRADLE: Toolchain = Toolchain {
    name: "Gradle (gradle)",
    program: "gradle",
    probe_args: &["--version"],
};

/// Node.js (the TypeScript checks run `tsc`, ESLint, Biome, esbuild and
/// `node --test` through it).
pub const NODE: Toolchain = Toolchain {
    name: "Node.js (node)",
    program: "node",
    probe_args: &["--version"],
};

/// `npm`, which installs the pinned TypeScript tools from a lockfile.
pub const NPM: Toolchain = Toolchain {
    name: "npm",
    program: "npm",
    probe_args: &["--version"],
};

/// The JDK compiler, `javac` (the Java checks compile with it and run the
/// classes with the `java` next to it).
pub const JAVAC: Toolchain = Toolchain {
    name: "Java (javac)",
    program: "javac",
    probe_args: &["-version"],
};

/// Maven, which fetches the generated projects' dependencies (Jackson)
/// from Maven Central and builds one generated `pom.xml`.
pub const MAVEN: Toolchain = Toolchain {
    name: "Maven (mvn)",
    program: "mvn",
    probe_args: &["-v"],
};

/// `true` when `GEIRS_REQUIRE_TOOLCHAINS=1`.
pub fn toolchains_required() -> bool {
    std::env::var("GEIRS_REQUIRE_TOOLCHAINS").is_ok_and(|v| v == "1")
}

impl Toolchain {
    /// Whether the program runs.
    pub fn available(&self) -> bool {
        Command::new(self.program)
            .args(self.probe_args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// `true` when available; otherwise prints a skip message and returns
    /// `false`, or panics under `GEIRS_REQUIRE_TOOLCHAINS=1`.
    pub fn ensure(&self, what: &str) -> bool {
        if self.available() {
            return true;
        }
        let msg = format!(
            "{what}: {} not found (`{}` is not on PATH)",
            self.name, self.program
        );
        if toolchains_required() {
            panic!("{msg}; GEIRS_REQUIRE_TOOLCHAINS=1 makes this a failure");
        }
        eprintln!("SKIPPED {msg}; set GEIRS_REQUIRE_TOOLCHAINS=1 to fail instead");
        false
    }
}

/// The result of one command.
#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub command: String,
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `program args…` in `dir` with extra environment variables.
pub fn run_in(dir: &Path, program: &str, args: &[&str], env: &[(&str, &Path)]) -> CommandOutput {
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(dir);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let command = format!("{program} {}", args.join(" "));
    match cmd.output() {
        Ok(o) => CommandOutput {
            command,
            success: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        },
        Err(e) => CommandOutput {
            command,
            success: false,
            stdout: String::new(),
            stderr: e.to_string(),
        },
    }
}

/// [`run_in`], and panics with the command, `dir` and the full output when
/// the command fails or does not start.
pub fn run_ok(dir: &Path, program: &str, args: &[&str], env: &[(&str, &Path)]) -> CommandOutput {
    let out = run_in(dir, program, args, env);
    assert!(
        out.success,
        "`{}` failed (in {}):\n{}\n{}",
        out.command,
        dir.display(),
        out.stdout,
        out.stderr
    );
    out
}

#[cfg(test)]
mod tests {
    use super::{ALL_LANGUAGES_VAR, Language, opted_in};

    #[test]
    fn off_unless_a_variable_says_so() {
        assert!(!opted_in(None, None, false));
        assert!(opted_in(Some("1"), None, false));
        assert!(opted_in(None, Some("1"), false));
        assert!(opted_in(None, None, true));
        assert!(!opted_in(None, Some("0"), false));
    }

    #[test]
    fn the_language_variable_wins() {
        assert!(!opted_in(Some("0"), Some("1"), false));
        assert!(!opted_in(Some("0"), None, true));
        assert!(opted_in(Some("1"), Some("0"), false));
    }

    #[test]
    fn one_variable_per_language() {
        let vars: std::collections::BTreeSet<&str> =
            Language::ALL.iter().map(|l| l.var()).collect();
        assert_eq!(vars.len(), Language::ALL.len());
        assert!(
            vars.iter()
                .all(|v| v.starts_with(&format!("{ALL_LANGUAGES_VAR}_")))
        );
    }
}
