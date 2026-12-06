//! Test helpers shared by the workspace.
//!
//! | Module | What |
//! |---|---|
//! | (root) | fixture discovery, the IR snapshot format |
//! | [`conformance`] | the runner summary line, and a scenario file without its skipped scenarios |
//! | [`generate`] | normalize a fixture, generate a target, output (tree) snapshots |
//! | [`matrix`] | the option matrix of a language's checks: pairwise option sets, and which fixture builds with which set |
//! | [`toolchain`] | opt a language's toolchain checks in (`GEIRS_TOOLCHAIN_TESTS[_<LANG>]`); detect a toolchain, skip or fail per `GEIRS_REQUIRE_TOOLCHAINS`; run check commands |
//! | [`roundtrip`] | the language-neutral round-trip case format and its generator |
//! | [`session`] | one toolchain check session per language: generate once, build once, run every phase |
//! | [`scenario`] | the conformance scenario format (`conformance/scenarios/*.yaml`) |
//! | [`views`] | the view-schema check: a template and its view agree on top-level keys, then render |
//!
//! # Fixture layout
//!
//! `fixtures/specs/<name>/openapi*.{yaml,yml,json}`: one directory per
//! feature, holding one or more specs and an optional `geirs.toml` whose
//! `[filter]`/`[names]` apply to every spec in the directory. Error
//! fixtures live under `fixtures/specs/errors/<name>/`. An optional
//! `cases.json` adds authored round-trip cases to the `openapi.*` spec
//! ([`roundtrip::authored_cases`]).
//!
//! # Snapshot format
//!
//! [`ir_snapshot`] renders `{"diagnostics": [...], "ir": {...}}` as pretty
//! JSON; `ir` is `null` when there are errors (the IR must not be used
//! then). Snapshot names come from [`snapshot_name`].

#![forbid(unsafe_code)]

pub mod conformance;
pub mod generate;
pub mod matrix;
pub mod mock;
pub mod roundtrip;
pub mod scenario;
pub mod session;
pub mod toolchain;
pub mod views;

use std::path::{Path, PathBuf};

use geirs_core::{Diagnostics, Ir};
use serde::Serialize;

/// The workspace root.
pub fn workspace_root() -> PathBuf {
    // This crate lives at <root>/crates/geirs-testkit.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `fixtures/specs`.
pub fn fixtures_dir() -> PathBuf {
    workspace_root().join("fixtures").join("specs")
}

/// Path of the pinned Acme spec.
pub fn acme_spec() -> PathBuf {
    fixtures_dir().join("acme").join("openapi.json")
}

/// One fixture spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    /// Path of the spec file.
    pub spec: PathBuf,
    /// `geirs.toml` in the same directory, if any.
    pub config: Option<PathBuf>,
    /// Authored round-trip cases, `cases.json` in the same directory, for
    /// the spec named `openapi.*` only ([`roundtrip::authored_cases`]).
    pub cases: Option<PathBuf>,
    /// Stable name: the directory relative to `fixtures/specs` (with `/`),
    /// plus the file stem when it is not `openapi` (`nullable-matrix/openapi-3.0`).
    pub name: String,
}

/// Every fixture spec under `fixtures/specs`, sorted by name. Includes Acme.
pub fn fixtures() -> Vec<Fixture> {
    let root = fixtures_dir();
    let mut out = Vec::new();
    collect(&root, &root, &mut out);
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<Fixture>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(root, &path, out);
            continue;
        }
        let file = path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or_default();
        let is_spec = file.starts_with("openapi")
            && [".yaml", ".yml", ".json"]
                .iter()
                .any(|ext| file.ends_with(ext));
        if !is_spec {
            continue;
        }
        let rel_dir = dir
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let name = if stem == "openapi" {
            rel_dir
        } else {
            format!("{rel_dir}/{stem}")
        };
        let config = dir.join("geirs.toml");
        let cases = dir.join("cases.json");
        out.push(Fixture {
            spec: path.clone(),
            config: config.is_file().then_some(config),
            cases: (stem == "openapi" && cases.is_file()).then_some(cases),
            name,
        });
    }
}

/// The IR of the fixture named `name` (`nullable-matrix`, `acme`), or
/// `None` if it does not exist or has errors.
pub fn normalize_fixture_by_name(name: &str) -> Option<Ir> {
    fixtures()
        .into_iter()
        .find(|f| f.name == name)
        .and_then(|f| generate::normalize_fixture(&f))
}

/// Snapshot file name for a fixture (`errors/ref-outside-spec` → `errors__ref-outside-spec`).
pub fn snapshot_name(fixture: &Fixture) -> String {
    fixture.name.replace('/', "__")
}

#[derive(Serialize)]
struct Snapshot<'a> {
    diagnostics: &'a Diagnostics,
    ir: Option<&'a Ir>,
    /// `Ir::features()`, shown beside the IR (the IR stores no copy).
    #[serde(skip_serializing_if = "Option::is_none")]
    features: Option<geirs_core::FeatureSet>,
}

/// The snapshot text of a normalization result: the diagnostics, the IR and
/// the features it uses. The IR and the features are omitted when there are
/// errors.
pub fn ir_snapshot(ir: Option<&Ir>, diagnostics: &Diagnostics) -> String {
    let ir = ir.filter(|_| !diagnostics.has_errors());
    let features = ir.map(Ir::features);
    serde_json::to_string_pretty(&Snapshot {
        diagnostics,
        ir,
        features,
    })
    .unwrap_or_default()
}

/// Extracts the body of an insta snapshot file (after its `---` header).
pub fn snapshot_body(text: &str) -> &str {
    match text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
    {
        Some((_, body)) => body,
        None => text,
    }
}
