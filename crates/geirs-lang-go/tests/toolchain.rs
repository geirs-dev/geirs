//! The Go toolchain session (`geirs_testkit::session`): every
//! usable fixture, Acme and the extra specs on the option sets of `AXES`
//! (`nullable`), in one Go module built once: `go build`, `go vet` (which
//! also builds the test files), `gofmt -l` on the generated files. Specs
//! with operations get the `nethttp` client, so their models build once,
//! inside it. Then `go test` runs the round-trip cases and the behavior
//! tests (`tests/go_models/*_test.go`, `tests/nethttp_go/*_test.go`, dropped
//! into the packages of their spec), and one runner per scenario file and
//! `nullable` mode runs the conformance corpus against `geirs-mock`.
//!
//! Acme, `nullable-matrix` and `enums` are also built on their own, with the
//! `go.mod` the plugin wrote.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::path::Path;

use geirs_lang_go::conformance::{harness as runner_source, pointer_mode_scenario, with_emit_ctx};
use geirs_lang_go::roundtrip::{CaseRef, harness as roundtrip_harness};
use geirs_testkit::conformance::Summary;
use geirs_testkit::generate::{KEEP_DEPRECATED, Scratch, Streaming, spec_ir, spec_ir_with};
use geirs_testkit::matrix::{Axis, EVERYWHERE};
use geirs_testkit::roundtrip::cases_for_ir;
use geirs_testkit::scenario::StreamExtras;
use geirs_testkit::session::{Adapter, Phase, Plan, Spec, Unit, run};
use geirs_testkit::toolchain::{CommandOutput, GO, Language, run_in};

const MODULE: &str = "example.com/gen";

const AXES: &[Axis] = &[Axis {
    name: "nullable",
    values: &["", "nullable = \"generic\""],
}];

const GO_ENV: &[(&str, &str)] = &[("GOTOOLCHAIN", "local"), ("GOFLAGS", "-mod=mod")];

const EDGES: &str = include_str!("nethttp_specs/edges.yaml");
const AWKWARD: &str = include_str!("go_models/awkward.yaml");
const COLLISIONS: &str = include_str!("go_models/collisions.yaml");
const JSON_V2: &str = include_str!("go_models/json_v2.yaml");

/// A deprecated operation (kept) whose signature uses a deprecated type.
const DEPRECATED: &str = r##"
openapi: 3.1.0
info: {title: kept, version: "1"}
paths:
  /old:
    get:
      operationId: old_op
      deprecated: true
      parameters:
        - {name: q, in: query, deprecated: true, schema: {type: string}}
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

/// Scenarios `nullable = "pointer"` cannot run: their request needs an
/// explicit `null` in an optional nullable field (decision nethttp-9). The
/// `generic` variants run them.
const POINTER_MODE_SKIPS: &[&str] = &["acme/patch_explicit_null_clears_a_field"];

/// Specs the behavior tests use in both `nullable` modes, next to
/// `EVERYWHERE`.
const BOTH_MODES: &[&str] = &[
    "defaults-and-examples",
    "edges",
    "nullable-matrix",
    "untagged-union-keys",
];

/// A Go test file dropped into the package of `spec` (`generic`: the unit on
/// the `nullable = "generic"` set). `{pkg}` and `__PKG__` stand for the
/// package name, `__NAME_VALUE__` for a `Settings.Name` value.
struct Behaviour {
    spec: &'static str,
    generic: bool,
    file: &'static str,
    source: &'static str,
}

macro_rules! models {
    ($spec:expr, $generic:expr, $file:literal) => {
        Behaviour {
            spec: $spec,
            generic: $generic,
            file: concat!($file, "_test.go"),
            source: include_str!(concat!("go_models/", $file, "_test.go")),
        }
    };
}

macro_rules! nethttp {
    ($spec:expr, $generic:expr, $file:literal) => {
        Behaviour {
            spec: $spec,
            generic: $generic,
            file: concat!($file, "_test.go"),
            source: include_str!(concat!("nethttp_go/", $file, "_test.go")),
        }
    };
}

const BEHAVIOUR: &[Behaviour] = &[
    models!("defaults-and-examples", false, "read_only"),
    models!("defaults-and-examples", true, "read_only"),
    models!("nullable-matrix", true, "nullable_generic"),
    models!("nullable-matrix", false, "nullable_pointer"),
    models!("enums", false, "enums"),
    models!("tagged-union-external", false, "external"),
    models!("tagged-union-adjacent", false, "adjacent"),
    models!("tagged-union-nested-allof", false, "nested"),
    models!("tagged-union-internal-explicit", false, "internal"),
    models!("json-v2", false, "json_v2"),
    models!("untagged-union", false, "untagged"),
    models!("untagged-union-keys", false, "untagged_keys"),
    models!("untagged-union-keys", true, "untagged_keys"),
    models!("untagged-union-nested", false, "untagged_nested"),
    models!("additional-properties", false, "additional"),
    models!("acme", false, "dates"),
    models!("awkward", false, "awkward_names"),
    models!("collisions", false, "collisions"),
    models!("multipart", false, "form_only"),
    nethttp!("security-schemes", false, "security"),
    nethttp!("security-schemes", false, "options"),
    nethttp!("client-shapes", false, "shapes"),
    nethttp!("binary-and-text-responses", false, "binary"),
    nethttp!("streaming", false, "wire"),
    nethttp!("edges", false, "edges"),
    nethttp!("edges", true, "edges"),
];

/// `fx-enums-o2` → `fx_enums_o2`: directory, package and import path.
fn dir(unit: &str) -> String {
    unit.replace('-', "_")
}

fn go(root: &Path, args: &[&str]) -> Result<CommandOutput, String> {
    let env: Vec<(&str, &Path)> = GO_ENV.iter().map(|(k, v)| (*k, Path::new(*v))).collect();
    checked(run_in(root, "go", args, &env))
}

fn checked(out: CommandOutput) -> Result<CommandOutput, String> {
    if out.success {
        Ok(out)
    } else {
        Err(format!("{}\n{}{}", out.command, out.stdout, out.stderr))
    }
}

fn unit_for<'a>(plan: &'a Plan, spec: &str, generic: bool) -> &'a Unit {
    plan.units
        .iter()
        .find(|u| u.spec == spec && u.variant.is_none() && u.set.id == usize::from(generic))
        .unwrap_or_else(|| panic!("no unit of `{spec}` (generic: {generic})"))
}

fn solo(u: &Unit) -> bool {
    u.variant.is_none()
        && (u.spec == "acme"
            || (u.set.id == 0 && (u.spec == "nullable-matrix" || u.spec == "enums")))
}

struct Go;

impl Adapter for Go {
    type Env = ();

    fn spec(&self) -> Spec {
        let mut everywhere: Vec<&'static str> = EVERYWHERE.to_vec();
        everywhere.extend(BOTH_MODES);
        everywhere.sort_unstable();
        everywhere.dedup();
        let mut behaviour: Vec<&'static str> = BEHAVIOUR.iter().map(|b| b.spec).collect();
        behaviour.dedup();
        Spec {
            language: Language::Go,
            registry: geirs_registry::registry(),
            tools: &[GO],
            models: "encoding-json-v2",
            transport: "nethttp",
            axes: AXES,
            client_axes: &[],
            everywhere,
            extra: vec![
                ("edges", spec_ir(EDGES)),
                ("kept-deprecated", spec_ir_with(DEPRECATED, KEEP_DEPRECATED)),
                ("awkward", spec_ir(AWKWARD)),
                ("collisions", spec_ir(COLLISIONS)),
                ("json-v2", spec_ir(JSON_V2)),
            ],
            streaming: Streaming::Include,
            stream_extras: StreamExtras::Include,
            phases: &[Phase::RoundTrip, Phase::Behaviour, Phase::Conformance],
            behaviour,
            skips: POINTER_MODE_SKIPS,
            case_skips: &[],
            conformance_options: &["nullable = \"generic\""],
        }
    }

    fn base_options(&self, unit: &str) -> String {
        let d = dir(unit);
        format!("module = \"{MODULE}/{d}\"\npackage = \"{d}\"")
    }

    fn prepare(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }

    fn write(&self, (): &(), scratch: &mut Scratch, plan: &Plan) {
        scratch
            .write("go.mod", format!("module {MODULE}\n\ngo 1.27\n"))
            .unwrap();
        let mut total_cases = 0usize;
        for u in &plan.units {
            let d = dir(&u.name);
            for (path, content) in u.output.files() {
                if path != "go.mod" {
                    scratch.write(&format!("{d}/{path}"), content).unwrap();
                }
            }
            if solo(u) {
                scratch.write_tree(&format!("solo/{d}"), &u.output).unwrap();
                if u.client {
                    let own = u.output.get("go.mod").unwrap();
                    assert!(!own.contains("require"), "{d}: {own}");
                }
            }
            if u.spec == "kept-deprecated" {
                assert!(u.output.get("client.go").unwrap().contains(
                    "//\n// Deprecated: this operation is deprecated in the API description.\nfunc (c *Client) OldOp("
                ));
            }
            if u.variant.is_some() {
                continue;
            }
            let cases = cases_for_ir(&u.ir);
            total_cases += cases.iter().map(|c| c.cases.len()).sum::<usize>();
            let refs: Vec<CaseRef> = cases
                .iter()
                .flat_map(|tc| {
                    tc.cases.iter().map(|c| CaseRef {
                        type_id: &tc.type_id,
                        name: &c.name,
                        json: &c.json,
                    })
                })
                .collect();
            let generic = u.set.options().contains("generic");
            scratch
                .write(
                    &format!("{d}/roundtrip_test.go"),
                    roundtrip_harness(&u.ir, &d, generic, &refs),
                )
                .unwrap();
            scratch
                .write(&format!("{d}/roundtrip_cases.json"), &u.cases_json)
                .unwrap();
        }
        assert!(total_cases > 1000, "only {total_cases} cases");

        for b in BEHAVIOUR {
            let d = dir(&unit_for(plan, b.spec, b.generic).name);
            let name_value = if b.generic {
                "NullableValue(name)"
            } else {
                "&name"
            };
            let source = b
                .source
                .replace("{pkg}", &d)
                .replace("__PKG__", &d)
                .replace("__NAME_VALUE__", name_value);
            scratch.write(&format!("{d}/{}", b.file), source).unwrap();
        }

        for run in &plan.conformance {
            let u = &plan.units[run.unit];
            let d = dir(&u.name);
            let mut json = run.file.clone();
            if u.variant.is_none() {
                let kept: Vec<_> = json["scenarios"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| pointer_mode_scenario(&u.ir, s).unwrap())
                    .collect();
                json["scenarios"] = serde_json::Value::Array(kept);
            }
            let main = with_emit_ctx(&u.ir, &u.target, |cx| {
                runner_source(cx, &u.output, &format!("{MODULE}/{d}"))
            });
            scratch
                .write(&format!("runners/{d}/main.go"), main)
                .unwrap();
            scratch
                .write(
                    &format!("runners/{d}/scenarios.json"),
                    serde_json::to_string_pretty(&json).unwrap(),
                )
                .unwrap();
        }
    }

    fn build(&self, (): &(), root: &Path, plan: &Plan) -> Result<(), String> {
        go(root, &["build", "./..."])?;
        go(root, &["vet", "./..."])?;
        let mut args = vec!["-l".to_owned()];
        for u in &plan.units {
            let d = dir(&u.name);
            args.extend(
                u.output
                    .paths()
                    .filter(|p| p.ends_with(".go"))
                    .map(|p| format!("{d}/{p}")),
            );
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = checked(run_in(root, "gofmt", &args, &[]))?;
        if !out.stdout.trim().is_empty() {
            return Err(format!("gofmt -l lists unformatted files:\n{}", out.stdout));
        }
        go(root, &["build", "-o", "bin/", "./runners/..."])?;
        for u in plan.units.iter().filter(|u| solo(u)) {
            let sub = root.join("solo").join(dir(&u.name));
            go(&sub, &["build", "./..."])?;
            go(&sub, &["vet", "./..."])?;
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
        match phase {
            Phase::RoundTrip => {
                go(root, &["test", "-run", "^TestRoundTrip$", "./..."])?;
                Ok(0)
            }
            Phase::Behaviour => {
                let pkgs: Vec<String> = BEHAVIOUR
                    .iter()
                    .map(|b| dir(&unit_for(plan, b.spec, b.generic).name))
                    .collect();
                let mut args = vec!["test", "-count=1", "-skip", "^TestRoundTrip$"];
                let paths: Vec<String> = pkgs.iter().map(|d| format!("./{d}")).collect();
                args.extend(paths.iter().map(String::as_str));
                let out = go(root, &args)?;
                for d in &pkgs {
                    if !out.stdout.contains(&format!("ok  \t{MODULE}/{d}")) {
                        return Err(format!("{d} did not run:\n{}", out.stdout));
                    }
                }
                Ok(0)
            }
            Phase::Conformance => {
                let base = mock.unwrap_or_default();
                let mut passed = 0;
                let mut failures = String::new();
                let mut want = 0;
                for run in &plan.conformance {
                    let u = &plan.units[run.unit];
                    let d = dir(&u.name);
                    want += run.scenarios;
                    let exe = root.join("bin").join(&d);
                    let out = run_in(
                        &root.join("runners").join(&d),
                        exe.to_str().unwrap(),
                        &["scenarios.json", base],
                        &[],
                    );
                    passed += Summary::last_of(&out.stdout).map_or(0, |s| s.passed);
                    if !out.success {
                        failures.push_str(&format!("{}:\n{}{}\n", u.name, out.stdout, out.stderr));
                    }
                }
                if !failures.is_empty() {
                    return Err(failures);
                }
                if passed != want {
                    return Err(format!("{passed} of {want} scenarios passed"));
                }
                Ok(passed)
            }
            Phase::Build => Ok(0),
        }
    }
}

#[test]
fn go_toolchain_session() {
    run(&Go, "go-session");
}
