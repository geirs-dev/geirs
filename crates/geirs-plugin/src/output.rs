//! [`Output`]: the virtual file tree, and [`write_output`]: the writer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{GENERATOR_MAJOR, GENERATOR_VERSION, PluginError, Result};

/// Name of the manifest the writer keeps in the output directory.
pub const MANIFEST_FILE: &str = ".geirs-manifest.json";

/// A generated file tree. Paths are relative and `/`-separated; files are
/// kept sorted by path so iteration (and therefore output) is
/// deterministic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    files: BTreeMap<String, String>,
    dependencies: BTreeMap<String, String>,
    declared: BTreeSet<String>,
}

impl Output {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a file. Fails on a duplicate or an unsafe path.
    pub fn add(&mut self, path: impl Into<String>, content: impl Into<String>) -> Result<()> {
        let path = path.into();
        check_path(&path)?;
        if self.files.contains_key(&path) {
            return Err(PluginError::DuplicateFile(path));
        }
        self.files.insert(path, content.into());
        Ok(())
    }

    /// Replaces (or adds) a file.
    pub fn set(&mut self, path: impl Into<String>, content: impl Into<String>) -> Result<()> {
        let path = path.into();
        check_path(&path)?;
        self.files.insert(path, content.into());
        Ok(())
    }

    /// Appends to an existing file (or creates it).
    pub fn append(&mut self, path: &str, content: &str) -> Result<()> {
        check_path(path)?;
        self.files
            .entry(path.to_owned())
            .or_default()
            .push_str(content);
        Ok(())
    }

    pub fn get(&self, path: &str) -> Option<&str> {
        self.files.get(path).map(String::as_str)
    }

    pub fn get_mut(&mut self, path: &str) -> Option<&mut String> {
        self.files.get_mut(path)
    }

    pub fn contains(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// Files sorted by path.
    pub fn files(&self) -> impl Iterator<Item = (&str, &str)> {
        self.files.iter().map(|(p, c)| (p.as_str(), c.as_str()))
    }

    pub fn files_mut(&mut self) -> impl Iterator<Item = (&str, &mut String)> {
        self.files.iter_mut().map(|(p, c)| (p.as_str(), c))
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Records a package dependency the generated code needs. `spec` is in
    /// the language's manifest syntax (Rust: the right-hand side of a
    /// `Cargo.toml` entry, `{ version = "1", features = ["derive"] }`;
    /// Python: a PEP 508 requirement; Go: a module version). The language's
    /// [`emit_project`](crate::LanguagePlugin::emit_project) writes them.
    /// Requiring the same name twice with a different spec is an error.
    pub fn require_dependency(
        &mut self,
        name: impl Into<String>,
        spec: impl Into<String>,
    ) -> Result<()> {
        let name = name.into();
        let spec = spec.into();
        match self.dependencies.get(&name) {
            Some(first) if *first != spec => Err(PluginError::DependencyConflict {
                name,
                first: first.clone(),
                second: spec,
            }),
            _ => {
                self.dependencies.insert(name, spec);
                Ok(())
            }
        }
    }

    /// Dependencies, sorted by name.
    pub fn dependencies(&self) -> &BTreeMap<String, String> {
        &self.dependencies
    }

    /// Records a top-level name the model backend declares in the models'
    /// namespace (a type, a constant, a function), so that a transport
    /// writing into the same namespace avoids it. Only a language whose
    /// client shares that namespace needs it (Go).
    pub fn declare(&mut self, name: impl Into<String>) {
        self.declared.insert(name.into());
    }

    /// The names recorded with [`Output::declare`], sorted.
    pub fn declared(&self) -> &BTreeSet<String> {
        &self.declared
    }
}

fn check_path(path: &str) -> Result<()> {
    let bad = path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path == MANIFEST_FILE
        || path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..");
    if bad {
        Err(PluginError::InvalidPath(path.to_owned()))
    } else {
        Ok(())
    }
}

/// How a language writes a line comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentStyle {
    /// Every header line starts with this prefix and a space (`//`, `#`).
    Line(&'static str),
}

/// The lines of the generated-file header (without comment markers). They
/// name only the major version of geirs, so the header changes only when a
/// major version can change the generated API.
pub fn header_lines() -> [String; 2] {
    [
        format!("Generated by geirs v{GENERATOR_MAJOR}."),
        "Do not edit: changes are overwritten the next time it is generated.".to_owned(),
    ]
}

/// `.geirs-manifest.json`: what the writer generated last time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// `geirs <version>`.
    pub generator: String,
    /// Generated files, relative, sorted.
    pub files: Vec<String>,
}

/// What [`write_output`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteReport {
    /// Files created or changed.
    pub written: Vec<String>,
    /// Files whose content was already identical (left untouched).
    pub unchanged: Vec<String>,
    /// Files listed in the previous manifest and no longer generated.
    pub deleted: Vec<String>,
}

/// Reads the manifest in `dir`, if any. A missing manifest is `Ok(None)`;
/// an unreadable or invalid one is an error (nothing is deleted then).
pub fn read_manifest(dir: &Path) -> std::io::Result<Option<Manifest>> {
    let path = dir.join(MANIFEST_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map(Some).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{}: {e}", path.display()),
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `output` into `dir`:
///
/// 1. writes every file whose content differs from what is on disk;
/// 2. deletes files listed in the previous `.geirs-manifest.json` that are
///    no longer produced (and directories this leaves empty). A file that is
///    not in the previous manifest is **never** deleted, and manifest
///    entries with unsafe paths (absolute, `..`) are ignored;
/// 3. writes the new manifest.
pub fn write_output(dir: &Path, output: &Output) -> std::io::Result<WriteReport> {
    let previous = read_manifest(dir)?;
    std::fs::create_dir_all(dir)?;
    let mut report = WriteReport::default();
    for (rel, content) in output.files() {
        let path = join(dir, rel);
        if std::fs::read(&path).is_ok_and(|old| old == content.as_bytes()) {
            report.unchanged.push(rel.to_owned());
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, content)?;
        report.written.push(rel.to_owned());
    }
    if let Some(previous) = previous {
        for rel in previous.files {
            if output.contains(&rel) || check_path(&rel).is_err() {
                continue;
            }
            let path = join(dir, &rel);
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    report.deleted.push(rel.clone());
                    remove_empty_parents(dir, &path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    let text = manifest_text(output)?;
    let manifest_path = dir.join(MANIFEST_FILE);
    if std::fs::read_to_string(&manifest_path).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(manifest_path, text)?;
    }
    Ok(report)
}

/// How one file on disk differs from what would be generated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDrift {
    /// Generated, but not on disk.
    Missing,
    /// On disk with other content; `line` is the first differing line
    /// (1-based).
    Changed { line: usize },
    /// Listed in the manifest on disk, no longer generated (a `generate`
    /// would delete it).
    Stale,
}

/// What [`check_output`] found. Empty `files` and `manifest_ok` mean the
/// directory is up to date.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckReport {
    /// Drifted files, sorted by path.
    pub files: Vec<(String, FileDrift)>,
    /// Whether `.geirs-manifest.json` on disk is exactly the one
    /// [`write_output`] would write.
    pub manifest_ok: bool,
}

impl CheckReport {
    pub fn is_up_to_date(&self) -> bool {
        self.files.is_empty() && self.manifest_ok
    }
}

/// Compares `output` with what is in `dir`, without writing anything: the
/// read-only twin of [`write_output`]. Files on disk that are neither
/// generated nor in the manifest are ignored (they are the user's).
pub fn check_output(dir: &Path, output: &Output) -> std::io::Result<CheckReport> {
    let previous = read_manifest(dir).ok().flatten();
    let mut files = BTreeMap::new();
    for (rel, content) in output.files() {
        let drift = match std::fs::read(join(dir, rel)) {
            Ok(old) if old == content.as_bytes() => continue,
            Ok(old) => FileDrift::Changed {
                line: first_differing_line(&old, content.as_bytes()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => FileDrift::Missing,
            Err(e) => return Err(e),
        };
        files.insert(rel.to_owned(), drift);
    }
    if let Some(previous) = &previous {
        for rel in &previous.files {
            if output.contains(rel) || check_path(rel).is_err() {
                continue;
            }
            if join(dir, rel).exists() {
                files.insert(rel.clone(), FileDrift::Stale);
            }
        }
    }
    let manifest_ok = std::fs::read_to_string(dir.join(MANIFEST_FILE))
        .is_ok_and(|text| text == manifest_text(output).unwrap_or_default());
    Ok(CheckReport {
        files: files.into_iter().collect(),
        manifest_ok,
    })
}

fn first_differing_line(a: &[u8], b: &[u8]) -> usize {
    let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    1 + a[..same].iter().filter(|c| **c == b'\n').count()
}

fn manifest_text(output: &Output) -> std::io::Result<String> {
    let manifest = Manifest {
        generator: format!("geirs {GENERATOR_VERSION}"),
        files: output.paths().map(str::to_owned).collect(),
    };
    let mut text = serde_json::to_string_pretty(&manifest).map_err(std::io::Error::other)?;
    text.push('\n');
    Ok(text)
}

fn join(dir: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(dir.to_path_buf(), |p, seg| p.join(seg))
}

fn remove_empty_parents(root: &Path, file: &Path) {
    let mut cur = file.parent();
    while let Some(d) = cur {
        if d == root || !d.starts_with(root) {
            break;
        }
        // `remove_dir` only succeeds on an empty directory.
        if std::fs::remove_dir(d).is_err() {
            break;
        }
        cur = d.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("geirs-output-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn rejects_bad_paths() {
        let mut o = Output::new();
        for p in ["", "/abs", "a/../b", "a//b", "./a", "c:\\x", MANIFEST_FILE] {
            assert!(o.add(p, "").is_err(), "{p}");
        }
        o.add("a/b.rs", "x").unwrap();
        assert!(matches!(
            o.add("a/b.rs", "y"),
            Err(PluginError::DuplicateFile(_))
        ));
    }

    #[test]
    fn dependency_conflicts() {
        let mut o = Output::new();
        o.require_dependency("serde", "1").unwrap();
        o.require_dependency("serde", "1").unwrap();
        assert!(o.require_dependency("serde", "2").is_err());
    }

    #[test]
    fn stale_cleanup_keeps_unmanaged_files() {
        let dir = temp("stale");
        let mut first = Output::new();
        first.add("src/a.rs", "a").unwrap();
        first.add("src/old/b.rs", "b").unwrap();
        first.add("keep.txt", "k").unwrap();
        let r = write_output(&dir, &first).unwrap();
        assert_eq!(r.written.len(), 3);
        // A file the user added: not in the manifest, never deleted.
        std::fs::write(dir.join("src/old/user.rs"), "mine").unwrap();
        std::fs::write(dir.join("notes.md"), "mine").unwrap();

        let mut second = Output::new();
        second.add("src/a.rs", "a").unwrap();
        second.add("keep.txt", "changed").unwrap();
        let r = write_output(&dir, &second).unwrap();
        assert_eq!(r.deleted, ["src/old/b.rs"]);
        assert_eq!(r.unchanged, ["src/a.rs"]);
        assert_eq!(r.written, ["keep.txt"]);
        assert!(!dir.join("src/old/b.rs").exists());
        assert!(dir.join("src/old/user.rs").exists(), "user file deleted");
        assert!(dir.join("notes.md").exists());

        // Deleting the last generated file of a directory removes it.
        let mut third = Output::new();
        third.add("keep.txt", "changed").unwrap();
        third.add("src/old/c.rs", "c").unwrap();
        let r = write_output(&dir, &third).unwrap();
        assert_eq!(r.deleted, ["src/a.rs"]);
        assert!(dir.join("src/old/user.rs").exists());
        let mut fourth = Output::new();
        fourth.add("keep.txt", "changed").unwrap();
        std::fs::remove_file(dir.join("src/old/user.rs")).unwrap();
        let r = write_output(&dir, &fourth).unwrap();
        assert_eq!(r.deleted, ["src/old/c.rs"]);
        assert!(!dir.join("src").exists(), "empty directories left behind");
        let m = read_manifest(&dir).unwrap().unwrap();
        assert_eq!(m.files, ["keep.txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tampered_manifest_cannot_escape() {
        let dir = temp("escape");
        std::fs::create_dir_all(&dir).unwrap();
        let outside = dir.with_extension("outside");
        std::fs::write(&outside, "x").unwrap();
        let name = outside.file_name().unwrap().to_str().unwrap().to_owned();
        let m = Manifest {
            generator: "geirs".into(),
            files: vec![format!("../{name}"), outside.display().to_string()],
        };
        std::fs::write(dir.join(MANIFEST_FILE), serde_json::to_string(&m).unwrap()).unwrap();
        write_output(&dir, &Output::new()).unwrap();
        assert!(outside.exists());
        std::fs::remove_file(&outside).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn check_reports_drift_without_writing() {
        let dir = temp("check");
        let mut o = Output::new();
        o.add("a.txt", "one\ntwo\nthree\n").unwrap();
        o.add("sub/b.txt", "b").unwrap();
        let r = check_output(&dir, &o).unwrap();
        assert!(!r.manifest_ok);
        assert_eq!(
            r.files,
            [
                ("a.txt".to_owned(), FileDrift::Missing),
                ("sub/b.txt".to_owned(), FileDrift::Missing)
            ]
        );
        assert!(!dir.exists(), "check wrote something");

        write_output(&dir, &o).unwrap();
        std::fs::write(dir.join("user.txt"), "mine").unwrap();
        assert!(check_output(&dir, &o).unwrap().is_up_to_date());

        std::fs::write(dir.join("a.txt"), "one\nTWO\nthree\n").unwrap();
        std::fs::remove_file(dir.join("sub/b.txt")).unwrap();
        let mut smaller = Output::new();
        smaller.add("a.txt", "one\ntwo\nthree\n").unwrap();
        let r = check_output(&dir, &smaller).unwrap();
        // `sub/b.txt` was deleted by hand: not stale, nothing to delete.
        assert_eq!(
            r.files,
            [("a.txt".to_owned(), FileDrift::Changed { line: 2 })]
        );
        assert!(!r.manifest_ok);
        let r = check_output(&dir, &o).unwrap();
        assert_eq!(
            r.files,
            [
                ("a.txt".to_owned(), FileDrift::Changed { line: 2 }),
                ("sub/b.txt".to_owned(), FileDrift::Missing)
            ]
        );
        assert!(r.manifest_ok);
        write_output(&dir, &o).unwrap();
        let r = check_output(&dir, &smaller).unwrap();
        assert_eq!(r.files, [("sub/b.txt".to_owned(), FileDrift::Stale)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn second_run_is_byte_identical() {
        let dir = temp("identical");
        let mut o = Output::new();
        o.add("x/y.txt", "hello").unwrap();
        write_output(&dir, &o).unwrap();
        let before = std::fs::read(dir.join(MANIFEST_FILE)).unwrap();
        let r = write_output(&dir, &o).unwrap();
        assert!(r.written.is_empty());
        assert_eq!(std::fs::read(dir.join(MANIFEST_FILE)).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
