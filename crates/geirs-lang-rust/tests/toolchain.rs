//! The Rust toolchain session (`geirs_testkit::session`): every
//! usable fixture, Acme and the deprecated variant on the option sets of
//! `AXES`, as crates of one cargo workspace sharing one target directory.
//! A spec with operations is built with `transport = "reqwest"`, so its
//! models are checked inside the client crate.
//!
//! - build: `cargo clippy --all-targets -- -D warnings` on every unit
//!   (and so on the two crate-local test files below);
//! - round-trip: one harness binary per unit;
//! - behavior: validation (`constraints`, on by default) and the
//!   client's headers, timeout and per-call `RequestOptions`
//!   (`security-schemes`, `reqwest_options.rs.txt`), as `cargo test` inside
//!   the generated crates;
//! - conformance: one runner per scenario file, against `geirs-mock`. The
//!   runners call deprecated operations, so they build without
//!   `-D warnings`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::fmt::Write as _;
use std::path::Path;

use geirs_testkit::conformance::Summary;
use geirs_testkit::generate::{
    KEEP_DEPRECATED, Scratch, Streaming, shared_target_dir, spec_ir_with,
};
use geirs_testkit::matrix::Axis;
use geirs_testkit::scenario::StreamExtras;
use geirs_testkit::session::{Adapter, Phase, Plan, Spec, Unit, run};
use geirs_testkit::toolchain::{CARGO, Language, run_in};

const AXES: &[Axis] = &[
    Axis {
        name: "datetime",
        values: &["", "datetime = \"time\"", "datetime = \"chrono-utc\""],
    },
    Axis {
        name: "uuid",
        values: &["", "uuid = \"string\""],
    },
    Axis {
        name: "map",
        values: &["", "map = \"indexmap\""],
    },
    Axis {
        name: "edition",
        values: &["", "edition = \"2021\""],
    },
    Axis {
        name: "validation",
        values: &["", "validation = \"off\""],
    },
];

/// `constraints` and `security-schemes` host the behavior tests, which
/// need a given option set.
const EVERYWHERE: &[&str] = &[
    "client-shapes",
    "enums",
    "nullable-matrix",
    "tuples",
    "constraints",
    "security-schemes",
];

const DEPRECATED: &str = include_str!("../../../fixtures/specs/deprecated/openapi.yaml");

/// Dropped into a `constraints` crate that validates (the default);
/// `CRATE` stands for the crate's name in code.
const VALIDATE_TEST: &str = r##"
use CRATE::models::Page;
use CRATE::model_runtime::Validate;

fn page(json: &str) -> Page {
    serde_json::from_str(json).unwrap()
}

#[test]
fn valid_values_pass() {
    let p = page(r#"{"items": ["a", "b"], "score": 0.5, "step": 1.5, "slug": "ab-c", "tags": {"k": "v"}}"#);
    assert_eq!(p.validate(), Ok(()));
}

#[test]
fn violations_are_reported_with_their_path() {
    let long = "x".repeat(33);
    let cases = [
        (r#"{"items": ["a", "a"]}"#.to_owned(), "items"),
        (r#"{"items": [""]}"#.to_owned(), "items.0"),
        (r#"{"items": [], "score": 1}"#.to_owned(), "score"),
        (r#"{"items": [], "score": 0}"#.to_owned(), "score"),
        (r#"{"items": [], "step": 0.3}"#.to_owned(), "step"),
        (r#"{"items": [], "slug": "Not A Slug"}"#.to_owned(), "slug"),
        (r#"{"items": [], "tags": {}}"#.to_owned(), "tags"),
        (format!(r#"{{"items": [], "tags": {{"k": "{long}"}}}}"#), "tags.k"),
    ];
    for (json, path) in cases {
        let err = page(&json).validate().unwrap_err();
        assert_eq!(err.path, path, "{json}: {err}");
    }
}
"##;

/// Dropped into the `untagged-union-overlap` crate generated with the
/// default options; `CRATE` stands for the crate's name in code.
const BEST_FIT_TEST: &str = r##"
use std::time::{Duration, Instant};

use CRATE::models::Tree;

#[test]
fn a_deep_recursive_union_decodes_each_level_once() {
    let mut json = r#"{"v":1,"w":2}"#.to_owned();
    for _ in 0..24 {
        json = format!(r#"{{"v":1,"w":2,"next":{json},"extra":true}}"#);
    }
    let start = Instant::now();
    let tree: Tree = serde_json::from_str(&json).unwrap();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(matches!(tree, Tree::BigTree(_)), "{tree:?}");
}
"##;

/// Dropped into the `security-schemes` crate generated with the default
/// options and the `reqwest` transport.
const OPTIONS_TEST: &str = include_str!("reqwest_options.rs.txt");

/// The dev-dependency `OPTIONS_TEST` runs on.
const OPTIONS_TEST_DEPS: &str =
    "\n[dev-dependencies]\ntokio = { version = \"1\", features = [\"rt\", \"macros\"] }\n";

/// `chrono-utc` converts every date-time to UTC, so the cases (offset
/// `+02:00`) cannot round-trip.
fn round_trips(unit: &Unit) -> bool {
    !unit.set.options().contains("chrono-utc")
}

fn validates(unit: &Unit) -> bool {
    unit.spec == "constraints" && !unit.set.options().contains("validation = \"off\"")
}

fn has_best_fit_test(unit: &Unit) -> bool {
    unit.spec == "untagged-union-overlap" && unit.set.id == 0
}

fn has_options_test(unit: &Unit) -> bool {
    unit.spec == "security-schemes" && unit.set.id == 0
}

fn client(unit: &Unit) -> &str {
    unit.output.get("src/client.rs").unwrap()
}

fn failed(out: &geirs_testkit::toolchain::CommandOutput) -> Result<(), String> {
    if out.success {
        Ok(())
    } else {
        Err(format!("{}\n{}{}", out.command, out.stdout, out.stderr))
    }
}

struct Rust;

impl Rust {
    fn env() -> [(&'static str, std::path::PathBuf); 3] {
        // Small artifacts: hundreds of crates share one target directory.
        [
            ("CARGO_TARGET_DIR", shared_target_dir()),
            ("CARGO_PROFILE_DEV_DEBUG", "0".into()),
            ("CARGO_INCREMENTAL", "0".into()),
        ]
    }

    fn cargo(root: &Path, args: &[&str]) -> Result<(), String> {
        let env = Self::env();
        let env: Vec<(&str, &Path)> = env.iter().map(|(k, v)| (*k, v.as_path())).collect();
        failed(&run_in(root, "cargo", args, &env))
    }
}

impl Adapter for Rust {
    type Env = ();

    fn spec(&self) -> Spec {
        Spec {
            language: Language::Rust,
            registry: geirs_registry::registry(),
            tools: &[CARGO],
            models: "serde",
            transport: "reqwest",
            axes: AXES,
            client_axes: &[],
            everywhere: EVERYWHERE.to_vec(),
            extra: vec![("deprecated-keep", spec_ir_with(DEPRECATED, KEEP_DEPRECATED))],
            streaming: Streaming::Include,
            stream_extras: StreamExtras::Include,
            phases: &[Phase::RoundTrip, Phase::Behaviour, Phase::Conformance],
            behaviour: vec!["constraints", "security-schemes", "untagged-union-overlap"],
            skips: &[],
            case_skips: &[],
            conformance_options: &[],
        }
    }

    fn base_options(&self, unit: &str) -> String {
        format!("crate = \"{unit}\"")
    }

    fn prepare(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }

    fn write(&self, (): &(), scratch: &mut Scratch, plan: &Plan) {
        let mut members = Vec::new();
        for u in &plan.units {
            if has_options_test(u) {
                for (path, content) in u.output.files() {
                    let mut content = content.to_owned();
                    if path == "Cargo.toml" {
                        content.push_str(OPTIONS_TEST_DEPS);
                    }
                    scratch
                        .write(&format!("units/{}/{path}", u.name), content)
                        .unwrap();
                }
                scratch
                    .write(&format!("units/{}/tests/options.rs", u.name), OPTIONS_TEST)
                    .unwrap();
            } else {
                scratch
                    .write_tree(&format!("units/{}", u.name), &u.output)
                    .unwrap();
            }
            if validates(u) {
                scratch
                    .write(
                        &format!("units/{}/tests/validate.rs", u.name),
                        VALIDATE_TEST.replace("CRATE", &u.name.replace('-', "_")),
                    )
                    .unwrap();
            }
            if has_best_fit_test(u) {
                scratch
                    .write(
                        &format!("units/{}/tests/best_fit.rs", u.name),
                        BEST_FIT_TEST.replace("CRATE", &u.name.replace('-', "_")),
                    )
                    .unwrap();
            }
            members.push(format!("units/{}", u.name));
            if round_trips(u) {
                let dir = format!("roundtrip/{}", u.name);
                for (path, content) in geirs_lang_rust::roundtrip::harness(
                    &u.ir,
                    &u.name,
                    &format!("../../units/{}", u.name),
                ) {
                    scratch.write(&format!("{dir}/{path}"), content).unwrap();
                }
                scratch
                    .write(&format!("{dir}/cases.json"), &u.cases_json)
                    .unwrap();
                members.push(dir);
            }
            match u.spec.as_str() {
                "deprecated" => {
                    let text = client(u);
                    assert!(!text.contains("legacy_list"), "dropped by default");
                    assert!(text.contains("pub async fn list_things"));
                    assert!(!text.contains("#[deprecated"));
                }
                "deprecated-keep" => {
                    let text = client(u);
                    assert!(text.contains(
                        "#[deprecated(note = \"this operation is deprecated in the API description\")]\n    pub async fn legacy_list"
                    ), "{text}");
                }
                "defaults-and-examples" => {
                    // Its `geirs.toml` keeps the deprecated operation.
                    assert!(client(u).contains("#[deprecated(note"), "{}", client(u));
                }
                _ => {}
            }
        }
        for run in &plan.conformance {
            let unit = &plan.units[run.unit];
            let dir = format!("conformance/{}", unit.name);
            for (rel, content) in geirs_lang_rust::conformance::harness(
                &unit.ir,
                &unit.name,
                &format!("../../units/{}", unit.name),
            ) {
                scratch.write(&format!("{dir}/{rel}"), content).unwrap();
            }
            scratch
                .write(
                    &format!("{dir}/scenarios.json"),
                    serde_json::to_string_pretty(&run.file).unwrap(),
                )
                .unwrap();
            members.push(dir);
        }
        let mut ws = String::from("[workspace]\nresolver = \"3\"\nmembers = [\n");
        for m in &members {
            writeln!(ws, "    {m:?},").unwrap();
        }
        ws.push_str("]\n");
        scratch.write("Cargo.toml", ws).unwrap();
    }

    fn build(&self, (): &(), root: &Path, plan: &Plan) -> Result<(), String> {
        let mut args = vec!["clippy", "--quiet"];
        for u in &plan.units {
            args.push("-p");
            args.push(&u.name);
        }
        args.extend(["--all-targets", "--keep-going", "--", "-D", "warnings"]);
        Self::cargo(root, &args)?;

        let bins: Vec<String> = plan
            .units
            .iter()
            .filter(|u| round_trips(u))
            .map(|u| format!("{}-roundtrip", u.name))
            .chain(
                plan.conformance
                    .iter()
                    .map(|r| format!("{}-conformance", plan.units[r.unit].name)),
            )
            .collect();
        let mut args = vec!["build", "--quiet"];
        for b in &bins {
            args.push("-p");
            args.push(b);
        }
        Self::cargo(root, &args)
    }

    fn run(
        &self,
        (): &(),
        root: &Path,
        plan: &Plan,
        phase: Phase,
        mock: Option<&str>,
    ) -> Result<usize, String> {
        let bin_dir = shared_target_dir().join("debug");
        match phase {
            Phase::RoundTrip => {
                let mut failures = String::new();
                let mut total = 0;
                for u in plan.units.iter().filter(|u| round_trips(u)) {
                    let bin = bin_dir.join(format!("{}-roundtrip", u.name));
                    let out = run_in(
                        &root.join(format!("roundtrip/{}", u.name)),
                        bin.to_str().unwrap(),
                        &["cases.json"],
                        &[],
                    );
                    total += 1;
                    if !out.success {
                        writeln!(failures, "{}:\n{}{}", u.name, out.stdout, out.stderr).unwrap();
                    }
                }
                assert!(total >= 30, "only {total} units");
                if failures.is_empty() {
                    Ok(total)
                } else {
                    Err(failures)
                }
            }
            Phase::Behaviour => {
                let mut args = vec!["test", "--quiet"];
                let mut any = false;
                for u in plan
                    .units
                    .iter()
                    .filter(|u| has_options_test(u) || has_best_fit_test(u) || validates(u))
                {
                    args.push("-p");
                    args.push(&u.name);
                    any = true;
                }
                assert!(any, "no crate with behaviour tests");
                Self::cargo(root, &args).map(|()| 0)
            }
            Phase::Conformance => {
                let base = mock.unwrap_or_default();
                let mut passed = 0;
                let mut failures = String::new();
                for r in &plan.conformance {
                    let name = &plan.units[r.unit].name;
                    let bin = bin_dir.join(format!("{name}-conformance"));
                    let out = run_in(
                        &root.join(format!("conformance/{name}")),
                        bin.to_str().unwrap(),
                        &["scenarios.json", base],
                        &[],
                    );
                    passed += Summary::last_of(&out.stdout).map_or(0, |s| s.passed);
                    if !out.success {
                        writeln!(failures, "{name}:\n{}{}", out.stdout, out.stderr).unwrap();
                    }
                }
                if !failures.is_empty() {
                    return Err(failures);
                }
                Ok(passed)
            }
            Phase::Build => Ok(0),
        }
    }
}

#[test]
fn rust_toolchain_session() {
    run(&Rust, "rust-session");
}
