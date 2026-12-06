//! Helpers of the Java toolchain session.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::path::{Path, PathBuf};

use geirs_testkit::generate::shared_target_dir;
use geirs_testkit::toolchain::{CommandOutput, run_in};

/// The Jackson versions the checks compile against (the backend's
/// defaults for `jackson = "3"` and `jackson = "2"`); both go on one class
/// path (different packages, the same annotations).
pub const JACKSON3: &str = "3.2.4";
pub const JACKSON2: &str = "2.22.4";

/// The flags every generated source is compiled with.
pub const JAVAC_FLAGS: &[&str] = &[
    "-Xlint:all",
    "-Werror",
    "-Xdoclint:all,-missing",
    "-encoding",
    "UTF-8",
    "--release",
    "17",
];

/// The directory holding the Jackson jars (both `jackson-databind`s and what
/// they depend on), fetched once with Maven into the shared check directory.
pub fn jackson_lib() -> PathBuf {
    let root = shared_target_dir().join("java-deps");
    let lib = root.join(format!("lib-{JACKSON3}-{JACKSON2}"));
    let databind = lib.join(format!("jackson-databind-{JACKSON3}.jar"));
    if databind.exists()
        && lib
            .join(format!("jackson-databind-{JACKSON2}.jar"))
            .exists()
    {
        return lib;
    }
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("pom.xml"),
        format!(
            r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>geirs.check</groupId>
  <artifactId>java-deps</artifactId>
  <version>1</version>
  <dependencies>
    <dependency>
      <groupId>tools.jackson.core</groupId>
      <artifactId>jackson-databind</artifactId>
      <version>{JACKSON3}</version>
    </dependency>
    <dependency>
      <groupId>com.fasterxml.jackson.core</groupId>
      <artifactId>jackson-databind</artifactId>
      <version>{JACKSON2}</version>
    </dependency>
  </dependencies>
</project>
"#
        ),
    )
    .unwrap();
    let out = run_in(
        &root,
        "mvn",
        &[
            "-q",
            "-B",
            "dependency:copy-dependencies",
            &format!("-DoutputDirectory={}", lib.display()),
        ],
        &[],
    );
    assert!(
        out.success && databind.exists(),
        "fetching Jackson with Maven failed (in {}):\n{}{}",
        root.display(),
        out.stdout,
        out.stderr
    );
    lib
}

/// The class path of the Jackson jars (`<lib>/*`).
pub fn jackson_classpath() -> String {
    format!("{}/*", jackson_lib().display())
}

/// Every `.java` file under `dir`, sorted.
pub fn java_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "java") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// `javac <flags> -cp <classpath> -d <out> @<argfile>` for `files`.
pub fn javac(
    root: &Path,
    files: &[PathBuf],
    classpath: &str,
    out: &Path,
    flags: &[&str],
) -> CommandOutput {
    let argfile = root.join("javac-files.txt");
    let list: Vec<String> = files
        .iter()
        .map(|f| format!("\"{}\"", f.display().to_string().replace('\\', "\\\\")))
        .collect();
    std::fs::write(&argfile, list.join("\n")).unwrap();
    let mut args: Vec<String> = flags.iter().map(|s| (*s).to_owned()).collect();
    args.extend([
        "-cp".to_owned(),
        classpath.to_owned(),
        "-d".to_owned(),
        out.display().to_string(),
        format!("@{}", argfile.display()),
    ]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_in(root, "javac", &args, &[])
}

/// Drops the JVM's `Picked up JAVA_TOOL_OPTIONS` line from tool output.
pub fn clean(text: &str) -> String {
    text.lines()
        .filter(|l| !l.starts_with("Picked up JAVA_TOOL_OPTIONS"))
        .collect::<Vec<_>>()
        .join("\n")
}
