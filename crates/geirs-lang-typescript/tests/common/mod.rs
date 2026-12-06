//! Shared helpers of the TypeScript checks: the pinned tools (installed
//! once per machine from `tests/node/package-lock.json` with `npm ci`),
//! generating packages, and an `EmitCtx` for runner generators.
//!
//! Everything lives under `<TMPDIR>/geirs-testkit/`: the tools in
//! `ts-tools/` (kept between runs, reinstalled when the lockfile changes),
//! the npm cache in `ts-npm-cache/`, scratch packages in `ts-*` scratch
//! directories. Keep `TMPDIR` private per checkout.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use geirs_config::Target;
use geirs_core::Ir;
use geirs_plugin::{EmitCtx, Output};
use geirs_testkit::toolchain::{CommandOutput, run_in, run_ok};

const PACKAGE_JSON: &str = include_str!("../node/package.json");
const LOCKFILE: &str = include_str!("../node/package-lock.json");

static TOOLS: OnceLock<PathBuf> = OnceLock::new();

/// The `node_modules` of the pinned tools, installed on first use (the
/// lanes of a test run share one install). Node and npm must be present.
pub fn tools() -> PathBuf {
    TOOLS.get_or_init(install).clone()
}

fn fingerprint() -> String {
    // A cheap, stable fingerprint of the manifest and the lockfile.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in PACKAGE_JSON.bytes().chain(LOCKFILE.bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn install() -> PathBuf {
    let base = std::env::temp_dir().join("geirs-testkit");
    let dir = base.join("ts-tools");
    let marker = dir.join(".geirs-installed");
    let want = fingerprint();
    let modules = dir.join("node_modules");
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(want.as_str())
        && modules.join(".bin").join("tsc").exists()
    {
        return modules;
    }
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("package.json"), PACKAGE_JSON).unwrap();
    std::fs::write(dir.join("package-lock.json"), LOCKFILE).unwrap();
    let cache = base.join("ts-npm-cache");
    run_ok(
        &dir,
        "npm",
        &[
            "ci",
            "--no-audit",
            "--no-fund",
            "--loglevel=error",
            "--cache",
            cache.to_str().unwrap(),
        ],
        &[],
    );
    std::fs::write(&marker, want).unwrap();
    modules
}

/// `node_modules/.bin/<name>`.
pub fn bin(modules: &Path, name: &str) -> String {
    modules
        .join(".bin")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// Makes `root/node_modules` point at the tools, so packages and runners
/// under `root` resolve `typescript-eslint` and friends.
pub fn link_tools(root: &Path, modules: &Path) {
    let link = root.join("node_modules");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink(modules, &link).unwrap();
    #[cfg(not(unix))]
    panic!("the TypeScript checks need symlinks (unix)");
}

/// Runs compiled `node:test` files (paths relative to `dir`) with the TAP
/// reporter; `Err` carries the output when the run fails.
///
/// The files run **in this one process**: a generated entry module imports
/// each of them and `node` runs it without `--test`. `node --test` would
/// run every file in a child process and decode the child's V8-serialized
/// report stream, and Node 22's decoder can lose its place at a pipe chunk
/// boundary (a chunk ending in the header's first byte while a short head
/// is buffered), after which `FileTest#drainRawBuffer` spins forever at
/// 100 % CPU without reaping the child: the test hangs, rarely, more often
/// with large reports (the Zod round-trip runners). The TAP summary lines
/// (`# pass`, `# fail`) are the same.
pub fn run_node_tests(dir: &Path, files: &[&str]) -> Result<CommandOutput, String> {
    let entry = "geirs-node-tests.mjs";
    let imports: String = files
        .iter()
        .map(|f| format!("import {:?};\n", format!("./{f}")))
        .collect();
    std::fs::write(dir.join(entry), imports).unwrap();
    let out = run_in(dir, "node", &["--test-reporter=tap", entry], &[]);
    if out.success {
        Ok(out)
    } else {
        Err(format!(
            "`{}` failed (in {}):\n{}\n{}",
            out.command,
            dir.display(),
            tail(&out.stdout, 120),
            out.stderr
        ))
    }
}

/// The last `# <key> N` count of a TAP report (`# pass `, `# fail `).
pub fn tap_count(stdout: &str, key: &str) -> Option<usize> {
    stdout
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|n| n.trim().parse().ok())
}

/// The last `n` lines of `s`.
pub fn tail(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].join("\n")
}

/// A TypeScript target; `options` are extra `[targets.options]` lines.
pub fn ts_target(transport: &str, package: &str, options: &str) -> Target {
    models_target("plain", transport, package, options)
}

/// A TypeScript target with extensions: `extensions` holds their
/// `[targets.extensions.<id>]` tables.
pub fn ts_target_ext(transport: &str, package: &str, extensions: &str, options: &str) -> Target {
    geirs_testkit::generate::target_with_extensions(
        "typescript",
        "plain",
        transport,
        extensions,
        &format!("package = \"{package}\"\n{options}"),
    )
}

/// A TypeScript target with the `models` backend (`plain`, `zod`,
/// `valibot`).
pub fn models_target(models: &str, transport: &str, package: &str, options: &str) -> Target {
    geirs_testkit::generate::target(
        "typescript",
        models,
        transport,
        &format!("package = \"{package}\"\n{options}"),
    )
}

/// Generates a target; panics on errors and on diagnostics other than the
/// expected ones (the formatter is not on `PATH` in tests).
pub fn generate(ir: &Ir, target: &Target) -> Output {
    let registry = geirs_registry::registry();
    let generated = geirs_plugin::generate(ir, target, &registry)
        .unwrap_or_else(|e| panic!("{}: {e:?}", target.language));
    for d in generated.diagnostics.iter() {
        assert!(
            matches!(
                d.code.as_str(),
                "W-FORMATTER-MISSING" | "W-SPEC-IGNORED" | "W-VALIDATION-UNSUPPORTED"
            ),
            "unexpected diagnostic: {d:?}"
        );
    }
    generated.output
}

/// Calls `f` with an `EmitCtx` for `target` (what generator helpers such
/// as the runner harnesses need).
pub fn with_ctx<R>(ir: &Ir, target: &Target, f: impl FnOnce(&EmitCtx) -> R) -> R {
    geirs_plugin::with_emit_ctx(&geirs_lang_typescript::TYPESCRIPT, ir, target, f)
}

/// The compiler options of the generated `tsconfig.json`, for a combined
/// program over many packages (no `rootDir`/`outDir`).
pub fn combined_tsconfig(include: &[&str], extra: &str) -> String {
    tsconfig(include, extra, true)
}

/// The same options for a program that also holds test runners (generated
/// helpers they may not use are not errors there).
pub fn runner_tsconfig(include: &[&str], extra: &str) -> String {
    tsconfig(include, extra, false)
}

fn tsconfig(include: &[&str], extra: &str, unused: bool) -> String {
    format!(
        r#"{{
  "compilerOptions": {{
    "target": "ES2022",
    "lib": ["ES2022", "DOM"],
    "module": "NodeNext",
    "moduleResolution": "NodeNext",
    "strict": true,
    "noUncheckedIndexedAccess": true,
    "exactOptionalPropertyTypes": true,
    "verbatimModuleSyntax": true,
    "isolatedModules": true,
    "noImplicitOverride": true,
    "noImplicitReturns": true,
    "noFallthroughCasesInSwitch": true,
    "noUnusedLocals": {unused},
    "noUnusedParameters": {unused},
    "forceConsistentCasingInFileNames": true,
    "skipLibCheck": true,
    {extra}
  }},
  "include": [{}]
}}
"#,
        include
            .iter()
            .map(|i| format!("{i:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}
