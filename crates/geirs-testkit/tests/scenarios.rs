//! The conformance corpus is valid against its specs and covers them:
//! every operation of every fixture spec has a scenario, Acme has its
//! representative set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::collections::BTreeSet;

use geirs_testkit::generate::{Streaming, usable_fixtures_with};
use geirs_testkit::scenario::{
    Body, Part, PartValue, check_file, is_base64, load_dir, scenarios_dir,
};

fn bodies(s: &geirs_testkit::scenario::Scenario) -> Vec<&Body> {
    let mut v: Vec<&Body> = Vec::new();
    v.extend(s.input.body.as_ref());
    v.extend(s.request.body.as_ref());
    v.extend(s.response.body.as_ref());
    v
}

#[test]
fn corpus_is_valid_and_covers_every_operation() {
    let files = load_dir(&scenarios_dir()).unwrap();
    let fixtures = usable_fixtures_with(Streaming::Include);
    let mut errors = Vec::new();
    let mut seen_specs = BTreeSet::new();
    for (path, file) in &files {
        let stem = path.file_stem().unwrap().to_string_lossy();
        assert_eq!(
            stem,
            file.spec,
            "{}: file name must be the spec name",
            path.display()
        );
        let Some((_, ir)) = fixtures.iter().find(|(f, _)| f.name == file.spec) else {
            errors.push(format!("{}: unknown spec `{}`", path.display(), file.spec));
            continue;
        };
        seen_specs.insert(file.spec.clone());
        errors.extend(
            check_file(file, ir)
                .into_iter()
                .map(|e| format!("{}/{e}", file.spec)),
        );
        for s in &file.scenarios {
            for b in bodies(s) {
                let bad = match b {
                    Body::BytesBase64(b) => !is_base64(b),
                    Body::Multipart(parts) => parts.iter().any(|Part { value, .. }| {
                        matches!(value, PartValue::BytesBase64(b) if !is_base64(b))
                    }),
                    _ => false,
                };
                if bad {
                    errors.push(format!("{}/{}: invalid base64", file.spec, s.name));
                }
            }
        }
        if file.spec == "acme" {
            assert!(file.scenarios.len() >= 8, "acme needs a representative set");
        } else {
            for op in &ir.operations {
                if !file.scenarios.iter().any(|s| op.id == s.operation) {
                    errors.push(format!(
                        "{}: operation `{}` has no scenario",
                        file.spec, op.id
                    ));
                }
            }
        }
    }
    for (f, ir) in &fixtures {
        if !ir.operations.is_empty() && !seen_specs.contains(&f.name) {
            errors.push(format!(
                "fixture `{}` has operations but no scenario file",
                f.name
            ));
        }
    }
    assert!(errors.is_empty(), "{errors:#?}");
}

// ---------------------------------------------------------------------------
// Acme: every operation shape is exercised by some scenario
// ---------------------------------------------------------------------------

use geirs_core::{Ir, Operation, Response, StatusCode, TypeKind, TypeRef};
use geirs_testkit::scenario::Scenario;

/// The serde name of an IR enum value (`"query"`, `"deep_object"`, `"json"`).
fn tag<T: serde::Serialize>(value: &T) -> String {
    match serde_json::to_value(value).unwrap() {
        serde_json::Value::String(s) => s,
        serde_json::Value::Object(o) => o["kind"].as_str().unwrap().to_owned(),
        other => other.to_string(),
    }
}

fn type_feature(ir: &Ir, ty: &TypeRef) -> String {
    match ty {
        TypeRef::Named { id } => match ir.type_def(id).map(|d| &d.kind) {
            Some(TypeKind::Struct(_)) => "struct".into(),
            Some(TypeKind::Enum(_)) => "enum".into(),
            Some(TypeKind::TaggedUnion(_)) => "tagged_union".into(),
            Some(TypeKind::UntaggedUnion(_)) => "untagged_union".into(),
            Some(TypeKind::Tuple(_)) => "tuple".into(),
            Some(TypeKind::Alias(a)) => type_feature(ir, &a.target),
            None => "unknown".into(),
        },
        TypeRef::Array { items } => format!("array<{}>", type_feature(ir, items)),
        TypeRef::Map { .. } => "map".into(),
        TypeRef::Nullable { inner } => type_feature(ir, inner),
        TypeRef::Primitive(p) => {
            let v = serde_json::to_value(p).unwrap();
            match v["format"].as_str() {
                Some(f) => format!("{}/{f}", v["type"].as_str().unwrap()),
                None => v["type"].as_str().unwrap().to_owned(),
            }
        }
    }
}

fn response_feature(r: &Response) -> String {
    let class = if r.status.is_success() {
        "2xx"
    } else {
        "error"
    };
    let kind = r
        .contents
        .first()
        .map_or("empty".to_owned(), |c| tag(&c.kind));
    format!("response:{class}:{kind}")
}

fn several_2xx(op: &Operation) -> bool {
    let successes = op.responses.iter().filter(|r| r.status.is_success());
    successes.count() > 1
}

/// The declared response a status selects: exact code, then range, then
/// `default`.
fn declared(op: &Operation, status: u16) -> Option<&Response> {
    let exact = op
        .responses
        .iter()
        .find(|r| r.status == StatusCode::Code { code: status });
    let range = || {
        op.responses.iter().find(|r| {
            r.status
                == StatusCode::Range {
                    first_digit: u8::try_from(status / 100).unwrap(),
                }
        })
    };
    let default = || {
        op.responses
            .iter()
            .find(|r| r.status == StatusCode::Default)
    };
    exact.or_else(range).or_else(default)
}

/// Shape features of an operation: what a transport must handle to call it.
fn operation_features(ir: &Ir, op: &Operation) -> BTreeSet<String> {
    let mut f = BTreeSet::new();
    f.insert(format!("method:{}", tag(&op.method)));
    for p in &op.params {
        f.insert(format!(
            "param:{}:{}:{}",
            tag(&p.location),
            tag(&p.style),
            type_feature(ir, &p.ty)
        ));
    }
    if let Some(b) = &op.body {
        for c in &b.contents {
            f.insert(format!("body:{}", tag(&c.kind)));
        }
    }
    for r in &op.responses {
        f.insert(response_feature(r));
    }
    if several_2xx(op) {
        f.insert("response:several_2xx".into());
    }
    for req in &op.security {
        if req.schemes.is_empty() {
            f.insert("auth:anonymous".into());
        }
        for s in &req.schemes {
            f.insert(format!("auth:{}", s.scheme));
        }
    }
    f
}

/// The features one scenario exercises (a subset of its operation's).
fn scenario_features(ir: &Ir, op: &Operation, s: &Scenario) -> BTreeSet<String> {
    let mut f = BTreeSet::new();
    f.insert(format!("method:{}", tag(&op.method)));
    for p in &op.params {
        if s.input.params.contains_key(&p.wire_name) {
            f.insert(format!(
                "param:{}:{}:{}",
                tag(&p.location),
                tag(&p.style),
                type_feature(ir, &p.ty)
            ));
        }
    }
    if let (Some(b), Some(_)) = (&op.body, &s.input.body) {
        let chosen = b
            .contents
            .iter()
            .find(|c| s.input.content_type.as_deref() == Some(c.content_type.as_str()))
            .or(b.contents.first());
        if let Some(c) = chosen {
            f.insert(format!("body:{}", tag(&c.kind)));
        }
    }
    match declared(op, s.response.status) {
        Some(r) => {
            f.insert(response_feature(r));
            if r.status.is_success() && several_2xx(op) {
                f.insert("response:several_2xx".into());
            }
        }
        None => {
            f.insert("response:undeclared".into());
        }
    }
    if s.input.auth.is_empty() {
        if op.security.iter().any(|r| r.schemes.is_empty()) {
            f.insert("auth:anonymous".into());
        }
    } else {
        f.extend(s.input.auth.keys().map(|k| format!("auth:{k}")));
    }
    f
}

#[test]
fn acme_operation_shapes_are_covered() {
    let files = load_dir(&scenarios_dir()).unwrap();
    let (_, file) = files.iter().find(|(_, f)| f.spec == "acme").unwrap();
    let ir = geirs_testkit::normalize_fixture_by_name("acme").unwrap();

    let mut needed: BTreeSet<String> = BTreeSet::new();
    let mut example = std::collections::BTreeMap::new();
    for op in &ir.operations {
        for feat in operation_features(&ir, op) {
            example.entry(feat.clone()).or_insert_with(|| op.id.clone());
            needed.insert(feat);
        }
    }
    // A status no response declares (the client's fallback error path).
    needed.insert("response:undeclared".into());
    example.insert("response:undeclared".into(), "any".into());

    let mut covered = BTreeSet::new();
    for s in &file.scenarios {
        let op = ir.operations.iter().find(|o| o.id == s.operation).unwrap();
        covered.extend(scenario_features(&ir, op, s));
    }
    let missing: Vec<String> = needed
        .difference(&covered)
        .map(|f| format!("{f} (e.g. `{}`)", example[f]))
        .collect();
    assert!(
        missing.is_empty(),
        "Acme shape features no scenario in acme.yaml exercises:\n{missing:#?}"
    );
    // The set is not trivially small: it tracks the spec.
    assert!(needed.len() >= 25, "only {} features", needed.len());

    // The representative operation: every documented status has a scenario.
    let op = ir
        .operations
        .iter()
        .find(|o| o.id == "confirm_delivery")
        .unwrap();
    for r in &op.responses {
        let StatusCode::Code { code } = r.status else {
            panic!("confirm_delivery: expected exact statuses");
        };
        assert!(
            file.scenarios
                .iter()
                .any(|s| op.id == s.operation && s.response.status == code),
            "confirm_delivery: documented status {code} has no scenario"
        );
    }
}
