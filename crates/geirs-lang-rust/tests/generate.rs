//! `geirs generate` with the Rust language and the serde backend: output
//! snapshots for every usable fixture and Acme, determinism, per-target
//! renames and type overrides, template overrides, validation.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_config::{Config, Target};
use geirs_core::Ir;
use geirs_plugin::{GenerateError, Generated, generate};
use geirs_testkit::generate::{
    Streaming, scratch_dir, snapshot_fixtures, spec_ir, target, tree_snapshot, usable_fixtures_with,
};
use geirs_testkit::{fixtures, normalize_fixture_by_name};

fn rust(options: &str) -> Target {
    target("rust", "serde", "none", options)
}

fn run(ir: &Ir, t: &Target) -> Generated {
    generate(ir, t, &geirs_registry::registry()).unwrap_or_else(|e| panic!("{e:#?}"))
}

/// The index and every unit file, concatenated.
fn models(g: &Generated) -> String {
    g.output
        .files()
        .filter(|(p, _)| *p == "src/models.rs" || p.starts_with("src/models/"))
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// One snapshot per fixture: the whole generated tree.
#[test]
fn output_snapshots() {
    snapshot_fixtures(&usable_fixtures_with(Streaming::Include), 30, |f, ir| {
        let g = run(ir, &rust(""));
        insta::assert_snapshot!(geirs_testkit::snapshot_name(f), tree_snapshot(&g.output));
    });
}

#[test]
fn byte_identical_on_a_second_run() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        let a = run(&ir, &rust(""));
        let b = run(&ir, &rust(""));
        assert!(a.output == b.output, "{} is not deterministic", f.name);
    }
}

#[test]
fn every_error_fixture_is_excluded_and_every_other_is_usable() {
    let usable: Vec<String> =
        geirs_testkit::generate::usable_fixtures_with(geirs_testkit::generate::Streaming::Include)
            .into_iter()
            .map(|(f, _)| f.name)
            .collect();
    for f in fixtures() {
        assert_eq!(
            usable.contains(&f.name),
            !f.name.starts_with("errors/"),
            "{}",
            f.name
        );
    }
}

fn with_names_and_types(extra: &str) -> Target {
    let text = format!(
        "[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\ntransport = \"none\"\nout = \"o\"\n{extra}"
    );
    Config::parse(&text).unwrap().targets.remove(0)
}

#[test]
fn per_target_names_override() {
    let ir = normalize_fixture_by_name("nullable-matrix").unwrap();
    let t = with_names_and_types(
        "[targets.names]\n\"type:Matrix\" = \"Grid\"\n\"field:Matrix.req_null\" = \"maybe\"\n\"variant:MatrixOptNullEnum.a\" = \"alpha\"\n",
    );
    let g = run(&ir, &t);
    let m = models(&g);
    assert!(m.contains("pub struct Grid {"), "{m}");
    assert!(!m.contains("pub struct Matrix {"));
    // The wire name stays; the Rust name changes.
    assert!(
        m.contains("#[serde(rename = \"req_null\")]\n    pub maybe: Option<String>,"),
        "{m}"
    );
    assert!(m.contains("Self::Alpha => \"a\""), "{m}");
    // The shared IR is not modified: another target still sees `Matrix`.
    assert!(models(&run(&ir, &rust(""))).contains("pub struct Matrix {"));

    let bad = with_names_and_types(
        "[targets.names]\n\"type:Inner\" = \"Matrix\"\n\"type:Nope\" = \"X\"\n",
    );
    let Err(GenerateError::Diagnostics(d)) = generate(&ir, &bad, &geirs_registry::registry())
    else {
        panic!("expected errors");
    };
    let codes: Vec<&str> = d.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"E-NAME-COLLISION"), "{codes:?}");
    assert!(codes.contains(&"E-RENAME-UNKNOWN"), "{codes:?}");
}

#[test]
fn per_target_type_overrides() {
    let ir = normalize_fixture_by_name("defaults-and-examples").unwrap();
    let t = with_names_and_types(
        r##"[targets.types]
"integer:int32" = { type = "my_ints::Small", import = "my_ints::Small" }
"#/components/schemas/Thing/properties/name" = { type = "std::borrow::Cow<'static, str>" }
"##,
    );
    let g = run(&ir, &t);
    let m = models(&g);
    assert!(m.contains("use my_ints::Small;"), "{m}");
    assert!(m.contains("pub size: Option<my_ints::Small>,"), "{m}");
    assert!(
        m.contains("pub name: std::borrow::Cow<'static, str>,"),
        "{m}"
    );

    // A named-type override replaces the type: it is not emitted.
    let ir = normalize_fixture_by_name("nullable-matrix").unwrap();
    let t = with_names_and_types("[targets.types]\nInner = { type = \"crate::custom::Inner\" }\n");
    let m = run(&ir, &t);
    let m = models(&m);
    assert!(!m.contains("pub struct Inner"), "{m}");
    assert!(
        m.contains("pub req_null_ref: Option<crate::custom::Inner>,"),
        "{m}"
    );

    let bad = with_names_and_types(
        "[targets.types]\nNope = { type = \"X\" }\n\"string:uuid\" = { type = \"X\" }\n",
    );
    let Err(GenerateError::Diagnostics(d)) = generate(&ir, &bad, &geirs_registry::registry())
    else {
        panic!("expected errors");
    };
    assert_eq!(d.count(geirs_core::Severity::Error), 2, "{d:?}");
    assert!(d.iter().all(|d| d.code == "E-TYPE-OVERRIDE-UNKNOWN"));
}

/// A replaced variant decodes as code geirs does not see: it knows every key
/// and needs none, as in every language (ADR `normalize-union-classification`).
#[test]
fn a_replaced_union_variant_knows_every_key() {
    let ir = normalize_fixture_by_name("untagged-union-best-fit").unwrap();
    let plain = models(&run(&ir, &with_names_and_types("")));
    let t =
        with_names_and_types("[targets.types]\nSummary = { type = \"crate::custom::Summary\" }\n");
    let m = models(&run(&ir, &t));
    let any = "(&[(&[], None)], |value| {\n                crate::model_runtime::try_variant(value, &[]).map(Self::Summary)";
    assert!(!plain.contains(any), "{plain}");
    assert!(m.contains(any), "{m}");
}

#[test]
fn template_override_is_applied_and_stale_ones_warn() {
    let ir = normalize_fixture_by_name("nullable-matrix").unwrap();
    let dir = scratch_dir("rust-template-override");
    std::fs::create_dir_all(dir.join("serde")).unwrap();
    std::fs::write(
        dir.join("serde/alias.rs.jinja"),
        "{# geirs:template serde/alias.rs.jinja v1 #}\n/// Overridden alias.\npub type {{ name }} = {{ target }};\n",
    )
    .unwrap();
    let mut t = rust("");
    t.templates = Some(dir.clone());
    let g = run(&ir, &t);
    assert!(models(&g).contains("/// Overridden alias.\npub type MaybeString = String;"));
    assert!(g.diagnostics.is_empty(), "{:?}", g.diagnostics);

    std::fs::write(
        dir.join("serde/alias.rs.jinja"),
        "{# geirs:template serde/alias.rs.jinja v0 #}\npub type {{ name }} = {{ target }};\n",
    )
    .unwrap();
    let g = run(&ir, &t);
    let codes: Vec<&str> = g.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W-TEMPLATE-STALE"]);
    // A broken override is a clear error, not a panic.
    std::fs::write(dir.join("serde/alias.rs.jinja"), "{{ nope }}").unwrap();
    let e = generate(&ir, &t, &geirs_registry::registry())
        .unwrap_err()
        .to_string();
    assert!(e.contains("serde/alias.rs.jinja"), "{e}");
}

#[test]
fn validation_is_on_by_default_and_skipped_when_off() {
    let ir = normalize_fixture_by_name("constraints").unwrap();
    let off = run(&ir, &rust("validation = \"off\""));
    assert!(!models(&off).contains("Validate"));
    // Constraints stay as documentation.
    assert!(
        models(&off).contains("Constraints: `min_items = 0`, `max_items = 100`"),
        "{}",
        models(&off)
    );
    let on = run(&ir, &rust(""));
    let m = models(&on);
    assert!(
        m.contains("impl crate::model_runtime::Validate for Page {"),
        "{m}"
    );
    assert!(m.contains("check_pattern"), "{m}");
    assert!(
        on.output
            .get("Cargo.toml")
            .unwrap()
            .contains("regex = \"1\"")
    );
    assert!(on.diagnostics.is_empty());
}

#[test]
fn unsupported_patterns_warn() {
    let spec = r##"
openapi: 3.1.0
info: {title: p, version: "1"}
paths: {}
components:
  schemas:
    Code:
      type: object
      properties:
        code: {type: string, pattern: "^(?!x)[a-z]+$"}
"##;
    let ir = spec_ir(spec);
    let g = run(&ir, &rust("validation = \"on\""));
    let codes: Vec<&str> = g.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W-PATTERN-UNSUPPORTED"]);
    assert_eq!(
        g.diagnostics.0[0].location.as_deref(),
        Some("#/components/schemas/Code/properties/code")
    );
}

#[test]
fn form_only_types_have_no_json_codec() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    let g = run(&ir, &rust(""));
    let m = models(&g);
    let upload = m.split("pub struct UploadForm").next().unwrap();
    let derive_line = upload
        .lines()
        .rev()
        .find(|l| l.starts_with("#[derive"))
        .unwrap();
    assert_eq!(derive_line, "#[derive(Debug, Clone, PartialEq)]");
    assert!(
        m.contains("pub file: crate::model_runtime::FileUpload,"),
        "{m}"
    );
    assert!(
        g.output
            .get("src/model_runtime.rs")
            .unwrap()
            .contains("pub struct FileUpload")
    );
}

#[test]
fn read_only_fields_are_never_serialized() {
    let ir = normalize_fixture_by_name("defaults-and-examples").unwrap();
    let m = run(&ir, &rust(""));
    let m = models(&m);
    assert!(
        m.contains("#[serde(default, skip_serializing)]\n    pub version: Option<i64>,"),
        "{m}"
    );
}
