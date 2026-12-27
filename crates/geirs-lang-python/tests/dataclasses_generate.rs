//! `geirs generate` with the Python language and the `dataclasses` backend:
//! output snapshots for every usable fixture and Acme
//! (`snapshots/<fixture>-dataclasses.snap`, plus Acme's `httpx2` client in
//! `acme-dataclasses-httpx2.snap`), determinism, no dependency, and the
//! shape of the generated code.
//!
//! Snapshots are the formatted text, so they need `ruff` (they are skipped,
//! or fail under `GEIRS_REQUIRE_TOOLCHAINS=1`, without it).

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_config::{Config, Target};
use geirs_core::Ir;
use geirs_plugin::{Generated, generate};
use geirs_testkit::generate::{snapshot_fixtures, target, tree_snapshot, usable_fixtures};
use geirs_testkit::normalize_fixture_by_name;
use geirs_testkit::toolchain::RUFF;

fn dataclasses(options: &str) -> Target {
    target(
        "python",
        "dataclasses",
        "none",
        &format!("package = \"pkg\"\n{options}"),
    )
}

fn run(ir: &Ir, t: &Target) -> Generated {
    generate(ir, t, &geirs_registry::registry()).unwrap_or_else(|e| panic!("{e:#?}"))
}

/// The model modules (`src/pkg/models/*.py`, the index apart) joined.
fn models(g: &Generated) -> String {
    g.output
        .paths()
        .filter(|p| p.starts_with("src/pkg/models/") && !p.ends_with("/__init__.py"))
        .map(|p| g.output.get(p).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

fn runtime(g: &Generated) -> &str {
    g.output.get("src/pkg/_model_runtime.py").unwrap()
}

fn fixture(name: &str) -> Ir {
    normalize_fixture_by_name(name).unwrap_or_else(|| panic!("no fixture {name}"))
}

/// One snapshot per fixture: the whole generated tree.
#[test]
fn output_snapshots() {
    if !RUFF.ensure("python dataclasses output snapshots") {
        return;
    }
    snapshot_fixtures(&usable_fixtures(), 30, |f, ir| {
        let g = run(ir, &dataclasses(""));
        assert!(g.diagnostics.is_empty(), "{}: {:?}", f.name, g.diagnostics);
        insta::assert_snapshot!(
            format!("{}-dataclasses", geirs_testkit::snapshot_name(f)),
            tree_snapshot(&g.output)
        );
        if f.name != "acme" {
            return;
        }
        // The httpx2 client of Acme on these models: only the codec
        // snippets differ from the pydantic2 client.
        let g = run(
            ir,
            &target("python", "dataclasses", "httpx2", "package = \"pkg\""),
        );
        assert!(g.diagnostics.is_empty(), "{:?}", g.diagnostics);
        insta::assert_snapshot!(
            "acme-dataclasses-httpx2",
            g.output.get("src/pkg/client.py").unwrap()
        );
    });
}

#[test]
fn byte_identical_on_a_second_run() {
    for (f, ir) in usable_fixtures() {
        let a = run(&ir, &dataclasses(""));
        let b = run(&ir, &dataclasses(""));
        assert!(a.output == b.output, "{} is not deterministic", f.name);
    }
}

#[test]
fn no_third_party_dependency() {
    let ir = fixture("acme");
    let g = run(&ir, &dataclasses(""));
    assert!(g.output.dependencies().is_empty());
    let toml = g.output.get("pyproject.toml").unwrap();
    assert!(toml.contains("dependencies = [\n]"), "{toml}");
    let paths: Vec<&str> = g
        .output
        .paths()
        .filter(|p| p.ends_with(".py") && !p.ends_with("/client.py"))
        .collect();
    assert!(paths.iter().any(|p| p.starts_with("src/pkg/models/")));
    for path in paths {
        let text = g.output.get(path).unwrap();
        assert!(!text.contains("pydantic"), "{path}");
        for line in text.lines().filter(|l| l.starts_with("import ")) {
            let module = line.trim_start_matches("import ");
            assert!(
                [
                    "base64",
                    "binascii",
                    "dataclasses",
                    "datetime",
                    "enum",
                    "functools",
                    "importlib",
                    "json",
                    "math",
                    "re",
                    "typing",
                    "uuid",
                    "warnings"
                ]
                .contains(&module),
                "{path}: {line}"
            );
        }
    }
    // With the httpx2 transport, httpx2 is the only dependency.
    let g = run(
        &ir,
        &target("python", "dataclasses", "httpx2", "package = \"pkg\""),
    );
    let deps: Vec<&String> = g.output.dependencies().keys().collect();
    assert_eq!(deps, ["httpx2"]);
    let client = g.output.get("src/pkg/client.py").unwrap();
    assert!(!client.contains("pydantic") && !client.contains("TypeAdapter"));
}

/// `s` with each line trimmed and the lines joined, so a check does not
/// depend on where the formatter wraps a call.
fn squash(s: &str) -> String {
    s.lines().map(str::trim).collect()
}

#[test]
fn structs_are_slotted_keyword_dataclasses_with_codecs() {
    let g = run(&fixture("nullable-matrix"), &dataclasses(""));
    let m = models(&g);
    assert!(
        m.contains("@dataclasses.dataclass(slots=True, kw_only=True)\nclass Matrix:"),
        "{m}"
    );
    // The four states.
    assert!(m.contains("    req: str\n"), "{m}");
    assert!(m.contains("    req_null: str | None\n"), "{m}");
    assert!(m.contains("    opt: str | None = None\n"), "{m}");
    assert!(
        m.contains("    opt_null: str | _model_runtime.Unset | None = _model_runtime.UNSET\n"),
        "{m}"
    );
    assert!(
        m.contains("def from_json_value(cls, value: object, path: str = \"$\") -> typing.Self:"),
        "{m}"
    );
    assert!(
        m.contains("def to_json_value(self) -> dict[str, object]:"),
        "{m}"
    );
    assert!(
        m.contains("opt_null=data.tri_state(\"opt_null\", _model_runtime.decode_str)"),
        "{m}"
    );
    // Required nullable: present, possibly `null`; absent is an error.
    assert!(
        squash(&m).contains("req_null=data.required(\"req_null\", _model_runtime.nullable(_model_runtime.decode_str))"),
        "{m}"
    );
    // The public names of the codec, re-exported through `__all__`.
    let codec = g.output.get("src/pkg/codec.py").unwrap();
    assert!(
        codec.contains("from ._model_runtime import (\n    UNSET,\n    DecodeError,"),
        "{codec}"
    );
    assert!(
        codec.contains("__all__ = [\n    \"UNSET\",\n    \"DecodeError\","),
        "{codec}"
    );
    assert!(
        m.contains("\"opt\": _model_runtime.absent_if_none(self.opt)"),
        "{m}"
    );
    assert!(!m.contains("typing_extensions"), "{m}");
}

#[test]
fn reserved_words_get_a_suffix_and_keep_their_wire_name() {
    let g = run(&fixture("reserved-words"), &dataclasses(""));
    let m = models(&g);
    assert!(m.contains("    type: str | None = None\n"), "{m}");
    assert!(m.contains("    import_: str | None = None\n"), "{m}");
    assert!(m.contains("import_=data.optional(\"import\", "), "{m}");
    assert!(
        m.contains("\"import\": _model_runtime.absent_if_none(self.import_)"),
        "{m}"
    );
}

#[test]
fn unions_have_variant_classes_aliases_and_decoders() {
    let g = run(&fixture("tagged-union-internal-inferred"), &dataclasses(""));
    let m = models(&g);
    assert!(m.contains("class ShapeCircleVariant(ShapeCircle):"), "{m}");
    assert!(
        m.contains(
            "type: typing.Literal[\"circle\"] = dataclasses.field(default=\"circle\", init=False)"
        ),
        "{m}"
    );
    assert!(m.contains("class ShapeUnknown:"), "{m}");
    assert!(
        m.contains("def decode_shape(value: object, path: str = \"$\") -> Shape:"),
        "{m}"
    );
    assert!(m.contains("return _model_runtime.decode_tagged(\n        value, path, \"type\", variants, ShapeUnknown.from_json_value\n    )"), "{m}");

    let g = run(&fixture("tagged-union-external"), &dataclasses(""));
    let m = models(&g);
    assert!(m.contains("typing.Literal[\"Unauthorized\"]"), "{m}");
    assert!(m.contains("_model_runtime.decode_external("), "{m}");

    let g = run(&fixture("tagged-union-nested-allof"), &dataclasses(""));
    let m = models(&g);
    assert!(m.contains("class EditorOperationText:"), "{m}");
    assert!(
        m.contains("_model_runtime.without(value, \"category\", path)"),
        "{m}"
    );

    let g = run(&fixture("untagged-union"), &dataclasses(""));
    let m = models(&g);
    assert!(
        m.contains("_model_runtime.decode_untagged(value, path, variants)"),
        "{m}"
    );
    assert!(
        m.contains("_model_runtime.decode_best_fit(value, path, variants)"),
        "{m}"
    );
}

#[test]
fn additional_properties_are_a_typed_field() {
    let g = run(&fixture("additional-properties"), &dataclasses(""));
    let m = models(&g);
    assert!(
        m.contains("additional_properties: dict[str, ")
            && m.contains("default_factory=_model_runtime.empty_object"),
        "{m}"
    );
    assert!(m.contains("=data.extras(("), "{m}");
}

#[test]
fn read_only_fields_are_never_encoded_and_deprecations_marked() {
    let g = run(&fixture("defaults-and-examples"), &dataclasses(""));
    let m = models(&g);
    assert!(m.contains("Read-only (never sent)"), "{m}");
    assert!(!m.contains("\"version\": "), "{m}");

    let g = run(&fixture("deprecated"), &dataclasses(""));
    let m = models(&g);
    assert!(m.contains("\n# Deprecated schemas"), "{m}");
    assert!(m.contains("# pyright: reportDeprecated=false"), "{m}");
    assert!(
        m.contains("@deprecated(\"this type is deprecated in the API description\")"),
        "{m}"
    );
    assert!(m.contains("    from typing_extensions import deprecated\nelse:\n    from pkg._model_runtime import deprecated\n"), "{m}");
    assert!(runtime(&g).contains("def deprecated("));
    let g = run(&fixture("deprecated"), &dataclasses("python = \"3.13\""));
    let m = models(&g);
    assert!(m.contains("@warnings.deprecated("), "{m}");
    assert!(!runtime(&g).contains("def deprecated("));
}

#[test]
fn form_only_types_are_dataclasses_without_a_codec() {
    let g = run(&fixture("multipart"), &dataclasses(""));
    let m = models(&g);
    let form = m.split("class UploadForm:").nth(1).unwrap();
    let form = form.split("\n\n\n").next().unwrap();
    assert!(form.contains("_model_runtime.FileInput"), "{form}");
    assert!(!form.contains("from_json_value"), "{form}");
    assert!(runtime(&g).contains("class FileUpload:"));
}

#[test]
fn dates_and_uuids_follow_the_options() {
    let g = run(&fixture("acme"), &dataclasses(""));
    let m = models(&g);
    assert!(m.contains("datetime.datetime"), "date-time");
    assert!(m.contains("_model_runtime.decode_datetime"));
    let g = run(
        &fixture("acme"),
        &dataclasses("datetime = \"string\"\nuuid = \"string\""),
    );
    let m = models(&g);
    assert!(!m.contains("datetime.datetime") && !m.contains("uuid.UUID"));
    assert!(
        !m.contains("_model_runtime.decode_datetime") && !m.contains("_model_runtime.decode_uuid")
    );
}

#[test]
fn python_312_uses_type_parameters_in_the_runtime() {
    let g = run(&fixture("enums"), &dataclasses("python = \"3.12\""));
    let r = runtime(&g);
    assert!(
        r.contains("type Decoder[T] = Callable[[object, str], T]"),
        "{r}"
    );
    assert!(
        r.contains("def list_of[T](item: Decoder[T]) -> Decoder[list[T]]:"),
        "{r}"
    );
    assert!(!r.contains("TypeVar"), "{r}");
    let g = run(&fixture("enums"), &dataclasses(""));
    assert!(runtime(&g).contains("T = typing.TypeVar(\"T\")"));
}

fn with_names_and_types(extra: &str) -> Target {
    let text = format!(
        "[[targets]]\nlanguage = \"python\"\nmodels = \"dataclasses\"\ntransport = \"none\"\nout = \"o\"\n[targets.options]\npackage = \"pkg\"\n{extra}"
    );
    Config::parse(&text).unwrap().targets.remove(0)
}

#[test]
fn per_target_names_and_type_overrides() {
    let ir = fixture("nullable-matrix");
    let t = with_names_and_types(
        "[targets.names]\n\"type:Matrix\" = \"Grid\"\n\"field:Matrix.req_null\" = \"maybe\"\n",
    );
    let g = run(&ir, &t);
    let m = models(&g);
    assert!(m.contains("class Grid:"), "{m}");
    assert!(
        squash(&m).contains("maybe=data.required(\"req_null\", _model_runtime.nullable("),
        "{m}"
    );

    let ir = fixture("defaults-and-examples");
    let t = with_names_and_types(
        r##"[targets.types]
"integer:int32" = { type = "my_ints.Small", import = "import my_ints" }
"##,
    );
    let g = run(&ir, &t);
    let m = models(&g);
    assert!(m.contains("import my_ints\n"), "{m}");
    assert!(m.contains("_model_runtime.construct(my_ints.Small)"), "{m}");

    let ir = fixture("nullable-matrix");
    let t = with_names_and_types(
        "[targets.types]\nInner = { type = \"custom.Inner\", import = \"import custom\" }\n",
    );
    let g = run(&ir, &t);
    let m = models(&g);
    assert!(!m.contains("class Inner:"), "{m}");
    assert!(m.contains("_model_runtime.construct(custom.Inner)"), "{m}");
}

#[test]
fn validation_is_on_by_default_and_skipped_when_off() {
    let ir = fixture("constraints");
    let g = run(&ir, &dataclasses("validation = \"off\""));
    assert!(!models(&g).contains("def validate("));
    assert!(!runtime(&g).contains("class Rules"));
    let g = run(&ir, &dataclasses(""));
    let m = models(&g);
    assert!(
        m.contains("def validate(self, path: str = \"$\") -> None:"),
        "{m}"
    );
    assert!(m.contains("_model_runtime.Rules("), "{m}");
    assert!(runtime(&g).contains("class Rules"));
}

#[test]
fn a_runtime_override_older_than_the_models_need_is_an_error() {
    // The models call `_model_runtime.Object` and `_model_runtime.expect_items` (runtime v3): a v1 override would
    // generate code that fails at run time, so it is refused.
    let ir = fixture("nullable-matrix");
    let dir = geirs_testkit::generate::scratch_dir("python-dataclasses-stale-runtime");
    std::fs::create_dir_all(dir.join("dataclasses")).unwrap();
    std::fs::write(
        dir.join("dataclasses/_model_runtime.py.jinja"),
        "{# geirs:template dataclasses/_model_runtime.py.jinja v1 #}\n",
    )
    .unwrap();
    let mut t = dataclasses("");
    t.templates = Some(dir);
    let e = generate(&ir, &t, &geirs_registry::registry())
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("dataclasses/_model_runtime.py.jinja") && e.contains("needs v5"),
        "{e}"
    );
}
