//! The Kotlin toolchain session (`geirs_testkit::session`): every
//! usable fixture, Acme and the edge spec on the option sets of `AXES`, in
//! one Gradle project (`harness/`) whose main sources are every unit's
//! `src/main/kotlin`, built once (explicit API mode, warnings as errors).
//! Three phases then run on that build: the round-trip runner (every case
//! with the default `Json`), the JUnit behavior tests
//! (`tests/okhttp_kotlin/*.kt`, against OkHttp's MockWebServer) and the
//! conformance corpus against `geirs-mock`.
//!
//! Three units are also built on their own, with the `build.gradle.kts` and
//! `settings.gradle.kts` geirs wrote: `recursion` (models), and two clients,
//! one with `okhttp = "4.12.0"` (the client works with OkHttp 4 too).

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::fmt::Write as _;
use std::path::Path;

use geirs_lang_kotlin::conformance::{Runner, harness as runner_source, project, with_emit_ctx};
use geirs_lang_kotlin::options::{DateTimeMode, UuidMode};
use geirs_lang_kotlin::roundtrip::{Entry, harness as roundtrip_harness};
use geirs_lang_kotlin::{
    KotlinOptions,
    okhttp::{COROUTINES_VERSION, OKHTTP_VERSION},
};
use geirs_testkit::conformance::Summary;
use geirs_testkit::generate::{KEEP_DEPRECATED, Scratch, Streaming, spec_ir, spec_ir_with, target};
use geirs_testkit::matrix::{Axis, EVERYWHERE};
use geirs_testkit::scenario::StreamExtras;
use geirs_testkit::session::{Adapter, Phase, Plan, Spec, run};
use geirs_testkit::toolchain::{GRADLE, Language, run_in};

const EDGES: &str = include_str!("okhttp_specs/edges.yaml");

const AXES: &[Axis] = &[
    Axis {
        name: "access",
        values: &["", "access = \"internal\""],
    },
    Axis {
        name: "scalars",
        values: &["", "datetime = \"string\"\nuuid = \"string\""],
    },
];

/// `(spec, Kotlin package, test class, file name)` of the behavior tests,
/// each run on the spec's set-0 client.
const BEHAVIOUR: &[(&str, &str, &str, &str)] = &[
    (
        "security-schemes",
        "security",
        "OptionsTest",
        "OptionsTest.kt",
    ),
    ("client-shapes", "shapes", "ShapesTest", "ShapesTest.kt"),
    (
        "binary-and-text-responses",
        "binary",
        "BinaryTest",
        "BinaryTest.kt",
    ),
    (
        "multipart",
        "multipart",
        "MultipartTest",
        "MultipartTest.kt",
    ),
    ("edges", "edges", "EdgesTest", "EdgesTest.kt"),
];

/// `(file name, source)` of the test sources.
const TESTS: &[(&str, &str)] = &[
    ("Support.kt", include_str!("okhttp_kotlin/Support.kt")),
    (
        "OptionsTest.kt",
        include_str!("okhttp_kotlin/OptionsTest.kt"),
    ),
    ("ShapesTest.kt", include_str!("okhttp_kotlin/ShapesTest.kt")),
    ("BinaryTest.kt", include_str!("okhttp_kotlin/BinaryTest.kt")),
    (
        "MultipartTest.kt",
        include_str!("okhttp_kotlin/MultipartTest.kt"),
    ),
    ("EdgesTest.kt", include_str!("okhttp_kotlin/EdgesTest.kt")),
];

/// Scenarios OkHttp cannot run: `Request.Builder.method` refuses a body on
/// `GET` (`IllegalArgumentException: method GET must not have a request
/// body.`), and `refs/refs_everywhere` sends a JSON body with a `GET`. The
/// generator warns (`W-SPEC-IGNORED`) about such an operation; a behavior test
/// pins the error.
const SKIPS: &[&str] = &["refs/refs_everywhere"];

const CASE_SKIPS: &[&str] = &[
    // A missing nullable key rules a best-fit variant out (geirs-dev/geirs#219).
    "untagged-union-nested/Nul/fit:a_missing_nullable_key_does_not_rule_a_variant_out",
    "untagged-union-nested/NulOther/fit:a_missing_nullable_key_does_not_rule_a_variant_out",
];

const GRADLE_FLAGS: [&str; 3] = ["--no-daemon", "--quiet", "--console=plain"];

/// The Kotlin package of a unit: the one its behavior tests import, else
/// `fx-enums-o2` → `fx_enums_o2`.
fn package(unit: &str) -> String {
    BEHAVIOUR
        .iter()
        .find(|(spec, ..)| unit == format!("fx-{spec}"))
        .map_or_else(|| unit.replace('-', "_"), |(_, p, ..)| (*p).to_owned())
}

fn gradle(dir: &Path, tasks: &[&str]) -> Result<geirs_testkit::toolchain::CommandOutput, String> {
    let mut args = GRADLE_FLAGS.to_vec();
    args.extend_from_slice(tasks);
    let out = run_in(dir, "gradle", &args, &[]);
    if out.success {
        Ok(out)
    } else {
        Err(format!(
            "`{}` failed (in {}):\n{}{}",
            out.command,
            dir.display(),
            out.stdout,
            out.stderr
        ))
    }
}

/// The value of `attr="…"` in the first `<testsuite` tag of `xml`.
fn suite_attr(xml: &str, attr: &str) -> usize {
    let tag = xml
        .split("<testsuite ")
        .nth(1)
        .and_then(|t| t.split('>').next())
        .unwrap_or_default();
    tag.split(&format!(" {attr}=\""))
        .nth(1)
        .and_then(|v| v.split('"').next())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn build_file(plan: &Plan) -> String {
    let d = KotlinOptions::default();
    let mut dirs = String::new();
    for u in &plan.units {
        writeln!(
            dirs,
            "            kotlin.srcDir(\"../units/{}/src/main/kotlin\")",
            u.name
        )
        .unwrap();
    }
    format!(
        "plugins {{\n    kotlin(\"jvm\") version \"{kotlin}\"\n    kotlin(\"plugin.serialization\") version \"{kotlin}\"\n}}\n\njava {{\n    sourceCompatibility = JavaVersion.VERSION_17\n    targetCompatibility = JavaVersion.VERSION_17\n}}\n\nkotlin {{\n    explicitApi()\n    compilerOptions {{\n        allWarningsAsErrors.set(true)\n        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)\n    }}\n    sourceSets {{\n        main {{\n{dirs}        }}\n    }}\n}}\n\ndependencies {{\n    implementation(\"org.jetbrains.kotlinx:kotlinx-serialization-json:{serialization}\")\n    implementation(\"com.squareup.okhttp3:okhttp:{OKHTTP_VERSION}\")\n    implementation(\"org.jetbrains.kotlinx:kotlinx-coroutines-core:{COROUTINES_VERSION}\")\n    testImplementation(kotlin(\"test\"))\n    testImplementation(\"com.squareup.okhttp3:mockwebserver3:{OKHTTP_VERSION}\")\n}}\n\ntasks.test {{\n    useJUnitPlatform()\n}}\n\nfor ((task, main) in listOf(\"roundTrip\" to \"geirs.rt.MainKt\", \"conformance\" to \"geirs.cf.MainKt\")) {{\n    tasks.register<JavaExec>(task) {{\n        classpath = sourceSets[\"main\"].runtimeClasspath\n        mainClass.set(main)\n        workingDir = projectDir\n        args(project.findProperty(\"mock\")?.toString() ?: \"\")\n    }}\n}}\n",
        kotlin = d.kotlin,
        serialization = d.serialization,
    )
}

struct Kotlin;

impl Adapter for Kotlin {
    type Env = ();

    fn spec(&self) -> Spec {
        Spec {
            language: Language::Kotlin,
            registry: geirs_registry::registry(),
            tools: &[GRADLE],
            models: "kotlinx-serialization",
            transport: "okhttp",
            axes: AXES,
            client_axes: &[],
            everywhere: EVERYWHERE.to_vec(),
            extra: vec![
                ("edges", spec_ir(EDGES)),
                ("edges-deprecated", spec_ir_with(EDGES, KEEP_DEPRECATED)),
            ],
            streaming: Streaming::Include,
            stream_extras: StreamExtras::Skip,
            phases: &[Phase::RoundTrip, Phase::Behaviour, Phase::Conformance],
            behaviour: vec![
                "security-schemes",
                "client-shapes",
                "binary-and-text-responses",
                "multipart",
                "edges",
            ],
            skips: SKIPS,
            case_skips: CASE_SKIPS,
            conformance_options: &[],
        }
    }

    fn base_options(&self, unit: &str) -> String {
        format!("package = \"{}\"", package(unit))
    }

    fn prepare(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }

    fn write(&self, (): &(), scratch: &mut Scratch, plan: &Plan) {
        let mut entries = Vec::new();
        for u in &plan.units {
            scratch
                .write_tree(&format!("units/{}", u.name), &u.output)
                .unwrap();
            let strings = u.set.options().contains("datetime = \"string\"");
            entries.push(Entry {
                ir: &u.ir,
                package: package(&u.name),
                package_path: format!("../units/{}", u.name),
                label: u.name.clone(),
                datetime: if strings {
                    DateTimeMode::String
                } else {
                    DateTimeMode::Offset
                },
                uuid: if strings {
                    UuidMode::String
                } else {
                    UuidMode::Java
                },
                cases_json: u.cases_json.clone(),
            });
        }
        let mut sources = roundtrip_harness(&entries);
        let mut runners = Vec::new();
        for run in &plan.conformance {
            let unit = &plan.units[run.unit];
            scratch
                .write(
                    &format!("harness/scenarios/{}.json", unit.name),
                    serde_json::to_string_pretty(&run.file).unwrap(),
                )
                .unwrap();
            runners.push(Runner {
                package: package(&unit.name),
                package_path: format!("../units/{}", unit.name),
                label: unit.name.clone(),
                source: with_emit_ctx(&unit.ir, &unit.target, |cx| runner_source(cx, &unit.name)),
            });
        }
        sources.extend(project(&runners, OKHTTP_VERSION, COROUTINES_VERSION));
        for (path, content) in sources {
            if path.starts_with("src/") || path.starts_with("cases/") {
                scratch.write(&format!("harness/{path}"), content).unwrap();
            }
        }
        for (name, source) in TESTS {
            scratch
                .write(&format!("harness/src/test/kotlin/{name}"), source)
                .unwrap();
        }
        let files = [
            (
                "settings.gradle.kts",
                "pluginManagement {\n    repositories {\n        gradlePluginPortal()\n        mavenCentral()\n    }\n}\n\ndependencyResolutionManagement {\n    repositories {\n        mavenCentral()\n    }\n}\n\nrootProject.name = \"geirs-kotlin-session\"\n".to_owned(),
            ),
            (
                "gradle.properties",
                "org.gradle.jvmargs=-Xmx4g\nkotlin.compiler.execution.strategy=in-process\n".to_owned(),
            ),
            ("build.gradle.kts", build_file(plan)),
        ];
        for (name, content) in files {
            scratch.write(&format!("harness/{name}"), content).unwrap();
        }

        // Built on their own, with the build files geirs wrote (the
        // dependencies come from there), with warnings as errors.
        for (dir, spec, options) in [
            ("alone-client-shapes", "client-shapes", ""),
            (
                "alone-multipart-okhttp4",
                "multipart",
                "okhttp = \"4.12.0\"",
            ),
        ] {
            let unit = plan.default_unit(spec).unwrap();
            let t = target(
                "kotlin",
                "kotlinx-serialization",
                "okhttp",
                &format!("package = \"alone\"\n{options}"),
            );
            let generated = geirs_plugin::generate(&unit.ir, &t, &geirs_registry::registry())
                .unwrap_or_else(|e| panic!("{dir}: {e:?}"));
            for (path, content) in generated.output.files() {
                let mut content = content.to_owned();
                if path == "build.gradle.kts" {
                    content.push_str(
                        "\nkotlin {\n    compilerOptions {\n        allWarningsAsErrors.set(true)\n    }\n}\n",
                    );
                }
                scratch.write(&format!("{dir}/{path}"), content).unwrap();
            }
        }
    }

    fn build(&self, (): &(), root: &Path, plan: &Plan) -> Result<(), String> {
        gradle(&root.join("harness"), &["classes", "testClasses"])?;
        let recursion = plan
            .units
            .iter()
            .find(|u| u.spec == "recursion")
            .expect("the recursion fixture");
        gradle(&root.join("units").join(&recursion.name), &["build"])?;
        for dir in ["alone-client-shapes", "alone-multipart-okhttp4"] {
            gradle(&root.join(dir), &["build"])?;
        }
        Ok(())
    }

    fn run(
        &self,
        (): &(),
        root: &Path,
        _: &Plan,
        phase: Phase,
        mock: Option<&str>,
    ) -> Result<usize, String> {
        let h = root.join("harness");
        match phase {
            Phase::RoundTrip => {
                let out = gradle(&h, &["roundTrip"])?;
                let line = out.stdout.lines().last().unwrap_or_default();
                match Summary::parse(&format!("total: {line}")) {
                    Some(s) if s.failed == 0 => Ok(s.passed),
                    _ => Err(format!("unexpected round-trip summary:\n{}", out.stdout)),
                }
            }
            Phase::Behaviour => {
                // `--rerun`: the result files must come from this run.
                gradle(&h, &["test", "--rerun"]).map_err(|e| {
                    format!(
                        "behaviour tests failed (reports in {}/build/reports/tests):\n{e}",
                        h.display()
                    )
                })?;
                let mut total = 0;
                for (_, package, class, file) in BEHAVIOUR {
                    let name = format!("{package}.{class}");
                    let xml = std::fs::read_to_string(
                        h.join("build/test-results/test")
                            .join(format!("TEST-{name}.xml")),
                    )
                    .map_err(|e| format!("{name} did not run: {e}"))?;
                    let tests = suite_attr(&xml, "tests");
                    // JUnit silently skips a test method that does not
                    // return `Unit`: every `@Test` must have run.
                    let declared = TESTS
                        .iter()
                        .find(|(n, _)| n == file)
                        .map(|(_, s)| s.matches("    @Test\n").count())
                        .unwrap();
                    if tests != declared {
                        return Err(format!("{name}: {tests} tests run, {declared} declared"));
                    }
                    for attr in ["failures", "errors", "skipped"] {
                        if suite_attr(&xml, attr) != 0 {
                            return Err(format!("{name}: {attr} in {}", h.display()));
                        }
                    }
                    total += tests;
                }
                Ok(total)
            }
            Phase::Conformance => {
                let mock = format!("-Pmock={}", mock.unwrap_or_default());
                let out = gradle(&h, &["conformance", &mock])?;
                let line = out
                    .stdout
                    .lines()
                    .rev()
                    .find(|l| l.starts_with("total: "))
                    .unwrap_or_default();
                match Summary::parse(line) {
                    Some(s) if s.failed == 0 => Ok(s.passed),
                    _ => Err(format!("unexpected conformance summary:\n{}", out.stdout)),
                }
            }
            Phase::Build => Ok(0),
        }
    }
}

#[test]
fn kotlin_toolchain_session() {
    run(&Kotlin, "kotlin-session");
}
