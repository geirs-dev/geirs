//! The `aiohttp` transport (stage 06): output snapshots, determinism and
//! registry checks. The linters, the conformance corpus and the per-call
//! behavior (`aiohttp.py`) run in `toolchain.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::Ir;
use geirs_plugin::TransportBackend;
use geirs_testkit::generate::{Streaming, snapshot_settings, target, usable_fixtures_with};
use geirs_testkit::toolchain::RUFF;

// -- output --------------------------------------------------------------------

fn client_of(ir: &Ir, models: &str) -> geirs_plugin::Generated {
    let t = target("python", models, "aiohttp", "package = \"pkg\"");
    geirs_plugin::generate(ir, &t, &geirs_registry::registry()).unwrap_or_else(|e| panic!("{e:#?}"))
}

#[test]
fn output_snapshots() {
    if !RUFF.ensure("python aiohttp output snapshots") {
        return;
    }
    let settings = snapshot_settings();
    let wanted = [
        "acme",
        "security-schemes",
        "client-shapes",
        "streaming",
        "streaming-3.0",
    ];
    settings.bind(|| {
        for (f, ir) in usable_fixtures_with(Streaming::Include) {
            if !wanted.contains(&f.name.as_str()) {
                continue;
            }
            let g = client_of(&ir, "pydantic2");
            assert!(g.diagnostics.is_empty(), "{}: {:?}", f.name, g.diagnostics);
            let mut text = String::new();
            for path in [
                "pyproject.toml",
                "src/pkg/client.py",
                "src/pkg/_transport_runtime.py",
            ] {
                text.push_str(&format!(
                    "=== {path} ===\n{}\n",
                    g.output.get(path).unwrap()
                ));
            }
            insta::assert_snapshot!(
                format!("{}-aiohttp", geirs_testkit::snapshot_name(&f)),
                text
            );
        }
    });
}

#[test]
fn deterministic_and_codec_agnostic() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        if ir.operations.is_empty() {
            continue;
        }
        let a = client_of(&ir, "pydantic2");
        let b = client_of(&ir, "pydantic2");
        assert!(a.output == b.output, "{} is not deterministic", f.name);
    }
    // The templates never name a model backend; the project depends on aiohttp.
    for t in geirs_lang_python::transports::aiohttp::AiohttpBackend.templates() {
        assert!(!t.source.contains("pydantic"), "{}", t.name);
        assert!(
            !t.source
                .replace("_transport_runtime", "")
                .contains("_model_runtime"),
            "{}",
            t.name
        );
    }
    let (_, ir) = usable_fixtures_with(Streaming::Include)
        .into_iter()
        .find(|(f, _)| f.name == "security-schemes")
        .unwrap();
    let pyproject = client_of(&ir, "dataclasses")
        .output
        .get("pyproject.toml")
        .unwrap()
        .to_owned();
    assert!(pyproject.contains("aiohttp>=3.10,<4"), "{pyproject}");
    assert!(!pyproject.contains("httpx2"), "{pyproject}");
}

// -- registry ----------------------------------------------------------------

#[test]
fn the_registry_lists_aiohttp() {
    let report = geirs_registry::report(&geirs_registry::registry());
    let python = report.languages.iter().find(|l| l.id == "python").unwrap();
    let ids: Vec<&str> = python.transports.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["httpx2", "aiohttp", "none"]);
}
