//! The Java toolchain session (`geirs_testkit::session`): every
//! usable fixture, Acme and the extra specs (`edges`, `edges-kept`,
//! `behaviour`) on the option sets of `AXES` (and `CLIENT_AXES` for clients),
//! each in its own Java package under `gen/`, compiled once by one
//! `javac -Xlint:all -Werror -Xdoclint:all,-missing --release 17` against
//! Jackson (fetched once with Maven). Specs with operations are generated
//! with the `httpclient` transport, so their models build inside the client.
//!
//! Besides the units, `gen/` holds what the session interface has no place
//! for: the date-time overrides (`DATE_OVERRIDES`) and a `[targets.types]`
//! override of the `client-shapes` client. The Jackson 2 and asynchronous
//! conformance clients are the session's `conformance_options` variants.
//! `maven/` and `maven-j2/` are
//! generated projects built by Maven from their own `pom.xml`.
//!
//! Phases: one JVM runs every round-trip case; one runs
//! `tests/httpclient_java/Behaviour.java` on the client of
//! `tests/httpclient_specs/behaviour.yaml`; one runs every conformance
//! scenario (stream extras included) of every runner against `geirs-mock`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

mod common;

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::Path;

use common::{JAVAC_FLAGS, clean, jackson_classpath, java_files, javac};
use geirs_config::Config;
use geirs_core::{Feature, Ir};
use geirs_lang_java::conformance::{harness, with_emit_ctx};
use geirs_lang_java::jackson::Flavor;
use geirs_lang_java::roundtrip::{Entry, driver, runner};
use geirs_testkit::conformance::Summary;
use geirs_testkit::generate::{KEEP_DEPRECATED, Scratch, Streaming, spec_ir, spec_ir_with, target};
use geirs_testkit::matrix::{Axis, EVERYWHERE};
use geirs_testkit::scenario::StreamExtras;
use geirs_testkit::session::{Adapter, Phase, Plan, Spec, run};
use geirs_testkit::toolchain::{JAVAC, Language, MAVEN, run_in};

const EDGES: &str = include_str!("httpclient_specs/edges.yaml");
const BEHAVIOUR_SPEC: &str = include_str!("httpclient_specs/behaviour.yaml");
const BEHAVIOUR: &str = include_str!("httpclient_java/Behaviour.java");

/// Jackson 3, builders on records with optional properties are the
/// defaults.
const AXES: &[Axis] = &[
    Axis {
        name: "scalars",
        values: &["", "datetime = \"string\"\nuuid = \"string\""],
    },
    Axis {
        name: "jackson",
        values: &["", "jackson = \"2\""],
    },
    Axis {
        name: "builders",
        values: &["", "builders = \"all\"", "builders = \"none\""],
    },
];

/// Synchronous and asynchronous methods are the default.
const CLIENT_AXES: &[Axis] = &[Axis {
    name: "async",
    values: &["", "async = \"async\"", "async = \"sync\""],
}];

/// `(package suffix, options, [targets.types] table)` of the fixtures that
/// have date-times: a date-time override keeps the offset (the round-trip
/// sample is `+02:00`) with both Jackson versions, through the runtime's
/// own codec (`OffsetDateTime`) and through Jackson 3 data binding
/// (`ZonedDateTime`).
const DATE_OVERRIDES: &[(&str, &str, &str)] = &[
    (
        "_odt",
        "",
        "\"string:date-time\" = { type = \"java.time.OffsetDateTime\" }",
    ),
    (
        "_odt_j2",
        "jackson = \"2\"",
        "\"string:date-time\" = { type = \"java.time.OffsetDateTime\" }",
    ),
    (
        "_zdt",
        "",
        "\"string:date-time\" = { type = \"java.time.ZonedDateTime\" }",
    ),
];

/// `[targets.types]`: a model replaced by a JDK type (in bodies and
/// responses), a format replaced everywhere.
const SHAPES_TYPES: &str = "[[targets]]\nlanguage = \"java\"\nmodels = \"jackson\"\ntransport = \"httpclient\"\nout = \"o\"\n[targets.options]\npackage = \"fx.client_shapes_types\"\nbuild = \"none\"\n[targets.types]\n\"Small\" = { type = \"java.util.Map<String, Object>\" }\n\"integer:int32\" = { type = \"java.math.BigInteger\" }\n";

/// `fx-enums-o2` → `fx.enums_o2`.
fn package_of(unit: &str) -> String {
    let rest = unit.strip_prefix("fx-").unwrap_or(unit).replace('-', "_");
    format!("fx.{rest}")
}

fn flavor_of(options: &str) -> Flavor {
    if options.contains("jackson = \"2\"") {
        Flavor::V2
    } else {
        Flavor::V3
    }
}

fn source_dir(dir: &str, package: &str) -> String {
    format!("{dir}/src/main/java/{}", package.replace('.', "/"))
}

#[derive(Default)]
struct Java {
    round_trips: RefCell<usize>,
}

impl Adapter for Java {
    type Env = String;

    fn spec(&self) -> Spec {
        Spec {
            language: Language::Java,
            registry: geirs_registry::registry(),
            tools: &[JAVAC, MAVEN],
            models: "jackson",
            transport: "httpclient",
            axes: AXES,
            client_axes: CLIENT_AXES,
            everywhere: EVERYWHERE.to_vec(),
            extra: vec![
                ("edges", spec_ir(EDGES)),
                ("edges-kept", spec_ir_with(EDGES, KEEP_DEPRECATED)),
                ("behaviour", spec_ir(BEHAVIOUR_SPEC)),
            ],
            streaming: Streaming::Include,
            stream_extras: StreamExtras::Include,
            phases: &[Phase::RoundTrip, Phase::Behaviour, Phase::Conformance],
            behaviour: vec!["behaviour"],
            skips: &[],
            case_skips: &[],
            conformance_options: &["jackson = \"2\"", "async = \"async\""],
        }
    }

    fn base_options(&self, unit: &str) -> String {
        format!("package = \"{}\"\nbuild = \"none\"", package_of(unit))
    }

    fn prepare(&self, _: &Path) -> Result<String, String> {
        Ok(jackson_classpath())
    }

    fn write(&self, _: &String, scratch: &mut Scratch, plan: &Plan) {
        let registry = geirs_registry::registry();
        let mut entries: Vec<(Ir, String, Flavor)> = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        let mut date_specs: Vec<(&Ir, String)> = Vec::new();
        for u in &plan.units {
            let package = package_of(&u.name);
            scratch
                .write_tree(&format!("gen/{}", u.name), &u.output)
                .unwrap();
            if u.variant.is_some() {
                continue;
            }
            scratch
                .write(&format!("cases/{package}.json"), &u.cases_json)
                .unwrap();
            entries.push((u.ir.clone(), package, flavor_of(&u.set.options())));
            if !seen.contains(&u.spec.as_str()) {
                seen.push(&u.spec);
                if u.ir.features().contains(Feature::DateTime) {
                    let base = u.name.strip_suffix(&u.set.suffix("-")).unwrap_or(&u.name);
                    date_specs.push((&u.ir, package_of(base)));
                }
            }
        }
        for (ir, base) in date_specs {
            for (suffix, options, types) in DATE_OVERRIDES {
                let package = format!("{base}{suffix}");
                let text = format!(
                    "[[targets]]\nlanguage = \"java\"\nmodels = \"jackson\"\ntransport = \"none\"\nout = \"o\"\n[targets.options]\npackage = \"{package}\"\nbuild = \"none\"\n{options}\n[targets.types]\n{types}\n"
                );
                let t = Config::parse(&text).unwrap().targets.remove(0);
                let generated = geirs_plugin::generate(ir, &t, &registry)
                    .unwrap_or_else(|e| panic!("{package}: {e}"));
                scratch
                    .write_tree(&format!("gen/{package}"), &generated.output)
                    .unwrap();
                scratch
                    .write(
                        &format!("cases/{package}.json"),
                        serde_json::to_string(&geirs_testkit::roundtrip::cases_for_ir(ir)).unwrap(),
                    )
                    .unwrap();
                entries.push((ir.clone(), package, flavor_of(options)));
            }
        }
        let borrowed: Vec<Entry> = entries
            .iter()
            .map(|(ir, package, jackson)| Entry {
                ir,
                package: package.clone(),
                jackson: *jackson,
            })
            .collect();
        for e in &borrowed {
            scratch
                .write(
                    &format!(
                        "harness/src/{}/GeirsRoundTrip.java",
                        e.package.replace('.', "/")
                    ),
                    runner(e),
                )
                .unwrap();
        }
        scratch
            .write(
                "harness/src/geirs/harness/RoundTrips.java",
                driver(&borrowed),
            )
            .unwrap();
        *self.round_trips.borrow_mut() = borrowed.len();

        let behaviour = plan.default_unit("behaviour").unwrap();
        assert_eq!(package_of(&behaviour.name), "fx.behaviour");
        scratch
            .write(
                &format!(
                    "{}/Behaviour.java",
                    source_dir(&format!("gen/{}", behaviour.name), "fx.behaviour")
                ),
                BEHAVIOUR,
            )
            .unwrap();

        let shapes = &plan
            .units
            .iter()
            .find(|u| u.spec == "client-shapes")
            .unwrap()
            .ir;
        let t = Config::parse(SHAPES_TYPES).unwrap().targets.remove(0);
        let generated = geirs_plugin::generate(shapes, &t, &registry).unwrap();
        scratch
            .write_tree("gen/fx-client-shapes-types", &generated.output)
            .unwrap();

        let security = &plan
            .units
            .iter()
            .find(|u| u.spec == "security-schemes")
            .unwrap()
            .ir;
        for (dir, options) in [("maven", ""), ("maven-j2", "jackson = \"2\"")] {
            let t = target("java", "jackson", "httpclient", options);
            let generated = geirs_plugin::generate(security, &t, &registry).unwrap();
            scratch.write_tree(dir, &generated.output).unwrap();
        }

        Self::write_runners(scratch, plan);
    }

    fn build(&self, classpath: &String, root: &Path, _: &Plan) -> Result<(), String> {
        let mut files = java_files(&root.join("gen"));
        let generated = files.len();
        files.extend(java_files(&root.join("harness")));
        let build = javac(root, &files, classpath, &root.join("classes"), JAVAC_FLAGS);
        if !build.success {
            return Err(format!(
                "javac failed on {generated} generated files:\n{}{}",
                clean(&build.stdout),
                clean(&build.stderr)
            ));
        }
        for dir in ["maven", "maven-j2"] {
            let out = run_in(
                &root.join(dir),
                "mvn",
                &["-q", "-B", "compile", "-Dmaven.compiler.failOnWarning=true"],
                &[],
            );
            if !out.success {
                return Err(format!(
                    "`{}` failed (in {dir}):\n{}\n{}",
                    out.command, out.stdout, out.stderr
                ));
            }
        }
        Ok(())
    }

    fn run(
        &self,
        classpath: &String,
        root: &Path,
        plan: &Plan,
        phase: Phase,
        mock: Option<&str>,
    ) -> Result<usize, String> {
        let cp = format!("{}:{classpath}", root.join("classes").display());
        match phase {
            Phase::RoundTrip => {
                let cases = root.join("cases");
                let out = run_in(
                    root,
                    "java",
                    &[
                        "-cp",
                        &cp,
                        "geirs.harness.RoundTrips",
                        cases.to_str().unwrap(),
                    ],
                    &[],
                );
                let failures: Vec<&str> = out
                    .stdout
                    .lines()
                    .filter(|l| l.starts_with("FAIL"))
                    .collect();
                if !out.success || !failures.is_empty() {
                    return Err(format!(
                        "round-trip failures:\n{}\n{}",
                        failures.join("\n"),
                        clean(&out.stderr)
                    ));
                }
                let ran = out
                    .stdout
                    .lines()
                    .filter(|l| l.contains(" passed, "))
                    .count();
                if ran != *self.round_trips.borrow() {
                    return Err(format!("not every package ran:\n{}", out.stdout));
                }
                Ok(ran)
            }
            Phase::Behaviour => {
                let out = run_in(root, "java", &["-cp", &cp, "fx.behaviour.Behaviour"], &[]);
                if out.success {
                    Ok(0)
                } else {
                    Err(format!("{}{}", out.stdout, clean(&out.stderr)))
                }
            }
            Phase::Conformance => Self::conformance(root, plan, &cp, mock.unwrap_or_default()),
            Phase::Build => Ok(0),
        }
    }
}

impl Java {
    /// A `GeirsConformance` runner and its scenario file for every
    /// conformance run; one driver calls them all.
    fn write_runners(scratch: &mut Scratch, plan: &Plan) {
        let mut calls = String::new();
        for run in &plan.conformance {
            let unit = &plan.units[run.unit];
            let package = package_of(&unit.name);
            let src = package.replace('.', "/");
            let has = |class: &str| {
                unit.output
                    .contains(&format!("src/main/java/{src}/{class}.java"))
            };
            let source = with_emit_ctx(&unit.ir, &unit.target, |cx| {
                harness(cx, has("FileUpload"), has("Nullable"))
            });
            scratch
                .write(
                    &format!(
                        "{}/GeirsConformance.java",
                        source_dir(&format!("gen/{}", unit.name), &package)
                    ),
                    source,
                )
                .unwrap();
            scratch
                .write(
                    &format!("conformance/{package}.json"),
                    serde_json::to_string_pretty(&run.file).unwrap(),
                )
                .unwrap();
            writeln!(
                calls,
                "        failed += {package}.GeirsConformance.runAll(dir.resolve(\"{package}.json\").toString(), mock);"
            )
            .unwrap();
        }
        scratch
            .write(
                "harness/src/geirs/harness/Conformances.java",
                format!(
                    "package geirs.harness;\n\npublic final class Conformances {{\n    private Conformances() {{}}\n\n    public static void main(String[] args) throws Exception {{\n        java.nio.file.Path dir = java.nio.file.Path.of(args[0]);\n        String mock = args[1];\n        int failed = 0;\n{calls}        System.exit(failed == 0 ? 0 : 1);\n    }}\n}}\n"
                ),
            )
            .unwrap();
    }

    /// Runs every runner in one JVM and returns the scenarios that passed.
    fn conformance(root: &Path, plan: &Plan, cp: &str, mock: &str) -> Result<usize, String> {
        let dir = root.join("conformance");
        let out = run_in(
            root,
            "java",
            &[
                "-cp",
                cp,
                "geirs.harness.Conformances",
                dir.to_str().unwrap(),
                mock,
            ],
            &[],
        );
        if !out.success {
            return Err(format!("{}{}", out.stdout, clean(&out.stderr)));
        }
        let summaries: Vec<Summary> = out
            .stdout
            .lines()
            .filter(|l| !l.starts_with("FAIL"))
            .filter_map(Summary::parse)
            .collect();
        if summaries.len() != plan.conformance.len() {
            return Err(format!(
                "{} runners reported, expected {}:\n{}",
                summaries.len(),
                plan.conformance.len(),
                out.stdout
            ));
        }
        Ok(summaries.iter().map(|s| s.passed).sum())
    }
}

#[test]
fn java_toolchain_session() {
    run(&Java::default(), "java-session");
}
