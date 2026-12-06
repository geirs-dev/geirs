//! The site's playground (`site/playground.md`) shows what every target
//! generates from `fixtures/specs/playground/openapi.yaml`. The output is
//! precomputed here, since generation runs external formatters, into
//! `site/playground/data/`: one `<lang>.<models>.<transport>.json` per
//! selection, `{"files": [{"path", "content"}]}`, and an `index.json` with
//! the spec and the plugins. This test fails when the committed data is
//! stale; `GEIRS_UPDATE_PLAYGROUND=1` rewrites it:
//!
//! ```text
//! GEIRS_UPDATE_PLAYGROUND=1 cargo test -p geirs --test playground
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::collections::BTreeMap;
use std::path::PathBuf;

use geirs_core::diag::codes;
use geirs_testkit::toolchain::{GO, RUFF, Toolchain};
use serde_json::{Value, json};

const SPEC: &str = "playground";

const RUSTFMT: Toolchain = Toolchain {
    name: "rustfmt",
    program: "rustfmt",
    probe_args: &["--version"],
};

/// The formatter a language's output goes through, when the generator does
/// not already write the formatted text (TypeScript writes Biome's layout
/// itself; Swift, Kotlin and Java have no formatter pass).
fn formatter(language: &str) -> Option<Toolchain> {
    match language {
        "rust" => Some(RUSTFMT),
        "python" => Some(RUFF),
        // gofmt ships with Go and has no `--version`.
        "go" => Some(GO),
        _ => None,
    }
}

/// The options a language requires; the others keep their defaults (names
/// derived from the spec title).
fn options(language: &str) -> &'static str {
    match language {
        "go" => "module = \"example.com/petstore\"",
        "python" => "package = \"petstore\"",
        "typescript" => "package = \"petstore\"",
        _ => "",
    }
}

/// An id and the first line of its description.
fn brief(id: &str, description: &str) -> Value {
    json!({"id": id, "description": description.lines().next().unwrap_or_default()})
}

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../site/playground/data")
}

fn to_json(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).unwrap();
    s.push('\n');
    s
}

/// The files to write, by name, and the languages skipped for a missing
/// formatter.
fn render() -> (BTreeMap<String, String>, Vec<String>) {
    let fixture = geirs_testkit::fixtures()
        .into_iter()
        .find(|f| f.name == SPEC)
        .expect("fixtures/specs/playground");
    let ir = geirs_testkit::generate::normalize_fixture(&fixture).expect("the spec normalizes");
    let spec = std::fs::read_to_string(&fixture.spec).unwrap();
    let registry = geirs_registry::registry();
    let mut files = BTreeMap::new();
    let mut skipped = Vec::new();
    for sel in geirs_registry::all_selections(&registry) {
        let lang = sel.language.id();
        if skipped.iter().any(|s| s == lang) {
            continue;
        }
        if let Some(tool) = formatter(lang)
            && !tool.ensure(&format!("playground data for {lang}"))
        {
            skipped.push(lang.to_owned());
            continue;
        }
        let transport = sel
            .transport
            .map_or(geirs_plugin::TRANSPORT_NONE, |t| t.id());
        let target =
            geirs_testkit::generate::target(lang, sel.model.id(), transport, options(lang));
        let generated = geirs_plugin::generate(&ir, &target, &registry)
            .unwrap_or_else(|e| panic!("{sel:?}: {e}"));
        let diags = &generated.diagnostics;
        assert!(!diags.has_errors(), "{sel:?}: {diags:?}");
        if formatter(lang).is_some() {
            assert!(
                !diags.iter().any(|d| d.code == codes::W_FORMATTER_FAILED),
                "{sel:?}: {diags:?}"
            );
        }
        let entries: Vec<Value> = generated
            .output
            .files()
            .map(|(path, content)| json!({"path": path, "content": content}))
            .collect();
        files.insert(
            format!("{lang}.{}.{transport}.json", sel.model.id()),
            to_json(&json!({"files": entries})),
        );
    }
    let report = geirs_registry::report(&registry);
    let languages: Vec<Value> = report
        .languages
        .iter()
        .map(|l| {
            json!({
                "id": l.id,
                "description": l.description.lines().next().unwrap_or_default(),
                "models": l.models.iter().map(|m| brief(&m.id, &m.description)).collect::<Vec<_>>(),
                "transports": l.transports.iter().map(|t| brief(&t.id, &t.description)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let index = json!({
        "generator": report.generator,
        "spec": {"path": "openapi.yaml", "content": spec},
        "languages": languages,
    });
    files.insert("index.json".to_owned(), to_json(&index));
    (files, skipped)
}

/// The language of a data file name (`rust.serde.none.json` → `rust`).
fn language_of(name: &str) -> &str {
    name.split('.').next().unwrap_or_default()
}

#[test]
fn playground_data_is_up_to_date() {
    let (expected, skipped) = render();
    let dir = data_dir();
    let is_skipped = |name: &str| skipped.iter().any(|s| s == language_of(name));
    let committed: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|n| n.ends_with(".json"))
                .collect()
        })
        .unwrap_or_default();
    if std::env::var_os("GEIRS_UPDATE_PLAYGROUND").is_some_and(|v| v == "1") {
        std::fs::create_dir_all(&dir).unwrap();
        for name in committed
            .iter()
            .filter(|n| !expected.contains_key(*n) && !is_skipped(n))
        {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        for (name, text) in &expected {
            std::fs::write(dir.join(name), text).unwrap();
        }
        return;
    }
    let mut stale: Vec<&str> = expected
        .iter()
        .filter(|(name, text)| std::fs::read_to_string(dir.join(name)).ok().as_ref() != Some(*text))
        .map(|(name, _)| name.as_str())
        .collect();
    stale.extend(
        committed
            .iter()
            .filter(|n| !expected.contains_key(*n) && !is_skipped(n))
            .map(String::as_str),
    );
    assert!(
        stale.is_empty(),
        "site/playground/data is stale ({}); regenerate it with\n  \
         GEIRS_UPDATE_PLAYGROUND=1 cargo test -p geirs --test playground",
        stale.join(", ")
    );
}
