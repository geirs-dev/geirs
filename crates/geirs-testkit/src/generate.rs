//! Normalizing fixtures, generating targets, output snapshots.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use geirs_config::{Config, Target};
use geirs_core::Ir;
use geirs_normalize::{Options, normalize_path};
use geirs_plugin::{CodecContract, EmitCtx, LanguagePlugin, Output};

use crate::{Fixture, fixtures};

/// The normalizer options of a fixture (its `geirs.toml`, if any).
fn fixture_options(f: &Fixture) -> Options {
    let Some(path) = &f.config else {
        return Options::default();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| Config::parse(&t).ok())
        .map(|c| Options::from_config(&c))
        .unwrap_or_default()
}

/// The IR of a fixture, or `None` when normalization reports errors.
pub fn normalize_fixture(f: &Fixture) -> Option<Ir> {
    let (out, diags) = normalize_path(&f.spec, &fixture_options(f));
    out.filter(|_| !diags.has_errors()).map(|o| o.ir)
}

/// `geirs.toml` text that keeps deprecated operations, for [`spec_ir_with`].
pub const KEEP_DEPRECATED: &str = "[filter]\ndeprecated_operations = \"keep\"\n";

/// The IR of a spec held as text (YAML or JSON), normalized with the
/// default options.
///
/// # Panics
///
/// When the text does not load or normalization reports an error.
pub fn spec_ir(text: &str) -> Ir {
    spec_ir_with(text, "")
}

/// [`spec_ir`] with the `[filter]` and `[names]` of `config`, a
/// `geirs.toml` text (`targets` are ignored), such as [`KEEP_DEPRECATED`].
///
/// # Panics
///
/// As [`spec_ir`], and when `config` does not parse.
pub fn spec_ir_with(text: &str, config: &str) -> Ir {
    let config = Config::parse(config).unwrap_or_else(|e| panic!("bad test config: {e}\n{config}"));
    let loaded = geirs_openapi::load_bytes(text.as_bytes(), None);
    let doc = loaded
        .document
        .unwrap_or_else(|| panic!("spec does not load: {:?}", loaded.diagnostics));
    let out = geirs_normalize::normalize(&doc, &Options::from_config(&config));
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
    out.ir
}

/// Whether the specs that use streaming responses
/// (`event_stream_response` / `json_lines_response`) are included in a
/// fixture or scenario listing.
///
/// Per-language tests that build a transport client from every fixture use
/// [`usable_fixtures`] (= [`Streaming::Skip`]) until that transport lists
/// the streaming features in `supports()`; then they switch to
/// [`usable_fixtures_with`]`(`[`Streaming::Include`]`)` and
/// [`crate::scenario::load_runnable`] with the same value, and their
/// conformance runner collects the stream into `events` / `lines`
/// (`docs/conformance.md` §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Streaming {
    Skip,
    Include,
}

/// `true` when the IR has a streaming response (a transport must list
/// `event_stream_response` or `json_lines_response`).
fn is_streaming(ir: &Ir) -> bool {
    let features = ir.features();
    features.contains(geirs_core::Feature::EventStreamResponse)
        || features.contains(geirs_core::Feature::JsonLinesResponse)
}

/// `true` when the fixture named `spec` uses streaming responses.
pub(crate) fn spec_uses_streaming(spec: &str) -> bool {
    fixtures()
        .iter()
        .find(|f| f.name == spec)
        .and_then(normalize_fixture)
        .is_some_and(|ir| is_streaming(&ir))
}

/// Every fixture whose normalization has no errors (so every fixture
/// outside `errors/`), with its IR. Acme included. Sorted by name. Specs
/// with streaming responses are left out ([`Streaming::Skip`]): no transport
/// supports them yet; see [`usable_fixtures_with`].
pub fn usable_fixtures() -> Vec<(Fixture, Ir)> {
    usable_fixtures_with(Streaming::Skip)
}

/// [`usable_fixtures`], with or without the streaming specs.
pub fn usable_fixtures_with(streaming: Streaming) -> Vec<(Fixture, Ir)> {
    fixtures()
        .into_iter()
        .filter(|f| !f.name.starts_with("errors/"))
        .filter_map(|f| normalize_fixture(&f).map(|ir| (f, ir)))
        .filter(|(_, ir)| streaming == Streaming::Include || !is_streaming(ir))
        .collect()
}

/// A `[[targets]]` entry built in code. `options` is a TOML table body
/// (`"crate = \"x\"\nvalidation = \"on\""`); `out` is unused by
/// [`geirs_plugin::generate`].
pub fn target(language: &str, models: &str, transport: &str, options: &str) -> Target {
    target_with_extensions(language, models, transport, "", options)
}

/// [`target`] with extensions enabled. `extensions` is the body of the
/// `[targets.extensions]` table: one `[targets.extensions.<id>]` table per
/// extension (`"[targets.extensions.tanstack-query]\nframework = \"vue\""`).
pub fn target_with_extensions(
    language: &str,
    models: &str,
    transport: &str,
    extensions: &str,
    options: &str,
) -> Target {
    let text = format!(
        "[[targets]]\nlanguage = {language:?}\nmodels = {models:?}\ntransport = {transport:?}\nout = \"out\"\n[targets.options]\n{options}\n{extensions}\n"
    );
    match Config::parse(&text) {
        Ok(mut c) if !c.targets.is_empty() => c.targets.remove(0),
        Ok(_) => panic!("no target parsed"),
        Err(e) => panic!("bad test target options: {e}\n{text}"),
    }
}

/// A crate/package/module name derived from a fixture name, safe in every
/// language: `nullable-matrix/openapi-3.0` → `fx-nullable-matrix-openapi-3-0`
/// (callers adjust separators to their language).
pub fn package_name(f: &Fixture) -> String {
    let mut s = String::from("fx-");
    for c in f.name.chars() {
        s.push(if c.is_ascii_alphanumeric() {
            c.to_ascii_lowercase()
        } else {
            '-'
        });
    }
    s
}

/// The text of an output snapshot: every file, sorted by path, each
/// preceded by a `=== <path> ===` line.
pub fn tree_snapshot(output: &Output) -> String {
    let mut s = String::new();
    for (path, content) in output.files() {
        s.push_str("=== ");
        s.push_str(path);
        s.push_str(" ===\n");
        s.push_str(content);
        if !content.ends_with('\n') {
            s.push('\n');
        }
    }
    s
}

/// The insta settings of a language crate's output snapshots: the
/// `snapshots` directory beside the test file, and no module prefix in the
/// snapshot name.
pub fn snapshot_settings() -> insta::Settings {
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_path("snapshots");
    settings.set_prepend_module_to_snapshot(false);
    settings
}

/// The fixtures of `all` whose spec has operations (what a transport
/// snapshot covers).
pub fn with_operations(all: Vec<(Fixture, Ir)>) -> Vec<(Fixture, Ir)> {
    all.into_iter()
        .filter(|(_, ir)| !ir.operations.is_empty())
        .collect()
}

/// Runs `snapshot` on each of `fixtures` under [`snapshot_settings`]: the
/// output-snapshot loop of every language crate. `snapshot` generates and
/// calls `insta::assert_snapshot!` itself, so the snapshot files stay
/// beside the test file and keep their recorded expression.
///
/// # Panics
///
/// When `fixtures` has fewer than `min` entries or lacks Acme, so a broken
/// fixture listing cannot pass with too few snapshots.
pub fn snapshot_fixtures(
    fixtures: &[(Fixture, Ir)],
    min: usize,
    mut snapshot: impl FnMut(&Fixture, &Ir),
) {
    assert!(
        fixtures.len() >= min,
        "only {} fixtures, expected at least {min}",
        fixtures.len()
    );
    assert!(
        fixtures.iter().any(|(f, _)| f.name == "acme"),
        "Acme is missing from the fixtures"
    );
    snapshot_settings().bind(|| {
        for (f, ir) in fixtures {
            snapshot(f, ir);
        }
    });
}

/// Calls `f` with the `EmitCtx` that generation would build for `target`,
/// and its `CodecContract`: what a codec test checks snippets against.
pub fn with_codec<R>(
    language: &dyn LanguagePlugin,
    ir: &Ir,
    target: &Target,
    f: impl FnOnce(&EmitCtx, &dyn CodecContract) -> R,
) -> R {
    geirs_plugin::with_emit_ctx(language, ir, target, |cx| f(cx, cx.codec()))
}

/// Writes a tree as-is (no manifest), replacing `dir`.
pub fn write_tree(dir: &Path, output: &Output) -> std::io::Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    for (path, content) in output.files() {
        let p = path.split('/').fold(dir.to_path_buf(), |p, s| p.join(s));
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(p, content)?;
    }
    Ok(())
}

/// A fresh scratch directory for a test, outside the repository (so cargo
/// does not take generated crates for members of this workspace):
/// `<tmp>/geirs-testkit/<name>`.
pub fn scratch_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join("geirs-testkit").join(name);
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Directory names a build tool owns inside a [`Scratch`]: [`Scratch::prune`]
/// never enters them, so their caches survive between runs.
const TOOL_DIRS: &[&str] = &[".build", ".gradle", "build", "target", "node_modules"];

/// A scratch directory kept between runs (`<tmp>/geirs-testkit/<name>`), so
/// build tools reuse their output (SwiftPM `.build`, Gradle `build/`, cargo
/// fingerprints).
///
/// Every write goes through [`Scratch::write`] or [`Scratch::write_tree`],
/// which leave a file untouched when its content is unchanged: mtime-based
/// tools then see no change. Call [`Scratch::prune`] after the last write
/// and before running a tool: it deletes every file this run did not
/// write, outside [`TOOL_DIRS`], so a removed fixture's files are never
/// built.
#[derive(Debug)]
pub struct Scratch {
    root: PathBuf,
    written: BTreeSet<PathBuf>,
}

impl Scratch {
    pub fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join("geirs-testkit").join(name);
        let _ = std::fs::create_dir_all(&root);
        Scratch {
            root,
            written: BTreeSet::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Writes `content` at `rel` (a `/`-separated path under the root).
    pub fn write(&mut self, rel: &str, content: impl AsRef<[u8]>) -> std::io::Result<PathBuf> {
        let p = rel.split('/').fold(self.root.clone(), |p, s| p.join(s));
        write_if_changed(&p, content.as_ref())?;
        self.written.insert(p.clone());
        Ok(p)
    }

    /// Writes every file of `output` under `rel`.
    pub fn write_tree(&mut self, rel: &str, output: &Output) -> std::io::Result<PathBuf> {
        for (path, content) in output.files() {
            self.write(&format!("{rel}/{path}"), content)?;
        }
        Ok(rel.split('/').fold(self.root.clone(), |p, s| p.join(s)))
    }

    /// Deletes every file not written since [`Scratch::new`], and the
    /// directories left empty, outside [`TOOL_DIRS`].
    pub fn prune(&self) -> std::io::Result<()> {
        prune_dir(&self.root, &self.written).map(|_| ())
    }
}

/// Removes unwritten files under `dir`; returns whether `dir` is now empty.
fn prune_dir(dir: &Path, written: &BTreeSet<PathBuf>) -> std::io::Result<bool> {
    let mut empty = true;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let tool = entry
            .file_name()
            .to_str()
            .is_some_and(|n| TOOL_DIRS.contains(&n));
        if tool {
            empty = false;
        } else if entry.file_type()?.is_dir() {
            if !prune_dir(&path, written)? {
                empty = false;
            } else {
                std::fs::remove_dir(&path)?;
            }
        } else if written.contains(&path) {
            empty = false;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(empty)
}

fn write_if_changed(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|old| old == content) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, content)
}

/// A cargo target directory shared by compile checks across runs
/// (`<workspace>/target/geirs-check`), so dependencies build once.
pub fn shared_target_dir() -> PathBuf {
    crate::workspace_root().join("target").join("geirs-check")
}

#[cfg(test)]
mod tests {
    use super::Scratch;

    fn mtime(p: &std::path::Path) -> std::time::SystemTime {
        std::fs::metadata(p).unwrap().modified().unwrap()
    }

    #[test]
    fn scratch_writes_only_changes_and_prunes_stale_files() {
        let name = format!("scratch-unit-{}", std::process::id());
        let mut first = Scratch::new(&name);
        let a = first.write("pkg/a.txt", "one").unwrap();
        first.write("old/dir/stale.txt", "x").unwrap();
        first.write("build/cache.bin", "keep").unwrap();
        let before = mtime(&a);

        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut second = Scratch::new(&name);
        second.write("pkg/a.txt", "one").unwrap();
        assert_eq!(mtime(&a), before, "unchanged write keeps the mtime");
        second.write("pkg/a.txt", "two").unwrap();
        assert!(mtime(&a) > before, "changed write updates the mtime");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "two");

        second.prune().unwrap();
        let root = second.path();
        assert!(a.exists());
        assert!(!root.join("old/dir/stale.txt").exists());
        assert!(!root.join("old").exists(), "emptied directories go");
        assert!(root.join("build/cache.bin").exists(), "tool dirs stay");
        std::fs::remove_dir_all(root).unwrap();
    }
}
