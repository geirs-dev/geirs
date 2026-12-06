//! The `httpclient` transport: output snapshots (`pom.xml` and the client's
//! files; the models are snapshotted by `generate.rs`), determinism, and the
//! rules of the generated client, checked on the text.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_core::Ir;
use geirs_plugin::{Generated, TransportBackend, generate};
use geirs_testkit::generate::{
    KEEP_DEPRECATED, Streaming, snapshot_fixtures, spec_ir, spec_ir_with, target,
    usable_fixtures_with, with_operations,
};
use geirs_testkit::{normalize_fixture_by_name, snapshot_name};

const EDGES: &str = include_str!("httpclient_specs/edges.yaml");

/// The classes the transport adds (besides per-operation ones).
const CLIENT_CLASSES: &[&str] = &[
    "ApiClient",
    "RequestOptions",
    "ApiException",
    "ApiStatusException",
    "UnexpectedStatusException",
    "ResponseDecodeException",
    "MissingCredentialsException",
    "ApiTransportException",
    "GeirsHttp",
    "SseEvent",
    "EventStream",
    "JsonLines",
];

fn client_target(options: &str) -> geirs_config::Target {
    target("java", "jackson", "httpclient", options)
}

fn run(ir: &Ir, options: &str) -> Generated {
    generate(ir, &client_target(options), &geirs_registry::registry())
        .unwrap_or_else(|e| panic!("{e:#?}"))
}

fn models_only(ir: &Ir) -> Generated {
    generate(
        ir,
        &target("java", "jackson", "none", ""),
        &geirs_registry::registry(),
    )
    .unwrap_or_else(|e| panic!("{e:#?}"))
}

fn class<'g>(g: &'g Generated, class: &str) -> &'g str {
    let suffix = format!("/{class}.java");
    let path = g
        .output
        .paths()
        .find(|p| p.ends_with(&suffix))
        .unwrap_or_else(|| panic!("no {class}.java"));
    g.output.get(path).unwrap()
}

/// The text of a transport snapshot: `pom.xml` and every file the transport
/// adds to the models' output.
fn snapshot(g: &Generated, models: &Generated) -> String {
    let mut s = String::new();
    for path in g
        .output
        .paths()
        .filter(|p| *p == "pom.xml" || (p.ends_with(".java") && !models.output.contains(p)))
    {
        s.push_str(&format!(
            "=== {path} ===\n{}\n",
            g.output.get(path).unwrap()
        ));
    }
    s
}

/// One snapshot per fixture with operations (default options).
#[test]
fn output_snapshots() {
    let all = with_operations(usable_fixtures_with(Streaming::Include));
    snapshot_fixtures(&all, 15, |f, ir| {
        let g = run(ir, "");
        let m = models_only(ir);
        insta::assert_snapshot!(format!("{}-httpclient", snapshot_name(f)), snapshot(&g, &m));
    });
}

#[test]
fn byte_identical_on_a_second_run() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        if ir.operations.is_empty() {
            continue;
        }
        assert!(run(&ir, "").output == run(&ir, "").output, "{}", f.name);
    }
}

#[test]
fn the_models_are_unchanged_but_for_file_uploads() {
    // The transport adds files; the models' own files are the same, except
    // `FileUpload` for inline form bodies with files.
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        if ir.operations.is_empty() {
            continue;
        }
        let g = run(&ir, "");
        let m = models_only(&ir);
        for (path, content) in m.output.files() {
            if path == "pom.xml" {
                continue;
            }
            assert_eq!(g.output.get(path), Some(content), "{}: {path}", f.name);
        }
        for path in g.output.paths() {
            if m.output.contains(path) || path == "pom.xml" {
                continue;
            }
            let class = path.rsplit('/').next().unwrap().trim_end_matches(".java");
            let known = CLIENT_CLASSES.iter().any(|c| class.starts_with(c))
                || class == "FileUpload"
                || class.ends_with("Params")
                || class.ends_with("Response")
                || class.ends_with("Body");
            assert!(known, "{}: unexpected file {path}", f.name);
        }
    }
}

/// The transport must not depend on the model library: its templates never
/// name Jackson; the codec snippets do.
#[test]
fn templates_never_name_the_model_library() {
    for t in geirs_lang_java::HttpclientBackend.templates() {
        for needle in ["jackson", "Jackson", "JsonNode", "GeirsJson", "fasterxml"] {
            assert!(!t.source.contains(needle), "{} names {needle}", t.name);
        }
    }
}

#[test]
fn every_method_has_overloads_with_and_without_options() {
    let g = run(&normalize_fixture_by_name("client-shapes").unwrap(), "");
    let c = class(&g, "ApiClient");
    assert!(c.contains("RequestOptions options) {"), "{c}");
    assert!(
        c.contains(
            "return manyInputs(a, b, q1, q2, q3, q4, xTrace, params, RequestOptions.none());"
        ),
        "{c}"
    );
    assert!(
        c.contains("return manyInputs(a, b, q1, q2, q3, q4, xTrace, null, RequestOptions.none());"),
        "{c}"
    );
    assert!(c.contains("public void queryStyles(String maybe) {"), "{c}");
    let p = class(&g, "QueryStylesParams");
    assert!(p.contains("public final class QueryStylesParams {"), "{p}");
}

#[test]
fn credentials_per_kind_of_scheme() {
    let g = run(&normalize_fixture_by_name("security-schemes").unwrap(), "");
    let c = class(&g, "ApiClient");
    assert!(
        c.contains("public Builder bearerToken(String token)"),
        "{c}"
    );
    assert!(
        c.contains("public Builder apiKey(String scheme, String key)"),
        "{c}"
    );
    assert!(!c.contains("basicAuth"), "{c}");
    assert!(c.contains("geirsAuthorize(_rb, "), "{c}");
    assert!(
        g.output
            .paths()
            .any(|p| p.ends_with("/MissingCredentialsException.java"))
    );
    let g = run(&normalize_fixture_by_name("client-shapes").unwrap(), "");
    let c = class(&g, "ApiClient");
    assert!(
        c.contains("public Builder basicAuth(String user, String password)"),
        "{c}"
    );
    // No scheme in use: no credentials code at all.
    let g = run(&normalize_fixture_by_name("hoisting").unwrap(), "");
    let c = class(&g, "ApiClient");
    assert!(!c.contains("geirsAuthorize"), "{c}");
    assert!(
        !g.output
            .paths()
            .any(|p| p.ends_with("/MissingCredentialsException.java"))
    );
}

#[test]
fn edges_rename_and_qualify() {
    let ir = spec_ir(EDGES);
    let g = run(&ir, "");
    // Models named like the client's classes keep their name; the client's
    // take a number and say so.
    assert!(class(&g, "ApiClient").contains("public record ApiClient("));
    assert!(class(&g, "ApiClient2").contains("public final class ApiClient2 {"));
    assert!(class(&g, "ApiStatusException2").contains("extends ApiException"));
    assert!(
        g.diagnostics
            .iter()
            .any(|d| d.code == "I-NAME-COLLISION" && d.message.contains("ApiClient2")),
        "{:?}",
        g.diagnostics
    );
    let c = class(&g, "ApiClient2");
    // Arguments that clash with the signature's own names, keywords or each
    // other.
    assert!(
        c.contains("GetThingType type, long id, long id2, String url, java.time.OffsetDateTime ctx, String options_, String params_, String class_, java.util.List<Long> ids, GetThingParams params, RequestOptions options)"),
        "{c}"
    );
    // A model named `Builder` is escaped (every record nests a `Builder`).
    assert!(g.output.paths().any(|p| p.ends_with("/Builder_.java")));
    // Response records qualify models named like their nested classes.
    let r = class(&g, "GetClientResponse");
    assert!(r.contains("java.util.List<edges.client.Body> value"), "{r}");
    assert!(r.contains("Status202(edges.client.Status200 value)"), "{r}");
    // An array alias parameter is read through its `value()`.
    assert!(c.contains("for (var _item : _p.value()) {"), "{c}");
    // An operation named like a client member keeps its name: members are
    // prefixed.
    assert!(
        c.contains("public Builder_ send(Holder body, RequestOptions options) {"),
        "{c}"
    );
    // Deprecated models and properties are used under the one allowed
    // suppression.
    assert!(
        c.contains("    @SuppressWarnings(\"deprecation\")\n    public OldThing getOld("),
        "{c}"
    );
    assert!(
        c.contains("    @SuppressWarnings(\"deprecation\")\n    public void postOldForm("),
        "{c}"
    );
    // Without `keep`, the deprecated operation is not in the client.
    assert!(!c.contains("getRetired"), "{c}");
}

#[test]
fn kept_deprecated_operations_are_deprecated() {
    let g = run(&spec_ir_with(EDGES, KEEP_DEPRECATED), "");
    let c = class(&g, "ApiClient2");
    assert!(
        c.contains("     * @deprecated this operation is deprecated in the API description\n     */\n    @Deprecated\n    public void getRetired(RequestOptions options) {"),
        "{c}"
    );
    assert!(
        c.contains("    @Deprecated\n    public void getRetired() {"),
        "{c}"
    );
}

#[test]
fn statuses_are_matched_exact_first_then_ranges_then_default() {
    let g = run(&normalize_fixture_by_name("client-shapes").unwrap(), "");
    let c = class(&g, "ApiClient");
    let at = |s: &str| c.find(s).unwrap_or_else(|| panic!("{s} missing"));
    let body =
        &c[at("public MultiSuccessResponse multiSuccess(Small body, RequestOptions options)")..];
    let exact = body.find("if (_status == 503)").unwrap();
    let range = body.find("if (_status >= 400 && _status <= 499)").unwrap();
    let default = body.find("if (_status < 200 || _status > 299)").unwrap();
    assert!(exact < range && range < default, "{body}");
}

#[test]
fn async_methods_per_option() {
    let ir = normalize_fixture_by_name("client-shapes").unwrap();
    let g = run(&ir, "");
    let c = class(&g, "ApiClient");
    assert!(
        c.contains(
            "public MultiSuccessResponse multiSuccess(Small body, RequestOptions options) {"
        ),
        "{c}"
    );
    assert!(
        c.contains("public java.util.concurrent.CompletableFuture<MultiSuccessResponse> multiSuccessAsync(Small body, RequestOptions options) {"),
        "{c}"
    );
    assert!(
        c.contains("public java.util.concurrent.CompletableFuture<Void> putOptionalAsync("),
        "{c}"
    );
    // Both variants share the request and response helpers.
    assert!(c.contains("return geirsSendAsync(() -> geirsMultiSuccessRequest(body), options, \"multi_success\", this::geirsMultiSuccessResponse);"), "{c}");
    assert!(c.contains("return geirsMultiSuccessResponse(geirsSend(geirsMultiSuccessRequest(body), options, \"multi_success\"));"), "{c}");
    let c = run(&ir, "async = \"sync\"");
    let c = class(&c, "ApiClient");
    assert!(
        !c.contains("public java.util.concurrent.CompletableFuture"),
        "{c}"
    );
    let g = run(&ir, "async = \"async\"");
    let c = class(&g, "ApiClient");
    assert!(c.contains("multiSuccessAsync(Small body)"), "{c}");
    assert!(
        !c.contains("public MultiSuccessResponse multiSuccess("),
        "{c}"
    );
    assert!(
        generate(
            &ir,
            &client_target("async = \"maybe\""),
            &geirs_registry::registry()
        )
        .is_err()
    );
}
