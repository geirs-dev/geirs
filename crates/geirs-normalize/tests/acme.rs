//! Acceptance tests on the Acme spec.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::collections::BTreeMap;

use geirs_config::{Standalone, StandaloneMode};
use geirs_core::{Severity, TagStyle, TypeKind, TypeOrigin, VariantPayload};
use geirs_normalize::{Options, Output, UnionClass, normalize_path};

fn acme(options: &Options) -> Output {
    let (out, diags) = normalize_path(&geirs_testkit::acme_spec(), options);
    assert!(!diags.has_errors(), "{diags:#?}");
    out.expect("Acme loads")
}

#[test]
fn lint_has_no_errors_and_no_warnings() {
    let out = acme(&Options::default());
    let warnings: Vec<(&str, Option<&str>)> = out
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| (d.code.as_str(), d.location.as_deref()))
        .collect();
    assert_eq!(warnings, []);
}

#[test]
fn one_of_classification() {
    let out = acme(&Options::default());
    let unions = &out.report.unions;
    assert_eq!(unions.len(), 16, "{unions:#?}");
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for class in unions.values() {
        let key = match class {
            UnionClass::Nullable => "nullable".to_owned(),
            UnionClass::InternalInferred { tag } => format!("internal:{tag}"),
            UnionClass::InternalAllOf { tag } => format!("internal-allof:{tag}"),
            UnionClass::External => "external".to_owned(),
            other => format!("{other:?}"),
        };
        *counts.entry(key).or_default() += 1;
    }
    let expected: BTreeMap<String, usize> = [
        ("nullable", 7),
        ("internal:type", 3),
        ("internal:op", 1),
        ("internal:kind", 1),
        ("internal-allof:category", 1),
        ("internal-allof:type", 1),
        ("external", 2),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    assert_eq!(counts, expected);

    let class = |name: &str| unions[&format!("#/components/schemas/{name}")].clone();
    assert_eq!(
        class("RouteOperation"),
        UnionClass::InternalAllOf {
            tag: "category".into()
        }
    );
    assert_eq!(
        class("PackageContent"),
        UnionClass::InternalAllOf { tag: "type".into() }
    );
    for name in ["ShipmentError", "WarehouseError"] {
        assert_eq!(class(name), UnionClass::External, "{name}");
    }
    assert!(!unions.values().any(|c| *c == UnionClass::Untagged));

    // The IR agrees with the report.
    let ir = &out.ir;
    let def = |name: &str| &ir.types[name].kind;
    let TypeKind::TaggedUnion(route) = def("RouteOperation") else {
        panic!()
    };
    assert_eq!(
        route.style,
        TagStyle::Internal {
            tag: "category".into()
        }
    );
    let payloads: Vec<_> = route.variants.iter().map(|v| v.payload.clone()).collect();
    for (p, inner) in payloads.iter().zip(["StopOperation", "LegOperation"]) {
        assert_eq!(p, &VariantPayload::Union { id: inner.into() });
    }
    let TypeKind::TaggedUnion(content) = def("PackageContent") else {
        panic!()
    };
    assert_eq!(content.style, TagStyle::Internal { tag: "type".into() });
    let TypeKind::TaggedUnion(error) = def("ShipmentError") else {
        panic!()
    };
    assert_eq!(error.style, TagStyle::External);
    assert!(
        ir.types
            .values()
            .all(|t| !matches!(t.kind, TypeKind::UntaggedUnion(_)))
    );
}

#[test]
fn operations_components_and_standalone() {
    let out = acme(&Options::default());
    let ir = &out.ir;
    assert_eq!(ir.operations.len(), 23);
    let components: Vec<_> = ir
        .types
        .iter()
        .filter(|(_, d)| d.origin == TypeOrigin::Component)
        .map(|(id, _)| id.0.clone())
        .collect();
    assert_eq!(components.len(), 46, "every component schema is in the IR");
    assert_eq!(ir.unreached_components.len(), 6);
    for name in [
        "LegOperation",
        "RouteOperation",
        "StopOperation",
        "TrackerMessage",
    ] {
        assert!(
            ir.unreached_components.iter().any(|s| s.0 == name),
            "{name} is standalone"
        );
    }
}

#[test]
fn standalone_drop_removes_them() {
    let kept = acme(&Options::default()).ir;
    let mut options = Options::default();
    options.filter.standalone = Standalone::Mode(StandaloneMode::Drop);
    let dropped = acme(&options).ir;
    assert!(dropped.unreached_components.is_empty());
    assert_eq!(dropped.operations.len(), 23);
    for id in &kept.unreached_components {
        assert!(!dropped.types.contains_key(id), "{id} should be dropped");
    }
    let components = dropped
        .types
        .values()
        .filter(|d| d.origin == TypeOrigin::Component)
        .count();
    assert_eq!(components, 46 - 6);
}
