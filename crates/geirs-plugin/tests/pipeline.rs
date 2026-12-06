//! The pipeline with a minimal fake language: capability check, options
//! validation, plugin selection, extension hooks, headers and the
//! formatter hook's warnings.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_config::{Config, Target};
use geirs_core::{Feature, Ir, Name, Operation, TypeDef, TypeId, TypeRef};
use geirs_plugin::{
    CodecContract, CommentStyle, EmitCtx, Extension, Formatter, GenerateError, LanguagePlugin,
    ModelBackend, ModelCap, Naming, Output, PartKind, PartSnippet, Registry, Result, Snippet,
    Template, TransportBackend, TypeExpr, TypeMapper, format_with, generate,
};

const SPEC: &str = r##"
openapi: 3.1.0
info: {title: fake, version: "1"}
paths:
  /pets/{id}:
    get:
      operationId: get_pet
      parameters:
        - {name: id, in: path, required: true, schema: {type: string}}
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema: {$ref: "#/components/schemas/Pet"}
components:
  schemas:
    Pet:
      type: object
      required: [name]
      properties:
        name: {type: string}
        kind: {type: string, enum: [cat, dog]}
"##;

fn ir() -> Ir {
    let loaded = geirs_openapi::load_bytes(SPEC.as_bytes(), None);
    let out = geirs_normalize::normalize(&loaded.document.unwrap(), &Default::default());
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
    out.ir
}

struct FakeNaming;
impl Naming for FakeNaming {
    fn type_name(&self, n: &Name) -> String {
        n.pascal()
    }
    fn field_name(&self, n: &Name) -> String {
        n.snake()
    }
    fn variant_name(&self, n: &Name) -> String {
        n.pascal()
    }
    fn operation_name(&self, n: &Name) -> String {
        n.snake()
    }
    fn param_name(&self, n: &Name) -> String {
        n.snake()
    }
    fn module_name(&self, n: &Name) -> String {
        n.snake()
    }
    fn string_literal(&self, v: &str) -> String {
        format!("{v:?}")
    }
}

struct FakeTypes;
impl TypeMapper for FakeTypes {
    fn map(&self, cx: &EmitCtx, ty: &TypeRef) -> TypeExpr {
        match ty {
            TypeRef::Array { items } => {
                TypeExpr::new(format!("list[{}]", cx.type_expr(items).code))
            }
            TypeRef::Named { id } => TypeExpr::new(id.as_str()),
            _ => TypeExpr::new("prim"),
        }
    }
}

struct FakeCodec;
impl CodecContract for FakeCodec {
    fn encode_json(&self, _: &EmitCtx, _: &TypeRef, v: &str) -> Snippet {
        Snippet::new(format!("json({v})"))
    }
    fn decode_json(&self, _: &EmitCtx, _: &TypeRef, b: &str) -> Snippet {
        Snippet::new(format!("unjson({b})"))
    }
    fn encode_text(&self, _: &EmitCtx, _: &TypeRef, v: &str) -> Snippet {
        Snippet::new(v)
    }
    fn decode_text(&self, _: &EmitCtx, _: &TypeRef, t: &str) -> Snippet {
        Snippet::new(t)
    }
    fn form_field(&self, _: &EmitCtx, _: &TypeId, p: &geirs_core::FormPart, f: &str) -> Snippet {
        Snippet::new(format!("{f}.{}", p.wire_name))
    }
    fn form_part(&self, _: &EmitCtx, p: &geirs_core::FormPart, v: &str) -> PartSnippet {
        PartSnippet {
            kind: PartKind::Text,
            value: Snippet::new(v),
            content_type: p.content_type.clone(),
        }
    }
    fn validate(&self, _: &EmitCtx, _: &TypeRef, _: &str) -> Option<Snippet> {
        None
    }
}

static MODEL_TEMPLATES: &[Template] = &[Template {
    name: "fakemodels/model.txt.jinja",
    source: "{# geirs:template fakemodels/model.txt.jinja v1 #}\nmodel {{ name }}\n",
}];

/// Supports every type feature except string enums.
struct FakeModels {
    supports: &'static [Feature],
    provides: &'static [ModelCap],
}

impl ModelBackend for FakeModels {
    fn id(&self) -> &'static str {
        "fakemodels"
    }
    fn description(&self) -> &'static str {
        "test"
    }
    fn provides(&self) -> &'static [ModelCap] {
        self.provides
    }
    fn supports(&self) -> &'static [Feature] {
        self.supports
    }
    fn templates(&self) -> &'static [Template] {
        MODEL_TEMPLATES
    }
    fn emit_models(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let mut text = String::new();
        for (id, def) in &cx.ir.types {
            let name = cx.naming().type_name(&def.name);
            text.push_str(&cx.render(
                "fakemodels/model.txt.jinja",
                &serde_json::json!({"name": name}),
            )?);
            text.push_str(&cx.after_type(id, def)?);
        }
        out.add("models.txt", text)
    }
    fn codec(&self) -> &dyn CodecContract {
        &FakeCodec
    }
}

struct FakeTransport {
    supports: &'static [Feature],
}

impl TransportBackend for FakeTransport {
    fn id(&self) -> &'static str {
        "faketransport"
    }
    fn description(&self) -> &'static str {
        "test"
    }
    fn requires(&self) -> &'static [ModelCap] {
        &[ModelCap::JsonCodec, ModelCap::FormModels]
    }
    fn supports(&self) -> &'static [Feature] {
        self.supports
    }
    fn templates(&self) -> &'static [Template] {
        &[]
    }
    fn emit_client(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let mut text = String::new();
        for op in &cx.ir.operations {
            text.push_str(&format!("fn {}\n", cx.naming().operation_name(&op.name)));
            text.push_str(&cx.after_operation(op)?);
        }
        out.add("client.txt", text)
    }
}

const TYPE_FEATURES_BUT_STRING_ENUM: &[Feature] = &[Feature::Constraints];

static FULL_MODELS: FakeModels = FakeModels {
    supports: &[Feature::StringEnum],
    provides: &[ModelCap::JsonCodec, ModelCap::FormModels],
};
static WEAK_MODELS: FakeModels = FakeModels {
    supports: TYPE_FEATURES_BUT_STRING_ENUM,
    provides: &[ModelCap::JsonCodec],
};

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[allow(dead_code)]
struct FakeOptions {
    /// Required, to test the schema check.
    package: String,
    #[serde(default)]
    level: Option<u8>,
}

struct FakeLang {
    models: &'static [&'static dyn ModelBackend],
    transports: &'static [&'static dyn TransportBackend],
    formatter: Option<&'static str>,
}

static FULL_TRANSPORT: FakeTransport = FakeTransport {
    supports: &[Feature::JsonResponse, Feature::PathParams],
};
static WEAK_TRANSPORT: FakeTransport = FakeTransport {
    supports: &[Feature::JsonResponse],
};

impl LanguagePlugin for FakeLang {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn description(&self) -> &'static str {
        "test language"
    }
    fn naming(&self) -> &dyn Naming {
        &FakeNaming
    }
    fn type_mapper(&self) -> &dyn TypeMapper {
        &FakeTypes
    }
    fn model_backends(&self) -> &[&'static dyn ModelBackend] {
        self.models
    }
    fn transport_backends(&self) -> &[&'static dyn TransportBackend] {
        self.transports
    }
    fn options_schema(&self) -> schemars::Schema {
        schemars::schema_for!(FakeOptions)
    }
    fn templates(&self) -> &'static [Template] {
        &[]
    }
    fn comment_style(&self, path: &str) -> Option<CommentStyle> {
        path.ends_with(".txt").then_some(CommentStyle::Line("#"))
    }
    fn emit_project(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let o: FakeOptions = cx.options()?;
        let files: Vec<&str> = out.paths().collect();
        out.add(
            "project.json",
            format!("{{\"package\": {:?}, \"files\": {files:?}}}", o.package),
        )
    }
    fn format(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        if let Some(program) = self.formatter {
            let formatter = Formatter {
                program,
                in_place: &[],
                stdin: &[],
                keep_paths: false,
            };
            format_with(cx, out, &formatter, |p| p.ends_with(".txt"));
        }
        Ok(())
    }
}

static GOOD: FakeLang = FakeLang {
    models: &[&FULL_MODELS],
    transports: &[&FULL_TRANSPORT],
    formatter: None,
};

struct Recorder;
impl Extension for Recorder {
    fn id(&self) -> &'static str {
        "recorder"
    }
    fn description(&self) -> &'static str {
        "records hook calls"
    }
    fn before_models(&self, _: &EmitCtx, out: &mut Output) -> Result<()> {
        out.add("hooks/before_models.txt", "before\n")
    }
    fn after_type(&self, _: &EmitCtx, id: &TypeId, _: &TypeDef) -> Result<Option<String>> {
        Ok(Some(format!("after_type {id}\n")))
    }
    fn after_operation(&self, _: &EmitCtx, op: &Operation) -> Result<Option<String>> {
        Ok(Some(format!("after_operation {}\n", op.id)))
    }
    fn extra_files(&self, _: &EmitCtx, out: &mut Output) -> Result<()> {
        out.add("hooks/extra.txt", "extra\n")
    }
}

static RECORDER: Recorder = Recorder;

#[derive(Default, serde::Deserialize, schemars::JsonSchema)]
struct TunedOptions {
    /// How many.
    #[serde(default)]
    limit: Option<u8>,
    #[serde(default)]
    mode: TunedMode,
    #[serde(default)]
    entries: Vec<TunedEntry>,
}

#[derive(Default, Clone, Copy, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
enum TunedMode {
    #[default]
    Plain,
    Fancy,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[allow(dead_code)]
struct TunedEntry {
    name: String,
}

struct Tuned;
impl Extension for Tuned {
    fn id(&self) -> &'static str {
        "tuned"
    }
    fn description(&self) -> &'static str {
        "has options and a template"
    }
    fn options_schema(&self) -> Option<schemars::Schema> {
        Some(schemars::schema_for!(TunedOptions))
    }
    fn templates(&self) -> &'static [Template] {
        &[Template {
            name: "tuned/note.txt.jinja",
            source: "{# geirs:template tuned/note.txt.jinja v1 #}\nlimit={{ limit }} mode={{ mode }} entries={{ entries }}\n",
        }]
    }
    fn extra_files(&self, cx: &EmitCtx, out: &mut Output) -> Result<()> {
        let o: TunedOptions = cx.extension_options("tuned")?;
        let view = serde_json::json!({
            "limit": o.limit.unwrap_or(10),
            "mode": match o.mode {
                TunedMode::Plain => "plain",
                TunedMode::Fancy => "fancy",
            },
            "entries": o.entries.len(),
        });
        out.add("tuned.txt", cx.render("tuned/note.txt.jinja", &view)?)
    }
}

static TUNED: Tuned = Tuned;

fn registry(lang: &'static FakeLang) -> Registry {
    Registry {
        languages: vec![lang],
        extensions: vec![&RECORDER, &TUNED],
    }
}

fn target(extra: &str) -> Target {
    let text =
        format!("[[targets]]\nlanguage = \"fake\"\nmodels = \"fakemodels\"\nout = \"o\"\n{extra}");
    Config::parse(&text).unwrap().targets.remove(0)
}

#[test]
fn generates_with_hooks_and_headers() {
    let t = target(
        "transport = \"faketransport\"\n[targets.options]\npackage = \"p\"\n[targets.extensions.recorder]\n",
    );
    let g = generate(&ir(), &t, &registry(&GOOD)).unwrap();
    let paths: Vec<&str> = g.output.paths().collect();
    assert_eq!(
        paths,
        [
            "client.txt",
            "hooks/before_models.txt",
            "hooks/extra.txt",
            "models.txt",
            "project.json"
        ]
    );
    let models = g.output.get("models.txt").unwrap();
    assert!(models.starts_with("# Generated by geirs "), "{models}");
    assert!(models.contains("model Pet\nafter_type Pet\n"), "{models}");
    assert!(
        g.output
            .get("client.txt")
            .unwrap()
            .contains("fn get_pet\nafter_operation get_pet\n")
    );
    // emit_project runs last and sees the other files; JSON gets no header.
    let project = g.output.get("project.json").unwrap();
    assert!(project.starts_with("{\"package\": \"p\""), "{project}");
    assert!(project.contains("hooks/extra.txt"));
}

#[test]
fn capability_mismatch_names_features_and_sources() {
    static WEAK: FakeLang = FakeLang {
        models: &[&WEAK_MODELS],
        transports: &[&WEAK_TRANSPORT],
        formatter: None,
    };
    let t = target("transport = \"faketransport\"\n[targets.options]\npackage = \"p\"\n");
    let Err(GenerateError::Diagnostics(d)) = generate(&ir(), &t, &registry(&WEAK)) else {
        panic!("expected capability errors");
    };
    let msgs: Vec<String> = d
        .iter()
        .map(|d| format!("{}: {}", d.code, d.message))
        .collect();
    assert!(
        msgs.iter().all(|m| m.starts_with("E-CAPABILITY-MISSING")),
        "{msgs:#?}"
    );
    // A type feature the model backend lacks, with its spec location.
    assert!(
        msgs.iter().any(|m| m
            .contains("model backend `fakemodels` does not support `string_enum`")
            && m.contains("#/components/schemas/Pet/properties/kind")),
        "{msgs:#?}"
    );
    // An operation feature the transport lacks.
    assert!(
        msgs.iter().any(
            |m| m.contains("transport `faketransport` does not support `path_params`")
                && m.contains("#/paths/~1pets~1{id}/get/parameters/0")
        ),
        "{msgs:#?}"
    );
    // requires ⊄ provides.
    assert!(
        msgs.iter().any(|m| m.contains("requires `form_models`")),
        "{msgs:#?}"
    );
    // With transport = "none", only type features are checked.
    let t = target("transport = \"none\"\n[targets.options]\npackage = \"p\"\n");
    let Err(GenerateError::Diagnostics(d)) = generate(&ir(), &t, &registry(&WEAK)) else {
        panic!("expected the string_enum error");
    };
    assert_eq!(d.len(), 1, "{d:?}");
}

#[test]
fn options_are_validated_against_the_merged_schema() {
    let t = target(
        "transport = \"none\"\n[targets.options]\nlevel = 300\nvalidation = \"maybe\"\nbogus = 1\n",
    );
    let Err(GenerateError::Options(errors)) = generate(&ir(), &t, &registry(&GOOD)) else {
        panic!("expected option errors");
    };
    let all = errors.join("\n");
    assert!(all.contains("package"), "missing required option: {all}");
    assert!(all.contains("/level"), "{all}");
    assert!(all.contains("/validation"), "{all}");
    assert!(all.contains("bogus"), "{all}");
}

#[test]
fn unknown_plugins_are_reported() {
    let reg = registry(&GOOD);
    let t = Config::parse("[[targets]]\nlanguage='cobol'\nmodels='x'\ntransport='none'\nout='o'")
        .unwrap()
        .targets
        .remove(0);
    assert!(matches!(
        generate(&ir(), &t, &reg),
        Err(GenerateError::UnknownLanguage { .. })
    ));
    let t = target("transport = \"carrier-pigeon\"\n[targets.options]\npackage = \"p\"\n");
    let e = generate(&ir(), &t, &reg).unwrap_err().to_string();
    assert!(e.contains("faketransport") && e.contains("\"none\""), "{e}");
    let t = target(
        "transport = \"none\"\n[targets.options]\npackage = \"p\"\n[targets.extensions.nope]\n",
    );
    assert!(matches!(
        generate(&ir(), &t, &reg),
        Err(GenerateError::UnknownExtension(_))
    ));
}

#[test]
fn formatter_missing_and_failing_are_warnings() {
    static MISSING: FakeLang = FakeLang {
        models: &[&FULL_MODELS],
        transports: &[&FULL_TRANSPORT],
        formatter: Some("geirs-no-such-formatter"),
    };
    static FAILING: FakeLang = FakeLang {
        models: &[&FULL_MODELS],
        transports: &[&FULL_TRANSPORT],
        formatter: Some("false"),
    };
    let t = target("transport = \"none\"\n[targets.options]\npackage = \"p\"\n");
    let g = generate(&ir(), &t, &registry(&MISSING)).unwrap();
    let codes: Vec<&str> = g.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["W-FORMATTER-MISSING"]);
    let g = generate(&ir(), &t, &registry(&FAILING)).unwrap();
    assert!(g.diagnostics.iter().all(|d| d.code == "W-FORMATTER-FAILED"));
    assert!(!g.diagnostics.is_empty());
    // Files are kept unformatted.
    assert!(g.output.get("models.txt").unwrap().contains("model Pet"));
}

#[test]
fn an_extension_owns_its_options_table_and_templates() {
    let reg = registry(&GOOD);
    let base = "transport = \"none\"\n[targets.options]\npackage = \"p\"\n";
    let enabled = format!("{base}[targets.extensions.tuned]\n");
    let g = generate(&ir(), &target(&enabled), &reg).unwrap();
    assert_eq!(
        g.output.get("tuned.txt").unwrap().lines().last().unwrap(),
        "limit=10 mode=plain entries=0",
        "an empty table enables it with the defaults"
    );
    let set = format!(
        "{base}[targets.extensions.tuned]\nlimit = 3\nmode = \"fancy\"\n[[targets.extensions.tuned.entries]]\nname = \"a\"\n"
    );
    let g = generate(&ir(), &target(&set), &reg).unwrap();
    assert!(
        g.output
            .get("tuned.txt")
            .unwrap()
            .ends_with("limit=3 mode=fancy entries=1\n")
    );
    for (bad, needle) in [
        ("limit = 3\nbogus = 1\n", "extensions.tuned"),
        ("mode = \"loud\"\n", "extensions.tuned.mode"),
        (
            "[[targets.extensions.tuned.entries]]\nnickname = \"a\"\n",
            "\"name\" is a required property",
        ),
    ] {
        let text = format!("{base}[targets.extensions.tuned]\n{bad}");
        let Err(GenerateError::Options(errors)) = generate(&ir(), &target(&text), &reg) else {
            panic!("expected option errors for {bad}");
        };
        let all = errors.join("\n");
        assert!(all.contains(needle), "{bad}: {errors:?}");
        if bad.contains("bogus") {
            assert!(all.contains("bogus"), "{errors:?}");
        }
    }
    // The language's options table does not take extension keys.
    let misplaced = format!("{base}limit = 3\n");
    assert!(matches!(
        generate(&ir(), &target(&misplaced), &reg),
        Err(GenerateError::Options(_))
    ));
    // An extension without a schema takes an empty table only.
    let text = format!("{base}[targets.extensions.recorder]\nx = 1\n");
    let Err(GenerateError::Options(errors)) = generate(&ir(), &target(&text), &reg) else {
        panic!("expected an options error");
    };
    assert!(
        errors.join("\n").contains("extensions.recorder"),
        "{errors:?}"
    );
}

#[test]
fn extension_templates_stay_under_their_id() {
    struct Squatter;
    impl Extension for Squatter {
        fn id(&self) -> &'static str {
            "squatter"
        }
        fn description(&self) -> &'static str {
            "ships a template outside its id"
        }
        fn templates(&self) -> &'static [Template] {
            &[Template {
                name: "fake/project.txt.jinja",
                source: "{# geirs:template fake/project.txt.jinja v1 #}\n",
            }]
        }
    }
    static SQUATTER: Squatter = Squatter;
    let mut reg = registry(&GOOD);
    reg.extensions.push(&SQUATTER);
    let t =
        "transport = \"none\"\n[targets.options]\npackage = \"p\"\n[targets.extensions.squatter]\n";
    let e = generate(&ir(), &target(t), &reg).unwrap_err().to_string();
    assert!(e.contains("not under `squatter/`"), "{e}");
}

const TUPLE_SPEC: &str = r##"
openapi: 3.1.0
info: {title: fake, version: "1"}
paths: {}
components:
  schemas:
    Pair:
      type: array
      prefixItems: [{type: integer}, {type: integer}]
      items: false
      minItems: 2
"##;

fn collisions(d: &geirs_core::Diagnostics) -> Vec<String> {
    d.iter()
        .filter(|d| d.code == "E-NAME-COLLISION")
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn per_target_renames_are_checked_for_tuple_items() {
    let loaded = geirs_openapi::load_bytes(TUPLE_SPEC.as_bytes(), None);
    let doc = loaded.document.unwrap();

    let names: indexmap::IndexMap<String, String> = [
        ("field:Pair.0".to_owned(), "same".to_owned()),
        ("field:Pair.1".to_owned(), "same".to_owned()),
    ]
    .into();
    let top = geirs_normalize::normalize(
        &doc,
        &geirs_normalize::Options {
            names,
            ..Default::default()
        },
    );
    let expected = collisions(&top.diagnostics);
    assert_eq!(expected.len(), 1, "{:?}", top.diagnostics);

    let ir = geirs_normalize::normalize(&doc, &Default::default()).ir;
    let t = target(
        "transport = \"none\"\n[targets.options]\npackage = \"p\"\n[targets.names]\n\"field:Pair.0\" = \"same\"\n\"field:Pair.1\" = \"same\"\n",
    );
    let Err(GenerateError::Diagnostics(d)) = generate(&ir, &t, &registry(&GOOD)) else {
        panic!("expected a name collision");
    };
    assert_eq!(collisions(&d), expected);
}
