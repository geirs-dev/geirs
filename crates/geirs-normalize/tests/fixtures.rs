//! Every fixture spec under `fixtures/specs` (Acme included):
//! IR/diagnostics snapshot, determinism, and validity against the IR JSON
//! Schema. Error fixtures must raise the error their directory is named
//! after; other fixtures must raise none.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_config::Config;
use geirs_normalize::{Options, normalize_path};
use geirs_testkit::{Fixture, fixtures, ir_snapshot, snapshot_name};

fn options(f: &Fixture) -> Options {
    match &f.config {
        Some(path) => {
            let text = std::fs::read_to_string(path).unwrap();
            let config = Config::parse(&text).unwrap();
            config.validate().unwrap();
            Options::from_config(&config)
        }
        None => Options::default(),
    }
}

fn run(f: &Fixture) -> (String, Option<serde_json::Value>, geirs_core::Diagnostics) {
    let (out, diags) = normalize_path(&f.spec, &options(f));
    let text = ir_snapshot(out.as_ref().map(|o| &o.ir), &diags);
    let ir = out.map(|o| serde_json::to_value(&o.ir).unwrap());
    (text, ir, diags)
}

#[test]
fn there_are_fixtures() {
    let all = fixtures();
    assert!(all.len() > 40, "found only {} fixtures", all.len());
    assert!(all.iter().any(|f| f.name == "acme"));
}

#[test]
fn ir_snapshots() {
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_path("snapshots");
    settings.set_prepend_module_to_snapshot(false);
    settings.bind(|| {
        for f in fixtures() {
            let (text, _, _) = run(&f);
            insta::assert_snapshot!(snapshot_name(&f), text);
        }
    });
}

#[test]
fn deterministic() {
    for f in fixtures() {
        let (a, _, _) = run(&f);
        let (b, _, _) = run(&f);
        assert!(a == b, "{} is not deterministic", f.name);
    }
}

#[test]
fn errors_match_their_fixture() {
    for f in fixtures() {
        let (_, _, diags) = run(&f);
        if let Some(rest) = f.name.strip_prefix("errors/") {
            let code = format!("E-{}", rest.to_uppercase());
            assert!(
                diags.iter().any(|d| d.code == code),
                "{} should raise {code}; got {:?}",
                f.name,
                diags.iter().map(|d| &d.code).collect::<Vec<_>>()
            );
        } else {
            assert!(!diags.has_errors(), "{} has errors: {diags:#?}", f.name);
        }
    }
}

#[test]
fn ir_matches_its_json_schema() {
    let schema = serde_json::to_value(geirs_core::ir_json_schema()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    for f in fixtures() {
        let (_, ir, _) = run(&f);
        let Some(ir) = ir else { continue };
        let errors: Vec<String> = validator
            .iter_errors(&ir)
            .map(|e| format!("{} at {}", e, e.instance_path()))
            .collect();
        assert!(errors.is_empty(), "{}: {errors:#?}", f.name);
    }
}

/// The IR derives `Deserialize` for whoever reads `geirs ir dump`: reading
/// the JSON back gives the same IR.
#[test]
fn ir_json_reads_back() {
    for f in fixtures() {
        let (out, _) = normalize_path(&f.spec, &options(&f));
        let Some(out) = out else { continue };
        let json = serde_json::to_string(&out.ir).unwrap();
        let back: geirs_core::Ir = serde_json::from_str(&json)
            .unwrap_or_else(|e| panic!("{}: the IR JSON does not read back: {e}", f.name));
        assert!(back == out.ir, "{}: the IR changes through JSON", f.name);
    }
}

#[test]
fn every_diagnostic_code_has_a_fixture() {
    let mut seen = std::collections::BTreeSet::new();
    for f in fixtures() {
        let (_, _, diags) = run(&f);
        seen.extend(diags.iter().map(|d| d.code.clone()));
    }
    // E-IO has no file to point at (CLI test); E-IR-INVALID is a bug detector;
    // Generate-layer codes come from the plugin layer (geirs-plugin tests).
    let missing: Vec<&str> = geirs_core::diag::CODES
        .iter()
        .map(|c| c.code)
        .filter(|c| {
            !seen.contains(*c)
                && !["E-IO", "E-IR-INVALID"].contains(c)
                && !geirs_core::diag::generate_codes().any(|g| g == *c)
        })
        .collect();
    assert!(missing.is_empty(), "codes without a fixture: {missing:?}");
}
