//! `geirs generate` with the Swift language and the codable backend: output
//! snapshots for every usable fixture and Acme, determinism, options,
//! per-target renames and overrides, deprecation, form-only types.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_config::{Config, Target};
use geirs_core::Ir;
use geirs_plugin::{GenerateError, Generated, generate};
use geirs_testkit::generate::{
    Streaming, snapshot_fixtures, target, tree_snapshot, usable_fixtures_with,
};
use geirs_testkit::{fixtures, normalize_fixture_by_name};

fn swift(options: &str) -> Target {
    target("swift", "codable", "none", options)
}

fn run(ir: &Ir, t: &Target) -> Generated {
    generate(ir, t, &geirs_registry::registry()).unwrap_or_else(|e| panic!("{e:#?}"))
}

fn models(g: &Generated) -> String {
    g.output
        .paths()
        .filter(|p| p.contains("/Models/"))
        .map(|p| g.output.get(p).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

fn runtime(g: &Generated) -> &str {
    let path = g
        .output
        .paths()
        .find(|p| p.ends_with("/ModelRuntime.swift"))
        .unwrap();
    g.output.get(path).unwrap()
}

fn fixture(name: &str) -> Ir {
    normalize_fixture_by_name(name).unwrap()
}

/// One snapshot per fixture: the whole generated tree.
#[test]
fn output_snapshots() {
    snapshot_fixtures(&usable_fixtures_with(Streaming::Include), 30, |f, ir| {
        let g = run(ir, &swift(""));
        insta::assert_snapshot!(geirs_testkit::snapshot_name(f), tree_snapshot(&g.output));
    });
}

#[test]
fn byte_identical_on_a_second_run() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        let a = run(&ir, &swift(""));
        let b = run(&ir, &swift(""));
        assert!(a.output == b.output, "{} is not deterministic", f.name);
    }
}

#[test]
fn every_error_fixture_is_excluded_and_every_other_is_usable() {
    let usable: Vec<String> = usable_fixtures_with(Streaming::Include)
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

#[test]
fn package_layout_and_options() {
    let ir = fixture("enums");
    let g = run(&ir, &swift(""));
    let paths: Vec<&str> = g.output.paths().collect();
    assert!(paths.contains(&"Package.swift"), "{paths:?}");
    assert!(paths.iter().any(|p| p.contains("/Models/")));
    assert!(!paths.iter().any(|p| p.ends_with("/Models.swift")));
    assert!(paths.iter().any(|p| p.ends_with("/ModelRuntime.swift")));
    let pkg = g.output.get("Package.swift").unwrap();
    assert!(pkg.contains("// swift-tools-version: 6.0"), "{pkg}");
    assert!(pkg.contains("swiftLanguageModes: [.v6]"));

    let g = run(
        &ir,
        &swift("package = \"Pets\"\nswift = \"5.9\"\naccess = \"internal\""),
    );
    assert!(
        g.output
            .paths()
            .any(|p| p.starts_with("Sources/Pets/Models/"))
    );
    let pkg = g.output.get("Package.swift").unwrap();
    assert!(pkg.contains("name: \"Pets\""));
    assert!(pkg.contains("StrictConcurrency"), "{pkg}");
    assert!(!pkg.contains("swiftLanguageModes"));
    let m = models(&g);
    assert!(!m.contains("public "), "{m}");
    assert!(!runtime(&g).contains("public "));
}

#[test]
fn bad_options_are_rejected() {
    let ir = fixture("enums");
    for bad in [
        "access = \"private\"",
        "datetime = \"chrono\"",
        "package = \"1bad\"",
        "bogus = 1",
    ] {
        let r = generate(&ir, &swift(bad), &geirs_registry::registry());
        assert!(
            matches!(r, Err(GenerateError::Options(_)) | Err(_)),
            "{bad} accepted"
        );
        assert!(r.is_err(), "{bad} accepted");
    }
}

#[test]
fn nullable_matrix_states() {
    let ir = fixture("nullable-matrix");
    let g = run(&ir, &swift(""));
    let m = models(&g);
    // required / optional x nullable
    assert!(m.contains("var reqNull: String?"), "{m}");
    assert!(
        m.contains("var optNonnull: String?") || m.contains("var optNull"),
        "{m}"
    );
    assert!(m.contains("Nullable<String>"), "{m}");
    assert!(m.contains("decodeNullable("));
    assert!(m.contains("encodeNullable("));
    assert!(m.contains("decodeIfPresent("));
    assert!(m.contains("encodeIfPresent("));
    assert!(runtime(&g).contains("enum Nullable<Wrapped>"));
}

#[test]
fn open_and_closed_enums() {
    let ir = fixture("enums");
    let g = run(&ir, &swift(""));
    let m = models(&g);
    assert!(m.contains("RawRepresentable"), "{m}");
    assert!(m.contains("case unknown(String)"), "{m}");
    assert!(m.contains("case unknown(Int"), "{m}");
}

#[test]
fn unions_in_every_style() {
    for (name, needle) in [
        (
            "tagged-union-internal-inferred",
            "init(from decoder: any Decoder, excluding: [String])",
        ),
        ("tagged-union-external", "exactly one key"),
        ("tagged-union-adjacent", "forKey: DynamicKey("),
        ("tagged-union-nested-allof", "excluding + ["),
    ] {
        let ir = fixture(name);
        let g = run(&ir, &swift(""));
        let m = models(&g);
        assert!(m.contains(needle), "{name}: {needle}\n{m}");
        assert!(
            m.contains("case unknown(tag: String, raw: AnyCodable)"),
            "{name}"
        );
        assert!(runtime(&g).contains("enum AnyCodable"));
    }
    let g = run(&fixture("untagged-union"), &swift(""));
    assert!(models(&g).contains("decodeValue("));
    assert!(runtime(&g).contains("func decodeValue"));
}

#[test]
fn recursion_uses_indirection() {
    let g = run(&fixture("recursion"), &swift(""));
    let m = models(&g);
    assert!(m.contains("@Indirect public var next: Node?"), "{m}");
    assert!(m.contains("indirect case"), "{m}");
    assert!(runtime(&g).contains("struct Indirect<Value: Sendable>"));
}

#[test]
fn additional_properties_are_kept() {
    let g = run(&fixture("additional-properties"), &swift(""));
    let m = models(&g);
    assert!(m.contains("var additionalProperties: [String: "), "{m}");
    assert!(m.contains("excluding: [String]"));
}

#[test]
fn read_only_fields_are_not_encoded() {
    let ir = fixture("defaults-and-examples");
    let g = run(&ir, &swift(""));
    let m = models(&g);
    assert!(m.contains("Default (applied by the server)"));
    // `version` is read-only: decoded, never encoded.
    assert!(
        m.contains("decodeIfPresent(Int64.self, forKey: .version)"),
        "{m}"
    );
    assert!(
        !m.contains("forKey: .version)\n") || !m.contains("encodeIfPresent(self.version"),
        "{m}"
    );
    assert!(!m.contains("encodeIfPresent(self.version"), "{m}");
}

#[test]
fn deprecated_types_and_fields_need_no_suppression() {
    let g = run(&fixture("deprecated"), &swift(""));
    let m = models(&g);
    assert!(m.contains("public struct _Old: "), "{m}");
    assert!(m.contains("@available(*, deprecated, message:"), "{m}");
    assert!(m.contains("public typealias Old = _Old"), "{m}");
    assert!(m.contains("private var _x: String?"), "{m}");
    assert!(
        m.contains("@available(*, deprecated)\n    public var x: String? {"),
        "{m}"
    );
    assert!(!m.contains("allow"), "{m}");
}

#[test]
fn form_only_types_have_no_coding_and_use_a_file_type() {
    let g = run(&fixture("multipart"), &swift(""));
    let m = models(&g);
    assert!(m.contains("FileUpload"), "{m}");
    assert!(m.contains(": Hashable, Sendable {"), "{m}");
    assert!(runtime(&g).contains("struct FileUpload"));
}

#[test]
fn datetime_keeps_the_offset_by_default() {
    let g = run(&fixture("acme"), &swift(""));
    assert!(runtime(&g).contains("struct DateTime"));
    assert!(models(&g).contains("DateTime"));
    let ir = fixture("acme");
    let g = run(&ir, &swift("datetime = \"string\""));
    assert!(!runtime(&g).contains("struct DateTime"));
}

#[test]
fn uuid_text_is_written_in_lower_case() {
    // Foundation's `UUID` encodes upper-case digits; parameters and form
    // fields (`encodeText`) write RFC 4122's lower case.
    let ir = fixture("acme");
    let g = run(&ir, &swift(""));
    assert!(runtime(&g).contains("uuid.uuidString.lowercased()"));
    let g = run(&ir, &swift("uuid = \"string\""));
    assert!(!runtime(&g).contains("lowercased"));
    // No UUID, no branch.
    let g = run(&fixture("enums"), &swift(""));
    assert!(!runtime(&g).contains("lowercased"));
}

fn with_names(extra: &str) -> Target {
    let text = format!(
        "[[targets]]\nlanguage = \"swift\"\nmodels = \"codable\"\ntransport = \"none\"\nout = \"o\"\n{extra}"
    );
    Config::parse(&text).unwrap().targets.remove(0)
}

#[test]
fn per_target_names_override() {
    let ir = fixture("nullable-matrix");
    let t = with_names(
        "[targets.names]\n\"type:Matrix\" = \"Grid\"\n\"field:Matrix.req_null\" = \"maybe\"\n",
    );
    let g = run(&ir, &t);
    let m = models(&g);
    assert!(m.contains("public struct Grid: "), "{m}");
    assert!(m.contains("var maybe: "), "{m}");
}

#[test]
fn type_override_skips_the_type() {
    let ir = fixture("enums");
    let id = ir.types.keys().next().unwrap().as_str().to_owned();
    let t = with_names(&format!(
        "[targets.types]\n\"{id}\" = {{ type = \"Custom.Thing\" }}\n"
    ));
    let g = run(&ir, &t);
    let name = geirs_lang_swift::SwiftNaming;
    let def = ir.types.get(&geirs_core::TypeId::new(id)).unwrap();
    let swift_name = geirs_plugin::Naming::type_name(&name, &def.name);
    let m = models(&g);
    assert!(
        !m.contains(&format!("enum {swift_name}:"))
            && !m.contains(&format!("struct {swift_name}:")),
        "{m}"
    );
}

#[test]
fn validation_on_warns_and_is_ignored() {
    let g = run(&fixture("constraints"), &swift("validation = \"on\""));
    assert!(
        g.diagnostics.iter().any(|d| d.code == "W-SPEC-IGNORED"),
        "{:?}",
        g.diagnostics
    );
    assert!(models(&g).contains("Constraints:"));
}

/// `a_1_b` (words `a 1 b`) and `A1B` (words `a1 b`) are both `A1B` once
/// cased. The normalizer's uniqueness key ignores word boundaries, so it
/// reports the collision (`I-NAME-COLLISION`) and suffixes the later name
/// (`A1B2`); a rename that brings the collision back is `E-NAME-COLLISION`.
/// Contract change request `[stage-09]` in STATUS.md (applied); the
/// `name-casing` fixture covers the other scopes.
#[test]
fn names_that_collide_only_after_casing_are_reported() {
    let spec = r#"
openapi: 3.1.0
info: {title: casing, version: "1"}
paths:
  /a:
    get:
      operationId: get_a
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema:
                type: object
                properties:
                  one: {$ref: '#/components/schemas/a_1_b'}
                  two: {$ref: '#/components/schemas/A1B'}
components:
  schemas:
    a_1_b: {type: object, properties: {x: {type: string}}}
    A1B: {type: object, properties: {y: {type: string}}}
"#;
    let dir = geirs_testkit::generate::scratch_dir("swift-casing");
    let path = dir.join("openapi.yaml");
    std::fs::write(&path, spec).unwrap();
    let (out, diags) = geirs_normalize::normalize_path(&path, &geirs_normalize::Options::default());
    assert!(!diags.has_errors(), "{diags:?}");
    let out = out.unwrap();
    let collisions: Vec<_> = out
        .diagnostics
        .iter()
        .filter(|d| d.code == "I-NAME-COLLISION")
        .map(|d| d.location.as_deref())
        .collect();
    assert_eq!(collisions, [Some("#/components/schemas/A1B")]);
    let ir = out.ir;
    assert_eq!(ir.types["A1B"].name.words, ["a1", "b", "2"]);
    let m = run(&ir, &swift(""));
    let m = models(&m);
    assert!(m.contains("public struct A1B:"), "{m}");
    assert!(m.contains("public struct A1B2:"), "{m}");
    assert!(m.contains("public var one: A1B?"), "{m}");
    assert!(m.contains("public var two: A1B2?"), "{m}");
    // A per-target rename that is `A1B` again once cased is an error.
    let t = with_names("[targets.names]\n\"type:A1B\" = \"a1_b\"\n");
    match generate(&ir, &t, &geirs_registry::registry()) {
        Err(GenerateError::Diagnostics(d)) => {
            assert!(d.iter().any(|d| d.code == "E-NAME-COLLISION"), "{d:?}");
        }
        other => panic!("expected E-NAME-COLLISION, got {:?}", other.map(|_| ())),
    }
    // Any other name is fine.
    run(
        &ir,
        &with_names("[targets.names]\n\"type:A1B\" = \"Other\"\n"),
    );
}

#[test]
fn reserved_words_are_escaped() {
    let g = run(&fixture("reserved-words"), &swift(""));
    let m = models(&g);
    assert!(
        m.contains("`default`") || m.contains("`class`") || m.contains("self_"),
        "{m}"
    );
}

#[test]
fn one_file_per_unit_with_unique_basenames() {
    let ir = fixture("enums");
    let g = run(&ir, &swift("package = \"Pets\""));
    let files: Vec<&str> = g
        .output
        .paths()
        .filter(|p| p.starts_with("Sources/Pets/Models/"))
        .collect();
    assert!(files.len() > 1, "{files:?}");
    let mut names: Vec<String> = g
        .output
        .paths()
        .filter(|p| p.starts_with("Sources/"))
        .map(|p| p.rsplit('/').next().unwrap().to_lowercase())
        .collect();
    let n = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), n, "duplicate basenames: {names:?}");
    for f in files {
        let text = g.output.get(f).unwrap();
        assert!(!text.contains("Models of"), "{f}");
    }
}
