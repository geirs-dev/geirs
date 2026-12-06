//! The `reqwest` transport: output snapshots (`Cargo.toml` and
//! `src/client.rs`; the models are snapshotted by `generate.rs`),
//! determinism, options and the rules of the generated client.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::Ir;
use geirs_plugin::{GenerateError, Generated, generate};
use geirs_testkit::generate::{
    KEEP_DEPRECATED, Streaming, snapshot_fixtures, spec_ir, spec_ir_with, target,
    usable_fixtures_with, with_operations,
};
use geirs_testkit::{normalize_fixture_by_name, snapshot_name};

fn client_target(options: &str) -> geirs_config::Target {
    target("rust", "serde", "reqwest", options)
}

fn run(ir: &Ir, options: &str) -> Generated {
    generate(ir, &client_target(options), &geirs_registry::registry())
        .unwrap_or_else(|e| panic!("{e:#?}"))
}

fn client(g: &Generated) -> &str {
    g.output.get("src/client.rs").unwrap()
}

/// The text of a transport snapshot: the manifest and the client.
fn snapshot(g: &Generated) -> String {
    let mut s = String::new();
    for path in ["Cargo.toml", "src/client.rs", "src/client/rt.rs"] {
        s.push_str(&format!(
            "=== {path} ===\n{}\n",
            g.output.get(path).unwrap()
        ));
    }
    s
}

#[test]
fn output_snapshots() {
    let all = with_operations(usable_fixtures_with(Streaming::Include));
    snapshot_fixtures(&all, 14, |f, ir| {
        let g = run(ir, "");
        insta::assert_snapshot!(format!("{}-reqwest", snapshot_name(f)), snapshot(&g));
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
fn tls_and_blocking_options() {
    let ir = normalize_fixture_by_name("params-styles").unwrap();
    let default = run(&ir, "");
    let cargo = default.output.get("Cargo.toml").unwrap();
    assert!(cargo.contains("reqwest = { version = \"0.12\", default-features = false, features = [\"http2\", \"rustls-tls\"] }"), "{cargo}");
    assert!(cargo.contains("bytes = \"1\""));
    assert!(cargo.contains("thiserror = \"2\""));
    // The `multipart` feature is only enabled when a body needs it.
    assert!(!cargo.contains("multipart"));
    let native = run(&ir, "tls = \"native-tls\"");
    let cargo = native.output.get("Cargo.toml").unwrap();
    assert!(cargo.contains("\"native-tls\""), "{cargo}");
    assert!(!cargo.contains("rustls"), "{cargo}");

    let multipart = normalize_fixture_by_name("multipart").unwrap();
    let g = run(&multipart, "");
    assert!(
        g.output
            .get("Cargo.toml")
            .unwrap()
            .contains("\"multipart\"")
    );

    // An unknown TLS backend is an options error; a blocking client is
    // "not supported yet".
    let reg = geirs_registry::registry();
    let e = generate(&ir, &client_target("tls = \"openssl\""), &reg).unwrap_err();
    assert!(matches!(e, GenerateError::Options(_)), "{e:?}");
    let e = generate(&ir, &client_target("blocking = true"), &reg)
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("blocking = true") && e.contains("not supported yet"),
        "{e}"
    );
}

#[test]
fn deprecated_operations_are_dropped_or_marked() {
    let spec = r##"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /old:
    get:
      operationId: old_op
      deprecated: true
      responses: {"200": {description: ok}}
  /new:
    get:
      operationId: new_op
      responses:
        "200":
          description: ok
          content:
            application/json:
              schema: {$ref: "#/components/schemas/Old"}
components:
  schemas:
    Old: {deprecated: true, type: object, properties: {x: {type: string}}}
"##;
    let dropped = run(&spec_ir(spec), "");
    let text = client(&dropped);
    assert!(!text.contains("old_op"), "{text}");
    assert!(
        text.contains("#[allow(deprecated)]\n    pub async fn new_op"),
        "uses a deprecated type: {text}"
    );
    assert!(!text.contains("#[deprecated"), "{text}");

    let kept = run(&spec_ir_with(spec, KEEP_DEPRECATED), "");
    let text = client(&kept);
    assert!(
        text.contains("#[deprecated(note = \"this operation is deprecated in the API description\")]\n    pub async fn old_op"),
        "{text}"
    );
    // Only the operation that uses a deprecated type is allowed to.
    assert_eq!(text.matches("#[allow(deprecated)]").count(), 1, "{text}");
}

#[test]
fn several_request_contents_make_several_methods() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    let g = run(&ir, "");
    let text = client(&g);
    assert!(text.contains("pub async fn login(\n"), "{text}");
    assert!(text.contains("pub async fn login_json("), "{text}");
    assert!(
        text.contains("Sends the body as `application/json`."),
        "{text}"
    );
    // An inline multipart body has one argument per part.
    assert!(
        text.contains("files: Vec<crate::model_runtime::FileUpload>,"),
        "{text}"
    );
    assert!(
        text.contains("meta: Option<crate::models::InlineUploadRequestMeta>"),
        "{text}"
    );
}

#[test]
fn security_alternatives_are_chosen_per_operation() {
    let ir = normalize_fixture_by_name("security-schemes").unwrap();
    let g = run(&ir, "");
    let text = client(&g);
    // One setter per scheme in use; secrets are redacted in Debug.
    assert!(
        text.contains("pub fn auth_session_cookie(mut self"),
        "{text}"
    );
    assert!(text.contains("pub fn auth_bearer(mut self"), "{text}");
    assert!(text.contains("pub fn auth_oauth(mut self"), "{text}");
    assert!(text.contains("<redacted>"));
    // Alternatives in order, all schemes of one together; none left: an error.
    assert!(
        text.contains("alternatives: \"`bearer` or `api_key_header` and `api_key_query`\""),
        "{text}"
    );
    // Anonymous access allowed: no error path for `optional_auth`.
    let optional = text
        .split("pub async fn optional_auth")
        .nth(1)
        .unwrap()
        .split("pub async fn")
        .next()
        .unwrap();
    assert!(!optional.contains("MissingCredentials"), "{optional}");
    // No auth at all: no credentials lookup.
    let public = text
        .split("pub async fn no_auth")
        .nth(1)
        .unwrap()
        .split("pub async fn")
        .next()
        .unwrap();
    assert!(!public.contains("__creds"), "{public}");
}

#[test]
fn every_operation_sends_the_request_options() {
    // Per-call headers and timeout: `with_options` on the client, applied by
    // `rt::send` in every operation; behavior is checked by `toolchain.rs`.
    let ir = normalize_fixture_by_name("client-shapes").unwrap();
    let g = run(&ir, "");
    let text = client(&g);
    assert!(text.contains("pub struct RequestOptions {"), "{text}");
    assert!(
        text.contains("pub fn with_options(&self, options: RequestOptions) -> Self {"),
        "{text}"
    );
    assert!(
        text.contains("pub fn no_timeout(mut self) -> Self {"),
        "{text}"
    );
    let methods = text.matches("    pub async fn ").count();
    let sends = text
        .matches("rt::send(__req, &self.options).await?")
        .count();
    let runtime = g.output.get("src/client/rt.rs").unwrap();
    assert!(runtime.contains("pub async fn send("));
    assert!(
        methods > 0 && methods == sends,
        "{methods} methods, {sends} sends"
    );
    assert!(!text.contains("rt::send(__req).await"), "{text}");
}

#[test]
fn request_options_names_are_reserved() {
    // An operation named like the method keeps its name with a `_`; the
    // client's `RequestOptions` type stays the only one of that name.
    let spec = r##"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /a:
    get:
      operationId: with_options
      parameters:
        - {name: options, in: query, schema: {type: string}}
      responses: {"204": {description: ok}}
"##;
    let g = run(&spec_ir(spec), "");
    let text = client(&g);
    assert!(
        text.contains("pub async fn with_options_(&self, params: WithOptionsParams)"),
        "{text}"
    );
    assert_eq!(text.matches("pub fn with_options(").count(), 1, "{text}");
    assert_eq!(
        text.matches("pub struct RequestOptions").count(),
        1,
        "{text}"
    );
}

#[test]
fn inline_multipart_files_need_the_file_type_in_the_runtime() {
    // No model holds a file: the runtime must still have `FileUpload`,
    // the client's signature uses it.
    let spec = r##"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /up:
    post:
      operationId: up
      requestBody:
        content:
          multipart/form-data:
            schema:
              type: object
              required: [file]
              properties:
                file: {type: string, format: binary}
      responses: {"204": {description: ok}}
"##;
    let g = run(&spec_ir(spec), "");
    assert!(
        g.output
            .get("src/model_runtime.rs")
            .unwrap()
            .contains("pub struct FileUpload"),
        "{}",
        g.output.get("src/model_runtime.rs").unwrap()
    );
    assert!(client(&g).contains("file: crate::model_runtime::FileUpload"));
}

#[test]
fn time_values_in_parameters_use_the_rfc3339_helpers() {
    let spec = r##"
openapi: 3.1.0
info: {title: t, version: "1"}
paths:
  /events:
    get:
      operationId: events
      parameters:
        - {name: since, in: query, required: true, schema: {type: string, format: date-time}}
      responses: {"204": {description: ok}}
"##;
    let ir = spec_ir(spec);
    let g = run(&ir, "datetime = \"time\"");
    assert!(
        g.output
            .get("src/model_runtime.rs")
            .unwrap()
            .contains("pub mod timefmt"),
        "{}",
        g.output.get("src/model_runtime.rs").unwrap()
    );
    let text = client(&g);
    assert!(
        text.contains("crate::model_runtime::to_text(&crate::model_runtime::timefmt::Ser(&__v))"),
        "{text}"
    );
    assert!(g.output.get("Cargo.toml").unwrap().contains("time = {"));
    // The client's types bring their crates.
    let g = run(&ir, "");
    assert!(g.output.get("Cargo.toml").unwrap().contains("chrono = {"));
}

#[test]
fn many_arguments_move_into_an_args_struct() {
    let params: String = (1..=8)
        .map(|i| {
            format!(
                "        - {{name: p{i}, in: query, required: true, schema: {{type: string}}}}\n"
            )
        })
        .collect();
    let spec = format!(
        "openapi: 3.1.0\ninfo: {{title: t, version: \"1\"}}\npaths:\n  /many:\n    get:\n      operationId: many\n      parameters:\n{params}      responses: {{\"204\": {{description: ok}}}}\n"
    );
    let g = run(&spec_ir(&spec), "");
    let text = client(&g);
    assert!(
        text.contains("pub async fn many(&self, args: ManyArgs) -> ApiResult<()>"),
        "{text}"
    );
    assert!(text.contains("pub struct ManyArgs {"), "{text}");
    assert!(text.contains("pub p8: String,"), "{text}");
}

#[test]
fn undocumented_and_documented_error_responses_are_distinct() {
    let ir = normalize_fixture_by_name("binary-and-text-responses").unwrap();
    let g = run(&ir, "");
    let text = client(&g);
    // `export_zip` documents `4XX` (problem+json) and `default` (no body).
    assert!(text.contains("pub enum ExportZipError {"), "{text}");
    assert!(
        text.contains("Status4xx(crate::models::Problem),"),
        "{text}"
    );
    assert!(text.contains("\n    Default,\n"), "{text}");
    assert!(
        text.contains("-> ApiResult<bytes::Bytes, ExportZipError>"),
        "{text}"
    );
    // Declared success headers wrap the result.
    assert!(text.contains("-> ApiResult<Response<String>>"), "{text}");
    // Several success responses: a generated enum.
    let ir = normalize_fixture_by_name("acme").unwrap();
    let g = run(&ir, "");
    let text = client(&g);
    assert!(
        text.contains("pub enum ImportShipmentsResponse {"),
        "{text}"
    );
    assert!(text.contains("Status200("), "{text}");
    assert!(text.contains("Status201("), "{text}");
}
