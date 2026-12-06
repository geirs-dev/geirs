//! The `httpx2` transport: output snapshots (`pyproject.toml` and
//! `client.py`; the models are snapshotted by `generate.rs`), determinism,
//! options and the rules of the generated client.
//!
//! Snapshots are the formatted text, so they need `ruff` (skipped, or
//! failed under `GEIRS_REQUIRE_TOOLCHAINS=1`, without it).

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::Ir;
use geirs_plugin::{GenerateError, Generated, TransportBackend, generate};
use geirs_testkit::generate::{
    KEEP_DEPRECATED, Streaming, snapshot_fixtures, spec_ir, spec_ir_with, target,
    usable_fixtures_with, with_operations,
};
use geirs_testkit::toolchain::RUFF;
use geirs_testkit::{normalize_fixture_by_name, snapshot_name};

fn client_target(options: &str) -> geirs_config::Target {
    target(
        "python",
        "pydantic2",
        "httpx2",
        &format!("package = \"pkg\"\n{options}"),
    )
}

fn try_run(ir: &Ir, options: &str) -> Result<Generated, GenerateError> {
    generate(ir, &client_target(options), &geirs_registry::registry())
}

fn run(ir: &Ir, options: &str) -> Generated {
    try_run(ir, options).unwrap_or_else(|e| panic!("{e:#?}"))
}

fn client(g: &Generated) -> String {
    g.output.get("src/pkg/client.py").unwrap().to_owned()
}

fn fixture(name: &str) -> Ir {
    normalize_fixture_by_name(name).unwrap_or_else(|| panic!("no fixture {name}"))
}

/// The text of a transport snapshot: the project file and the client.
fn snapshot(g: &Generated) -> String {
    let mut s = String::new();
    for path in [
        "pyproject.toml",
        "src/pkg/client.py",
        "src/pkg/_transport_runtime.py",
    ] {
        s.push_str(&format!(
            "=== {path} ===\n{}\n",
            g.output.get(path).unwrap()
        ));
    }
    s
}

#[test]
fn output_snapshots() {
    if !RUFF.ensure("python httpx2 output snapshots") {
        return;
    }
    let all = with_operations(usable_fixtures_with(Streaming::Include));
    snapshot_fixtures(&all, 14, |f, ir| {
        let g = run(ir, "");
        assert!(g.diagnostics.is_empty(), "{}: {:?}", f.name, g.diagnostics);
        insta::assert_snapshot!(format!("{}-httpx2", snapshot_name(f)), snapshot(&g));
    });
}

#[test]
fn byte_identical_on_a_second_run() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        let a = run(&ir, "");
        let b = run(&ir, "");
        assert!(a.output == b.output, "{} is not deterministic", f.name);
    }
}

#[test]
fn every_fixture_with_operations_gets_a_client_and_the_dependency() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        let g = run(&ir, "");
        let toml = g.output.get("pyproject.toml").unwrap();
        assert!(toml.contains("\"httpx2>=2.16,<3\","), "{}: {toml}", f.name);
        let c = client(&g);
        assert!(c.contains("class Client:"), "{}", f.name);
        assert!(c.contains("class AsyncClient:"), "{}", f.name);
        for op in &ir.operations {
            let name = geirs_lang_python::naming::value_name(&op.name);
            assert!(
                c.contains(&format!("    def {name}(")),
                "{}: {name}",
                f.name
            );
            assert!(
                c.contains(&format!("    async def {name}(")),
                "{}: {name}",
                f.name
            );
        }
    }
}

#[test]
fn httpx2_needs_python_311() {
    let ir = fixture("security-schemes");
    let g = run(&ir, "");
    let toml = g.output.get("pyproject.toml").unwrap();
    assert!(toml.contains("requires-python = \">=3.11\""), "{toml}");
    assert!(toml.contains("target-version = \"py311\""), "{toml}");
    let g = run(&ir, "python = \"3.12\"");
    assert!(
        g.output
            .get("pyproject.toml")
            .unwrap()
            .contains("requires-python = \">=3.12\"")
    );
    // Type parameter syntax from 3.12 on.
    let runtime = g.output.get("src/pkg/_transport_runtime.py").unwrap();
    assert!(runtime.contains("def _lookup[T]("), "{runtime}");
    assert!(!runtime.contains("TypeVar"));
    let err = try_run(&ir, "python = \"3.10\"").unwrap_err();
    assert!(err.to_string().contains("python"), "{err}");
    // Models-only targets default to 3.11 too.
    let models = generate(
        &ir,
        &target("python", "pydantic2", "none", "package = \"pkg\""),
        &geirs_registry::registry(),
    )
    .unwrap();
    assert!(
        models
            .output
            .get("pyproject.toml")
            .unwrap()
            .contains("requires-python = \">=3.11\"")
    );
}

#[test]
fn sync_and_async_options() {
    let ir = fixture("security-schemes");
    let c = run(&ir, "async = false");
    assert!(client(&c).contains("class Client:"));
    assert!(!client(&c).contains("class AsyncClient"));
    assert!(!client(&c).contains("async def"));
    let c = run(&ir, "sync = false");
    assert!(!client(&c).contains("class Client:"));
    assert!(client(&c).contains("class AsyncClient:"));
    assert!(client(&c).contains("    async def no_auth("));
    let err = try_run(&ir, "sync = false\nasync = false").unwrap_err();
    assert!(err.to_string().contains("enable at least one"), "{err}");
    let err = try_run(&ir, "blocking = true").unwrap_err();
    assert!(matches!(err, GenerateError::Options(_)), "{err}");
}

#[test]
fn both_clients_come_from_one_template() {
    let ir = fixture("client-shapes");
    let c = client(&run(&ir, ""));
    // The same method, once blocking and once async.
    assert!(c.contains("    def put_optional(\n"), "{c}");
    assert!(c.contains("    async def put_optional(\n"), "{c}");
    assert!(
        c.contains("            self._send(request, request_options),\n"),
        "{c}"
    );
    assert!(
        c.contains("            await self._send(request, request_options),\n"),
        "{c}"
    );
    let templates: Vec<&str> = geirs_lang_python::transports::httpx2::Httpx2Backend
        .templates()
        .iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(
        templates,
        [
            "httpx2/client.py.jinja",
            "httpx2/_transport_runtime.py.jinja",
            "httpx2/class.py.jinja",
            "httpx2/operation.py.jinja",
            "httpx2/typed_dict.py.jinja"
        ]
    );
}

#[test]
fn templates_never_name_the_model_library() {
    // The models are reached only through the codec's snippets.
    for t in geirs_lang_python::transports::httpx2::Httpx2Backend.templates() {
        assert!(!t.source.contains("pydantic"), "{}", t.name);
        assert!(!t.source.contains("TypeAdapter"), "{}", t.name);
        assert!(
            !t.source
                .replace("_transport_runtime", "")
                .contains("_model_runtime"),
            "{}",
            t.name
        );
    }
}

#[test]
fn arguments_required_positional_optional_keyword() {
    let c = client(&run(&fixture("client-shapes"), ""));
    // Required ones first, optional keyword-only with a None default.
    assert!(
        c.contains("        id_: int,\n        *,\n        body: models.Small | None = None,\n"),
        "{c}"
    );
    // A required nullable parameter is required and may be None.
    assert!(
        c.contains("        maybe: str | None,\n        *,\n"),
        "{c}"
    );
    // A required boolean is keyword-only (ruff FBT001).
    let ir = spec_ir(
        r#"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /x:
    get:
      operationId: flags
      parameters:
        - {name: on, in: query, required: true, schema: {type: boolean}}
        - {name: id, in: query, required: true, schema: {type: integer}}
      responses: {"204": {description: ok}}
"#,
    );
    let c = client(&run(&ir, ""));
    assert!(
        c.contains("self, id_: int, *, on: bool, request_options"),
        "{c}"
    );
}

#[test]
fn every_method_takes_request_options() {
    // Per-call headers and timeout: a keyword on each method, in both clients, that
    // reaches `_send`; the class is defined once and its name is not free for models.
    let g = run(&fixture("client-shapes"), "");
    let c = client(&g);
    let runtime = g.output.get("src/pkg/_transport_runtime.py").unwrap();
    assert!(c.contains("RequestOptions = _transport_runtime.RequestOptions"));
    assert!(
        runtime.contains("class RequestOptions(typing.TypedDict, total=False):"),
        "{runtime}"
    );
    assert!(
        runtime.contains("    headers: Mapping[str, str]\n"),
        "{runtime}"
    );
    assert!(
        runtime.contains("    timeout: float | httpx2.Timeout | None\n"),
        "{runtime}"
    );
    let methods = c
        .matches("        request_options: RequestOptions | None = None,\n")
        .count();
    let sends = c.matches("self._send(request, request_options),").count();
    assert!(
        methods > 0 && methods == sends,
        "{methods} methods, {sends} sends"
    );
    assert_eq!(runtime.matches("class RequestOptions").count(), 1);
    assert!(!c.contains("class RequestOptions"));
}

#[test]
fn many_inputs_go_into_a_typed_dict() {
    let c = client(&run(&fixture("client-shapes"), ""));
    // Seven required inputs: all of them in `**args`.
    assert!(c.contains("class ManyInputsArgs(typing.TypedDict):"), "{c}");
    assert!(
        c.contains("        **args: typing.Unpack[ManyInputsArgs],\n"),
        "{c}"
    );
    assert!(
        c.contains("    opt: typing.NotRequired[str | None]\n"),
        "{c}"
    );
    assert!(c.contains("to_text(args[\"q1\"])"), "{c}");
    assert!(
        c.contains("None if (opt := args.get(\"opt\")) is None"),
        "{c}"
    );
    // Few required, many optional: the optional ones in `**params`.
    let c = client(&run(&fixture("params-styles"), ""));
    assert!(c.contains("class GetItemParams(typing.TypedDict):"), "{c}");
    assert!(
        c.contains(
            "        x_request_id: uuid.UUID,\n        *,\n        request_options: RequestOptions | None = None,\n        **params: typing.Unpack[GetItemParams],\n"
        ),
        "{c}"
    );
}

#[test]
fn model_names_are_qualified() {
    // Models named like the client's own classes do not clash.
    let ir = spec_ir(
        r##"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /x:
    post:
      operationId: send
      requestBody:
        required: true
        content:
          application/json:
            schema: {$ref: "#/components/schemas/Client"}
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema: {$ref: "#/components/schemas/ApiError"}
components:
  schemas:
    Client: {type: object, properties: {name: {type: string}}}
    ApiError: {type: object, properties: {code: {type: string}}}
"##,
    );
    let c = client(&run(&ir, ""));
    assert!(
        c.contains("from . import _transport_runtime, models"),
        "{c}"
    );
    assert!(c.contains("body: models.Client,"), "{c}");
    assert!(c.contains(") -> models.ApiError:"), "{c}");
    assert!(
        c.contains("TypeAdapter[models.Client](models.Client).dump_json("),
        "{c}"
    );
    assert!(!c.contains("from .models import"), "{c}");
}

#[test]
fn several_request_contents_get_one_method_each() {
    let c = client(&run(&fixture("multipart"), ""));
    assert!(c.contains("    def login(\n"), "{c}");
    assert!(c.contains("    def login_json(\n"), "{c}");
    assert!(c.contains("Sends the body as `application/json`."), "{c}");
    // Inline file parts take the transport's file type.
    assert!(c.contains("        files: list[FilePart],\n"), "{c}");
    // A form-only model is passed as is; files go through the codec.
    assert!(c.contains("self, form: models.UploadForm, *,"), "{c}");
    assert!(
        c.contains("request.upload_part(\"file\", to_upload(form.file), \"application/zip\")"),
        "{c}"
    );
}

#[test]
fn responses_and_errors() {
    let c = client(&run(&fixture("client-shapes"), ""));
    assert!(
        c.contains(") -> ApiResponse[models.Small | models.Job | None]:"),
        "{c}"
    );
    assert!(
        c.contains("{\"4XX\": _decode_2, 503: _text, \"default\": _none},"),
        "{c}"
    );
    let c = client(&run(&fixture("binary-and-text-responses"), ""));
    assert!(c.contains(") -> bytes:"), "{c}");
    assert!(
        c.contains("request.body(body, \"application/octet-stream\")"),
        "{c}"
    );
    assert!(
        c.contains("request.body(body.encode(), \"text/markdown\")"),
        "{c}"
    );
}

#[test]
fn credentials_per_scheme() {
    let g = run(&fixture("security-schemes"), "");
    let c = client(&g);
    let runtime = g.output.get("src/pkg/_transport_runtime.py").unwrap();
    assert!(
        c.contains("class Credentials(typing.TypedDict, total=False):"),
        "{c}"
    );
    assert!(c.contains("    session_cookie: str\n"), "{c}");
    assert!(
        c.contains("        **credentials: typing.Unpack[Credentials],\n"),
        "{c}"
    );
    assert!(
        runtime.contains("\"session_cookie\": (\"cookie\", \"session_token\"),"),
        "{runtime}"
    );
    assert!(
        runtime.contains("\"oauth\": (\"bearer\", \"\"),"),
        "{runtime}"
    );
    assert!(
        c.contains("request.authenticate(\n            self._credentials,\n            [[\"bearer\"], [\"api_key_header\", \"api_key_query\"]],\n            anonymous=False,\n        )")
            || c.contains("[[\"bearer\"], [\"api_key_header\", \"api_key_query\"]], anonymous=False"),
        "{c}"
    );
    assert!(c.contains("anonymous=True"), "{c}");
    // `basic` is declared but no operation uses it.
    assert!(!c.contains("basic: tuple[str, str]"), "{c}");
}

#[test]
fn deprecated_operations_are_marked_when_kept() {
    let spec = std::fs::read_to_string(
        geirs_testkit::fixtures_dir()
            .join("deprecated")
            .join("openapi.yaml"),
    )
    .unwrap();
    let dropped = client(&run(&spec_ir(&spec), "")).to_owned();
    assert!(!dropped.contains("def legacy_list("), "{dropped}");
    assert!(!dropped.contains("import typing_extensions"), "{dropped}");
    let kept = run(&spec_ir_with(&spec, KEEP_DEPRECATED), "");
    let c = client(&kept);
    assert!(
        c.contains(
            "    @typing_extensions.deprecated(\"this operation is deprecated in the API description\")\n    def legacy_list("
        ),
        "{c}"
    );
    assert!(c.contains("import typing_extensions"), "{c}");
    // The spec has deprecated types: the same file-level pragma as models.py.
    assert!(c.contains("# pyright: reportDeprecated=false"), "{c}");
    let plain = client(&run(&fixture("security-schemes"), "")).to_owned();
    assert!(!plain.contains("reportDeprecated"), "{plain}");
}

#[test]
fn validation_checks_bodies_before_sending() {
    let c = client(&run(&fixture("client-shapes"), ""));
    assert!(
        c.contains("TypeAdapter[models.Small](models.Small).validate_python(body)"),
        "{c}"
    );
    let off = client(&run(&fixture("client-shapes"), "validation = \"off\""));
    assert!(!off.contains("validate_python"), "{off}");
}

#[test]
fn read_only_rule_is_the_codecs() {
    // The body goes through `encode_json`, which never writes read-only
    // fields (the conformance scenario checks the wire).
    let c = client(&run(&fixture("defaults-and-examples"), ""));
    assert!(
        c.contains("TypeAdapter[models.Thing](models.Thing).dump_json(\n                body, by_alias=True, exclude_unset=True\n            )")
            || c.contains("TypeAdapter[models.Thing](models.Thing).dump_json(body, by_alias=True, exclude_unset=True)"),
        "{c}"
    );
}

#[test]
fn reserved_words_are_escaped() {
    let c = client(&run(&fixture("reserved-words"), ""));
    assert!(c.contains("    def match_(\n"), "{c}");
    assert!(c.contains("self_: str,"), "{c}");
    assert!(c.contains("class_: str | None = None,"), "{c}");
    // Names the method bodies use are never arguments.
    let ir = spec_ir(
        r#"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /x:
    get:
      operationId: shadows
      parameters:
        - {name: to_text, in: query, schema: {type: string}}
        - {name: request, in: query, schema: {type: string}}
        - {name: item, in: query, schema: {type: array, items: {type: string}}}
        - {name: models, in: header, schema: {type: string}}
      responses: {"204": {description: ok}}
"#,
    );
    let c = client(&run(&ir, ""));
    for name in ["to_text_", "request_", "item_", "models_"] {
        assert!(c.contains(&format!("        {name}: ")), "{name}: {c}");
    }
}

#[test]
fn per_target_names_and_type_overrides() {
    let ir = fixture("client-shapes");
    let config = geirs_config::Config::parse(
        r#"
[[targets]]
language = "python"
models = "pydantic2"
transport = "httpx2"
out = "out"
[targets.options]
package = "pkg"
[targets.names]
"operation:put_optional" = "replace"
[targets.types]
"string:date-time" = { type = "pendulum.DateTime", import = "import pendulum" }
"#,
    )
    .unwrap();
    let g = generate(&ir, &config.targets[0], &geirs_registry::registry()).unwrap();
    let c = client(&g);
    assert!(c.contains("    def replace(\n"), "{c}");
    assert!(!c.contains("def put_optional("), "{c}");
    // `query_styles` has more than five inputs, so `when` is a key of its `**params` dict.
    assert!(
        c.contains("    when: typing.NotRequired[pendulum.DateTime | None]\n"),
        "{c}"
    );
    assert!(c.contains("import pendulum"), "{c}");
}
