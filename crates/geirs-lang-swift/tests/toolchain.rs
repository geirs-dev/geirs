//! The Swift toolchain session (`geirs_testkit::session`): every
//! usable fixture, Acme and the edge spec on the option sets of `AXES`, in
//! one SwiftPM package built once with `swift build --build-tests` (Swift 6
//! language mode, complete strict concurrency, `-warnings-as-errors`). Then
//! XCTest runs the round-trip cases and the behavior tests
//! (`tests/urlsession_swift/*.swift`, against a `URLProtocol` stub). One
//! executable per scenario file, in a second package built without
//! `-warnings-as-errors` (the runners call deprecated operations), runs the
//! conformance corpus against `geirs-mock`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::fmt::Write as _;
use std::path::Path;

use geirs_lang_swift::conformance::{
    Runner, harness as runner_source, package as runner_package, with_emit_ctx,
};
use geirs_lang_swift::roundtrip::{Entry, harness as roundtrip_harness};
use geirs_testkit::conformance::Summary;
use geirs_testkit::generate::{KEEP_DEPRECATED, Scratch, Streaming, spec_ir, spec_ir_with};
use geirs_testkit::matrix::{Axis, EVERYWHERE};
use geirs_testkit::scenario::StreamExtras;
use geirs_testkit::session::{Adapter, Phase, Plan, Spec, Unit, run};
use geirs_testkit::toolchain::{Language, SWIFT, run_in};

const EDGES: &str = include_str!("urlsession_specs/edges.yaml");
const SUPPORT: &str = include_str!("urlsession_swift/Support.swift");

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

/// `(spec, test file)` of the behavior tests, each run on the spec's
/// set-0 client.
const BEHAVIOUR: &[(&str, &str, &str)] = &[
    (
        "security-schemes",
        "OptionsTests",
        include_str!("urlsession_swift/OptionsTests.swift"),
    ),
    (
        "client-shapes",
        "ShapesTests",
        include_str!("urlsession_swift/ShapesTests.swift"),
    ),
    (
        "binary-and-text-responses",
        "BinaryTests",
        include_str!("urlsession_swift/BinaryTests.swift"),
    ),
    (
        "edges",
        "EdgesTests",
        include_str!("urlsession_swift/EdgesTests.swift"),
    ),
];

/// Scenarios `URLSession` cannot run: it refuses a request body on `GET`
/// (`GET method must not have a body`, `URLError.dataLengthExceedsMaximum`),
/// and `refs/refs_everywhere` sends a JSON body with a `GET`. The generator
/// warns (`W-SPEC-IGNORED`) about such an operation; the behavior test pins the
/// error.
///
/// On Apple platforms, `URLSession` also ends a chunked body that the server
/// closes without its last chunk as complete, through every API (`data`,
/// `bytes`, a data delegate), so the dropped-connection scenarios cannot see
/// a transport error there. `FoundationNetworking` on Linux reports it.
#[cfg(target_vendor = "apple")]
const SKIPS: &[&str] = &[
    "refs/refs_everywhere",
    "streaming/sse_connection_dropped",
    "streaming/jsonl_connection_dropped",
];
#[cfg(not(target_vendor = "apple"))]
const SKIPS: &[&str] = &["refs/refs_everywhere"];

/// `fx-enums-o2` → `FxEnumsO2`.
fn module(name: &str) -> String {
    name.split('-')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut c = s.chars();
            c.next().map_or_else(String::new, |f| {
                f.to_ascii_uppercase().to_string() + c.as_str()
            })
        })
        .collect()
}

fn product(unit: &Unit) -> String {
    format!(
        ".product(name: {:?}, package: {:?})",
        module(&unit.name),
        unit.name
    )
}

struct Swift;

impl Adapter for Swift {
    type Env = ();

    fn spec(&self) -> Spec {
        Spec {
            language: Language::Swift,
            registry: geirs_registry::registry(),
            tools: &[SWIFT],
            models: "codable",
            transport: "urlsession",
            axes: AXES,
            client_axes: &[],
            everywhere: EVERYWHERE.to_vec(),
            extra: vec![
                ("edges", spec_ir(EDGES)),
                ("edges-deprecated", spec_ir_with(EDGES, KEEP_DEPRECATED)),
            ],
            streaming: Streaming::Include,
            stream_extras: StreamExtras::Include,
            phases: &[Phase::RoundTrip, Phase::Behaviour, Phase::Conformance],
            behaviour: vec![
                "security-schemes",
                "client-shapes",
                "binary-and-text-responses",
                "edges",
            ],
            skips: SKIPS,
            case_skips: &[],
            conformance_options: &[],
        }
    }

    fn base_options(&self, unit: &str) -> String {
        format!("package = \"{}\"", module(unit))
    }

    fn prepare(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }

    fn write(&self, (): &(), scratch: &mut Scratch, plan: &Plan) {
        let mut deps = String::new();
        let mut targets = String::new();
        let mut entries = Vec::new();
        for u in &plan.units {
            scratch
                .write_tree(&format!("units/{}", u.name), &u.output)
                .unwrap();
            writeln!(deps, "        .package(path: \"../units/{}\"),", u.name).unwrap();
            entries.push(Entry {
                ir: &u.ir,
                module: module(&u.name),
                package_path: format!("../units/{}", u.name),
                test_target: format!("{}Tests", module(&u.name)),
                cases_json: u.cases_json.clone(),
            });
        }
        // The round-trip harness's test targets and files; its own
        // `Package.swift` is replaced by the session's one below.
        for (path, content) in roundtrip_harness(&entries) {
            if path == "Package.swift" {
                continue;
            }
            scratch.write(&format!("harness/{path}"), content).unwrap();
        }
        for e in &entries {
            writeln!(
                targets,
                "        .testTarget(name: {t:?}, dependencies: [.product(name: {m:?}, package: {p:?})], path: \"Tests/{t}\", exclude: [\"cases.json\"]),",
                t = e.test_target,
                m = e.module,
                p = e.package_path.trim_start_matches("../units/"),
            )
            .unwrap();
        }
        for (spec, class, test) in BEHAVIOUR {
            let unit = plan.default_unit(spec).unwrap();
            let name = format!("{class}Behaviour");
            scratch
                .write(&format!("harness/Tests/{name}/Support.swift"), SUPPORT)
                .unwrap();
            scratch
                .write(
                    &format!("harness/Tests/{name}/{class}.swift"),
                    test.replace("__MODULE__", &module(&unit.name)),
                )
                .unwrap();
            writeln!(
                targets,
                "        .testTarget(name: {name:?}, dependencies: [{}], path: \"Tests/{name}\"),",
                product(unit)
            )
            .unwrap();
        }
        // The runners call deprecated operations, so they build in their own
        // package, without `-warnings-as-errors`.
        let mut runners = Vec::new();
        for run in &plan.conformance {
            let unit = &plan.units[run.unit];
            let name = format!("Run{}", module(&unit.name));
            let source =
                with_emit_ctx(&unit.ir, &unit.target, |cx| runner_source(cx, &unit.output));
            scratch
                .write(&format!("runners/Sources/{name}/Runner.swift"), &source)
                .unwrap();
            scratch
                .write(
                    &format!("runners/scenarios/{name}.json"),
                    serde_json::to_string_pretty(&run.file).unwrap(),
                )
                .unwrap();
            runners.push(Runner {
                package_path: format!("../units/{}", unit.name),
                module: module(&unit.name),
                name,
                source,
            });
        }
        if !runners.is_empty() {
            scratch
                .write("runners/Package.swift", runner_package(&runners))
                .unwrap();
        }
        scratch
            .write(
                "harness/Package.swift",
                format!(
                    "// swift-tools-version: 6.0\nimport PackageDescription\n\nlet package = Package(\n    name: \"geirs-swift-session\",\n    platforms: [.macOS(.v12)],\n    dependencies: [\n{deps}    ],\n    targets: [\n{targets}    ],\n    swiftLanguageModes: [.v6]\n)\n"
                ),
            )
            .unwrap();
    }

    fn build(&self, (): &(), root: &Path, plan: &Plan) -> Result<(), String> {
        let strict = ["build", "--build-tests", "-Xswiftc", "-warnings-as-errors"];
        let mut builds = vec![(root.join("harness"), &strict[..])];
        if !plan.conformance.is_empty() {
            builds.push((root.join("runners"), &["build"][..]));
        }
        for (dir, args) in builds {
            let out = run_in(&dir, "swift", args, &[]);
            if !out.success {
                return Err(format!(
                    "{} (in {})\n{}{}",
                    out.command,
                    dir.display(),
                    out.stdout,
                    out.stderr
                ));
            }
        }
        Ok(())
    }

    fn run(
        &self,
        (): &(),
        root: &Path,
        plan: &Plan,
        phase: Phase,
        mock: Option<&str>,
    ) -> Result<usize, String> {
        let h = root.join("harness");
        match phase {
            Phase::RoundTrip | Phase::Behaviour => {
                let filter = if phase == Phase::RoundTrip {
                    "testRoundTrip"
                } else {
                    "Behaviour\\."
                };
                let out = run_in(
                    &h,
                    "swift",
                    &["test", "--skip-build", "--filter", filter],
                    &[],
                );
                if !out.success {
                    return Err(format!("{}{}", out.stdout, out.stderr));
                }
                if phase == Phase::Behaviour {
                    let all = format!("{}{}", out.stdout, out.stderr);
                    for (_, class, _) in BEHAVIOUR {
                        if !all.contains(&format!("Test Suite '{class}' passed")) {
                            return Err(format!("{class} did not run:\n{all}"));
                        }
                    }
                }
                Ok(0)
            }
            Phase::Conformance => {
                let base = mock.unwrap_or_default();
                let h = root.join("runners");
                let mut passed = 0;
                let mut failures = String::new();
                for run in &plan.conformance {
                    let name = format!("Run{}", module(&plan.units[run.unit].name));
                    let exe = h.join(".build").join("debug").join(&name);
                    let file = h.join("scenarios").join(format!("{name}.json"));
                    let out = run_in(
                        &h,
                        exe.to_str().unwrap(),
                        &[file.to_str().unwrap(), base],
                        &[],
                    );
                    passed += Summary::last_of(&out.stdout).map_or(0, |s| s.passed);
                    if !out.success {
                        writeln!(failures, "{name}:\n{}{}", out.stdout, out.stderr).unwrap();
                    }
                }
                if failures.is_empty() {
                    Ok(passed)
                } else {
                    Err(failures)
                }
            }
            Phase::Build => Ok(0),
        }
    }
}

#[test]
fn swift_toolchain_session() {
    run(&Swift, "swift-session");
}
