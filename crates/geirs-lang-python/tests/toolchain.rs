//! The Python toolchain sessions (`geirs_testkit::session`), one
//! lane per (model backend, transport) pair: `pydantic2` and `dataclasses`
//! models, each with the `httpx2` and the `aiohttp` client.
//!
//! A lane builds every usable fixture, Acme and the edge specs on the option
//! sets of its axes, once, in one scratch directory (`units/<package>/`):
//!
//! 1. ruff: `ruff check` with the strict rule set of each generated
//!    `pyproject.toml` and `ruff format --check`, no suppressions. Each unit
//!    also gets `smoke.py`, which uses every codec snippet the way a
//!    transport does (sorted and formatted by ruff first, as the plugin's
//!    formatter hook does for models);
//! 2. `ty` with its strict rules and `mypy --strict`, each **once per
//!    Python version** of the lane (`common::ty_check`,
//!    `common::mypy_strict`).
//!
//! Then the round-trip cases and the behavior scripts run with an
//! interpreter, and the conformance corpus against `geirs-mock`. A unit
//! targeting Python 3.11 runs on a 3.11 interpreter, one targeting 3.12 or
//! 3.13 on a 3.13 interpreter. In the `httpx2` lanes, a models-only unit
//! targeting 3.11 runs where only the models' own requirements are
//! installed (none for `dataclasses`).

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

mod common;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use common::{MYPY, TY, mypy_strict, ty_check, uv_python_env};
use geirs_config::Target;
use geirs_core::{Ir, TypeKind, TypeRef};
use geirs_testkit::conformance::Summary;
use geirs_testkit::generate::{
    KEEP_DEPRECATED, Scratch, Streaming, shared_target_dir, spec_ir, spec_ir_with,
};
use geirs_testkit::matrix::{Axis, EVERYWHERE};
use geirs_testkit::scenario::StreamExtras;
use geirs_testkit::session::{Adapter, Phase, Plan, Spec, Unit, run};
use geirs_testkit::toolchain::{Language, PYTHON, RUFF, run_in};
use serde_json::{Value, json};

const EDGES: &str = include_str!("httpx2_edges.yaml");
const RECURSIVE_ALIASES: &str = include_str!("recursive_aliases.yaml");
const MODELS_BEHAVIOUR: &str = include_str!("behaviour.py");
const DATACLASSES_BEHAVIOUR: &str = include_str!("dataclasses_behaviour.py");
const HTTPX2_BEHAVIOUR: &str = include_str!("httpx2.py");
const AIOHTTP_BEHAVIOUR: &str = include_str!("aiohttp.py");

const PY312: &str = "python = \"3.12\"";
const PY313: &str = "python = \"3.13\"";
const NO_VALIDATION: &str = "validation = \"off\"";
const BLOCKING_ONLY: &str = "async = false";
const ASYNC_ONLY: &str = "sync = false";
/// The `httpx2` clients that also run the corpus: blocking-only, then
/// async-only. The behavior script reads their `client-shapes` builds.
const HTTPX2_CONFORMANCE: &[&str] = &[BLOCKING_ONLY, ASYNC_ONLY];

/// The default is 3.11.
const PYTHON_AXIS: Axis = Axis {
    name: "python",
    values: &["", PY312, PY313],
};
const SCALARS_AXIS: Axis = Axis {
    name: "scalars",
    values: &["", "datetime = \"string\"\nuuid = \"string\""],
};
const VALIDATION_AXIS: Axis = Axis {
    name: "validation",
    values: &["", NO_VALIDATION],
};
const AXES: &[Axis] = &[PYTHON_AXIS, SCALARS_AXIS, VALIDATION_AXIS];
/// Options of the `httpx2` transport: both clients are the default.
const HTTPX2_CLIENT_AXES: &[Axis] = &[Axis {
    name: "mode",
    values: &["", BLOCKING_ONLY, ASYNC_ONLY],
}];

/// Built on every option set next to the shared ones: `constraints` is the
/// spec the behavior scripts need with validation on, and the options change
/// the imports `recursive-aliases` needs.
const HTTPX2_EVERYWHERE: &[&str] = &[
    "client-shapes",
    "enums",
    "nullable-matrix",
    "tuples",
    "constraints",
    "recursive-aliases",
];

const PYDANTIC_HTTPX2_SPECS: &[&str] = &[
    "additional-properties",
    "constraints",
    "defaults-and-examples",
    "deprecated",
    "enums",
    "multipart",
    "nullable-matrix",
    "tagged-union-adjacent",
    "tagged-union-external",
    "tagged-union-internal-inferred",
    "tagged-union-nested-allof",
    "client-shapes",
    "edges",
    "security-schemes",
    "untagged-union-best-fit",
    "untagged-union-overlap",
];
const DATACLASSES_HTTPX2_SPECS: &[&str] = &[
    "acme",
    "additional-properties",
    "constraints",
    "defaults-and-examples",
    "deprecated",
    "enums",
    "multipart",
    "nullable-matrix",
    "tagged-union-adjacent",
    "tagged-union-external",
    "tagged-union-internal-inferred",
    "tagged-union-nested-allof",
    "untagged-union",
    "untagged-union-overlap",
];
const AIOHTTP_SPECS: &[&str] = &["client-shapes", "security-schemes"];

const WITH_BEHAVIOUR: &[Phase] = &[Phase::RoundTrip, Phase::Behaviour, Phase::Conformance];
const WITHOUT_BEHAVIOUR: &[Phase] = &[Phase::RoundTrip, Phase::Conformance];

/// One (model backend, transport) pair.
struct Lane {
    name: &'static str,
    models: &'static str,
    transport: &'static str,
    /// What an interpreter of the lane installs.
    requirements: &'static [&'static str],
    /// Venv directories (under the shared target dir) for Python 3.11 and
    /// 3.13.
    venvs: (&'static str, &'static str),
    /// A 3.11 interpreter without the transport, for models-only units: venv
    /// directory and its requirements.
    models_only: Option<(&'static str, &'static [&'static str])>,
    axes: &'static [Axis],
    client_axes: &'static [Axis],
    everywhere: &'static [&'static str],
    /// Adds the test-only spec `deprecated-kept`.
    deprecated_kept: bool,
    behaviour_specs: &'static [&'static str],
    /// `(file name, source)` of the behavior scripts. Never named after a
    /// package they import: the scratch directory is on the type checkers'
    /// search path.
    scripts: &'static [(&'static str, &'static str)],
    /// The clients the conformance runner drives on set 0 (`false`:
    /// blocking).
    modes: &'static [bool],
    conformance_options: &'static [&'static str],
}

impl Lane {
    fn dataclasses(&self) -> bool {
        self.models == "dataclasses"
    }

    /// The Python the unit targets.
    fn version(&self, u: &Unit) -> &'static str {
        if u.set.values.contains(&PY313) {
            "3.13"
        } else if u.set.values.contains(&PY312) {
            "3.12"
        } else {
            "3.11"
        }
    }
}

const PYDANTIC_HTTPX2: Lane = Lane {
    name: "pydantic2-httpx2",
    models: "pydantic2",
    transport: "httpx2",
    requirements: &[
        "pydantic>=2.10,<3",
        "typing-extensions>=4.12",
        "httpx2>=2.16,<3",
    ],
    venvs: ("py-venv-httpx2-311", "py-venv-httpx2-313"),
    models_only: Some((
        "py-venv-311",
        &["pydantic>=2.10,<3", "typing-extensions>=4.12"],
    )),
    axes: AXES,
    client_axes: HTTPX2_CLIENT_AXES,
    everywhere: HTTPX2_EVERYWHERE,
    deprecated_kept: true,
    behaviour_specs: PYDANTIC_HTTPX2_SPECS,
    scripts: &[
        ("models_behaviour.py", MODELS_BEHAVIOUR),
        ("client_behaviour.py", HTTPX2_BEHAVIOUR),
    ],
    modes: &[false, true],
    conformance_options: HTTPX2_CONFORMANCE,
};

const DATACLASSES_HTTPX2: Lane = Lane {
    name: "dataclasses-httpx2",
    models: "dataclasses",
    transport: "httpx2",
    requirements: &["httpx2>=2.16,<3", "typing-extensions>=4.12"],
    venvs: ("py-venv-httpx2-only-311", "py-venv-httpx2-only-313"),
    models_only: Some(("py-venv-311-bare", &["pip"])),
    axes: AXES,
    client_axes: HTTPX2_CLIENT_AXES,
    everywhere: HTTPX2_EVERYWHERE,
    deprecated_kept: true,
    behaviour_specs: DATACLASSES_HTTPX2_SPECS,
    scripts: &[("models_behaviour.py", DATACLASSES_BEHAVIOUR)],
    modes: &[false, true],
    conformance_options: HTTPX2_CONFORMANCE,
};

const PYDANTIC_AIOHTTP: Lane = Lane {
    name: "pydantic2-aiohttp",
    models: "pydantic2",
    transport: "aiohttp",
    requirements: &[
        "pydantic>=2.10,<3",
        "typing-extensions>=4.12",
        "aiohttp>=3.10,<4",
        "yarl>=1.9,<2",
    ],
    venvs: ("py-venv-aiohttp-311", "py-venv-aiohttp-313"),
    models_only: None,
    axes: AXES,
    client_axes: &[],
    everywhere: EVERYWHERE,
    deprecated_kept: false,
    behaviour_specs: AIOHTTP_SPECS,
    scripts: &[("client_behaviour.py", AIOHTTP_BEHAVIOUR)],
    modes: &[true],
    conformance_options: &[],
};

const DATACLASSES_AIOHTTP: Lane = Lane {
    name: "dataclasses-aiohttp",
    models: "dataclasses",
    transport: "aiohttp",
    requirements: &[
        "aiohttp>=3.10,<4",
        "typing-extensions>=4.12",
        "yarl>=1.9,<2",
    ],
    venvs: ("py-venv-aiohttp-only-311", "py-venv-aiohttp-only-313"),
    models_only: None,
    axes: AXES,
    client_axes: &[],
    everywhere: EVERYWHERE,
    deprecated_kept: false,
    behaviour_specs: &[],
    scripts: &[],
    modes: &[true],
    conformance_options: &[],
};

/// The interpreters of a lane.
struct Env {
    /// Python 3.11: the oldest every transport supports.
    min: PathBuf,
    /// Python 3.13, for the units that target 3.12 and 3.13.
    top: PathBuf,
    /// Python 3.11 without the transport, for models-only units.
    models_only: Option<PathBuf>,
}

fn validates(u: &Unit) -> bool {
    !u.set.values.contains(&NO_VALIDATION)
}

/// The round-trip samples ignore constraints (`7` for every integer), and
/// `pydantic2` validates as it decodes, so these specs' samples fail with
/// validation on. The `httpx2` lane also builds both with it off.
fn breaks_constraints(u: &Unit) -> bool {
    validates(u) && ["acme", "constraints"].contains(&u.spec.as_str())
}

fn ident(unit: &str) -> String {
    unit.replace('-', "_")
}

fn head(text: &str, n: usize) -> String {
    text.lines().take(n).collect::<Vec<_>>().join("\n")
}

/// `from .models import` lines for the models a snippet names.
fn model_imports(code: &geirs_plugin::Code) -> Vec<String> {
    code.models()
        .into_iter()
        .map(|(_, name)| format!("from .models import {name}"))
        .collect()
}

/// A module that uses every codec snippet the way a transport does: the
/// code of `encode_json`, `decode_json`, `encode_text`, `decode_text` and
/// (`dataclasses`) `validate` for each type, as function bodies. Checked
/// with the same strict linters.
fn smoke_module(ir: &Ir, t: &Target, validate: bool) -> String {
    geirs_plugin::with_emit_ctx(&geirs_lang_python::PYTHON, ir, t, |cx| {
        let codec = cx.codec();
        let mut imports = BTreeSet::new();
        let mut body = String::new();
        for (i, (id, def)) in ir.types.iter().enumerate() {
            if def.usage.form && !def.usage.json && matches!(def.kind, TypeKind::Struct(_)) {
                continue;
            }
            let named = TypeRef::Named { id: id.clone() };
            if def.usage.json {
                let ty = match i % 3 {
                    0 => named.clone(),
                    1 => TypeRef::array(named.clone()),
                    _ => TypeRef::nullable(named.clone()),
                };
                let expr = cx.type_expr(&ty);
                imports.extend(expr.imports.clone());
                imports.extend(model_imports(&expr.code));
                let enc = codec.encode_json(cx, &ty, "value");
                let dec = codec.decode_json(cx, &ty, "data");
                assert!(enc.fallible && dec.fallible);
                imports.extend(enc.imports.clone());
                imports.extend(model_imports(&enc.code));
                imports.extend(dec.imports.clone());
                imports.extend(model_imports(&dec.code));
                let check = match validate.then(|| codec.validate(cx, &ty, "value")).flatten() {
                    Some(v) => {
                        imports.extend(v.imports.clone());
                        imports.extend(model_imports(&v.code));
                        format!("    {}\n", v.code)
                    }
                    None => String::new(),
                };
                body.push_str(&format!(
                    "\n\ndef encode_{i}(value: {0}) -> bytes:\n{check}    return {1}\n\n\ndef decode_{i}(data: bytes) -> {0}:\n    return {2}\n",
                    expr.code, enc.code, dec.code
                ));
            }
            if def.usage.param_or_header && matches!(def.kind, TypeKind::Enum(_)) {
                let expr = cx.type_expr(&named);
                imports.extend(expr.imports.clone());
                imports.extend(model_imports(&expr.code));
                let enc = codec.encode_text(cx, &named, "value");
                let dec = codec.decode_text(cx, &named, "text");
                imports.extend(enc.imports.clone());
                imports.extend(model_imports(&enc.code));
                imports.extend(dec.imports.clone());
                imports.extend(model_imports(&dec.code));
                body.push_str(&format!(
                    "\n\ndef text_{i}(value: {0}) -> str:\n    return {1}\n\n\ndef parse_{i}(text: str) -> {0}:\n    return {2}\n",
                    expr.code, enc.code, dec.code
                ));
            }
        }
        let imports: Vec<String> = imports.into_iter().collect();
        format!(
            "\"\"\"Codec snippets as a transport uses them (generated for tests).\"\"\"\n\nfrom __future__ import annotations\n\n{}\n{body}",
            imports.join("\n")
        )
    })
}

/// A step's output as the `Err` of a session phase.
fn failure(dir: &Path, out: &geirs_testkit::toolchain::CommandOutput) -> String {
    format!(
        "{} (in {})\n{}{}",
        out.command,
        dir.display(),
        head(&out.stdout, 80),
        out.stderr
    )
}

fn step(root: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    let out = run_in(root, program, args, &[]);
    if out.success {
        Ok(())
    } else {
        Err(failure(root, &out))
    }
}

impl Lane {
    /// The unit of `spec` on a set that satisfies `pick`, the lowest set
    /// first.
    fn find<'a>(&self, plan: &'a Plan, spec: &str, pick: impl Fn(&Unit) -> bool) -> &'a Unit {
        plan.units
            .iter()
            .find(|u| u.spec == spec && pick(u))
            .unwrap_or_else(|| {
                panic!(
                    "{}: no `{spec}` unit on a set the behaviour needs",
                    self.name
                )
            })
    }

    /// `packages.json`: which unit serves which role in the behavior
    /// scripts.
    fn packages(&self, plan: &Plan) -> Value {
        let entry_of =
            |name: &str| json!({"package": ident(name), "dir": format!("units/{}", ident(name))});
        let entry = |u: &Unit| entry_of(&u.name);
        let mut defaults = serde_json::Map::new();
        for spec in self.behaviour_specs {
            let u = plan
                .default_unit(spec)
                .unwrap_or_else(|| panic!("{}: no default unit for `{spec}`", self.name));
            defaults.insert((*spec).to_owned(), entry(u));
        }
        let mut roles = serde_json::Map::new();
        roles.insert("default".to_owned(), Value::Object(defaults));
        if self.behaviour_specs.contains(&"constraints") {
            let u = self.find(plan, "constraints", |u| {
                validates(u) && self.version(u) == "3.11"
            });
            roles.insert("validation".to_owned(), json!({"constraints": entry(u)}));
            let u = self.find(plan, "constraints", |u| {
                !validates(u) && self.version(u) == "3.11"
            });
            roles.insert("unvalidated".to_owned(), json!({"constraints": entry(u)}));
        }
        if self.transport == "httpx2" && self.behaviour_specs.contains(&"client-shapes") {
            for (role, option) in [("sync_only", BLOCKING_ONLY), ("async_only", ASYNC_ONLY)] {
                let v = self
                    .conformance_options
                    .iter()
                    .position(|o| *o == option)
                    .unwrap_or_else(|| panic!("{}: no conformance variant `{option}`", self.name));
                let u = self.find(plan, "client-shapes", |u| u.variant == Some(v));
                roles.insert(role.to_owned(), json!({"client-shapes": entry(u)}));
            }
        }
        Value::Object(roles)
    }

    /// The interpreters that run each unit: `(label, python, units)`.
    fn groups<'a>(
        &self,
        env: &'a Env,
        plan: &'a Plan,
    ) -> Vec<(&'static str, &'a Path, Vec<&'a Unit>)> {
        let by = |f: &dyn Fn(&Unit) -> bool| {
            plan.units
                .iter()
                .filter(|u| !(self.models == "pydantic2" && breaks_constraints(u)))
                .filter(|u| f(u))
                .collect::<Vec<_>>()
        };
        let bare = |u: &Unit| env.models_only.is_some() && !u.client;
        let mut groups = vec![
            (
                "3.11",
                env.min.as_path(),
                by(&|u| self.version(u) == "3.11" && !bare(u)),
            ),
            (
                "3.13",
                env.top.as_path(),
                by(&|u| self.version(u) >= "3.12"),
            ),
        ];
        if let Some(python) = &env.models_only {
            groups.push((
                "3.11 without the transport",
                python.as_path(),
                by(&|u| self.version(u) == "3.11" && bare(u)),
            ));
        }
        groups
    }

    /// The clients the conformance runner drives for the run of `u`.
    fn run_modes(&self, u: &Unit) -> Vec<bool> {
        match u.variant.map(|v| self.conformance_options[v]) {
            Some(BLOCKING_ONLY) => vec![false],
            Some(_) => vec![true],
            None => self.modes.to_vec(),
        }
    }

    fn python_args(&self, script: &str) -> Vec<String> {
        let mut args = Vec::new();
        if self.dataclasses() {
            args.push("-I".to_owned());
        }
        args.push(script.to_owned());
        args
    }
}

/// A missing nullable key rules a best-fit variant out (geirs-dev/geirs#214).
const MISSING_NULLABLE: [&str; 2] = [
    "untagged-union-nested/Nul/fit:a_missing_nullable_key_does_not_rule_a_variant_out",
    "untagged-union-nested/NulOther/fit:a_missing_nullable_key_does_not_rule_a_variant_out",
];

const DATACLASSES_CASE_SKIPS: &[&str] = &MISSING_NULLABLE;

const PYDANTIC_CASE_SKIPS: &[&str] = &[
    MISSING_NULLABLE[0],
    MISSING_NULLABLE[1],
    // `additionalProperties` values are not validated (geirs-dev/geirs#215).
    "untagged-union-keys/Extra/fit:an_extra_property_of_no_variant",
];

impl Adapter for Lane {
    type Env = Env;

    fn spec(&self) -> Spec {
        let mut extra = vec![
            ("edges", spec_ir(EDGES)),
            ("recursive-aliases", spec_ir(RECURSIVE_ALIASES)),
        ];
        if self.deprecated_kept {
            let text = std::fs::read_to_string(
                geirs_testkit::fixtures_dir()
                    .join("deprecated")
                    .join("openapi.yaml"),
            )
            .unwrap();
            extra.push(("deprecated-kept", spec_ir_with(&text, KEEP_DEPRECATED)));
        }
        Spec {
            language: Language::Python,
            registry: geirs_registry::registry(),
            tools: &[RUFF, TY, MYPY, PYTHON],
            models: self.models,
            transport: self.transport,
            axes: self.axes,
            client_axes: self.client_axes,
            everywhere: self.everywhere.to_vec(),
            extra,
            streaming: Streaming::Include,
            stream_extras: StreamExtras::Include,
            phases: if self.scripts.is_empty() {
                WITHOUT_BEHAVIOUR
            } else {
                WITH_BEHAVIOUR
            },
            behaviour: self.behaviour_specs.to_vec(),
            skips: &[],
            case_skips: if self.dataclasses() {
                DATACLASSES_CASE_SKIPS
            } else {
                PYDANTIC_CASE_SKIPS
            },
            conformance_options: self.conformance_options,
        }
    }

    fn base_options(&self, unit: &str) -> String {
        format!("package = \"{}\"", ident(unit))
    }

    fn prepare(&self, _: &Path) -> Result<Env, String> {
        let dir = |name: &str| shared_target_dir().join(name);
        let make = |name: &str, version: &str, requirements: &[&str]| {
            uv_python_env(&dir(name), version, requirements).ok_or_else(|| {
                format!("uv could not make a Python {version} with {requirements:?}")
            })
        };
        let min = make(self.venvs.0, "3.11", self.requirements)?;
        let top = make(self.venvs.1, "3.13", self.requirements)?;
        let models_only = self
            .models_only
            .map(|(name, requirements)| make(name, "3.11", requirements))
            .transpose()?;
        Ok(Env {
            min,
            top,
            models_only,
        })
    }

    fn write(&self, _: &Env, scratch: &mut Scratch, plan: &Plan) {
        let registry_dataclasses = self.dataclasses();
        for u in &plan.units {
            let dir = format!("units/{}", ident(&u.name));
            let package = ident(&u.name);
            scratch.write_tree(&dir, &u.output).unwrap();
            assert!(u.diagnostics.is_empty(), "{}: {:?}", u.name, u.diagnostics);
            if u.client {
                assert!(
                    u.output.get(&format!("src/{package}/client.py")).is_some(),
                    "{}: no client",
                    u.name
                );
            } else if registry_dataclasses {
                let deps: Vec<&String> = u.output.dependencies().keys().collect();
                assert!(deps.is_empty(), "{}: dependencies {deps:?}", u.name);
            }
            scratch
                .write(
                    &format!("{dir}/src/{package}/smoke.py"),
                    smoke_module(&u.ir, &u.target, registry_dataclasses),
                )
                .unwrap();
            let dispatch = if registry_dataclasses {
                geirs_lang_python::roundtrip::dataclasses_dispatch(&u.ir, &package)
            } else {
                geirs_lang_python::roundtrip::dispatch(&u.ir, &package)
            };
            scratch
                .write(&format!("rt/{}/dispatch.py", u.name), dispatch)
                .unwrap();
            scratch
                .write(&format!("rt/{}/cases.json", u.name), &u.cases_json)
                .unwrap();
        }
        let runner = if registry_dataclasses {
            geirs_lang_python::roundtrip::DATACLASSES_RUNNER
        } else {
            geirs_lang_python::roundtrip::RUNNER
        };
        scratch.write("run.py", runner).unwrap();
        for (name, source) in self.scripts {
            scratch.write(name, source).unwrap();
        }
        scratch
            .write(
                "packages.json",
                serde_json::to_string_pretty(&self.packages(plan)).unwrap(),
            )
            .unwrap();

        scratch
            .write("conformance.py", geirs_lang_python::conformance::RUNNER)
            .unwrap();
        for run in &plan.conformance {
            let u = &plan.units[run.unit];
            let dispatch = geirs_lang_python::conformance::dispatch_for(
                &u.ir,
                &u.spec,
                &ident(&u.name),
                &self.run_modes(u),
                self.models,
            );
            scratch
                .write(
                    &format!("conf/{}/dispatch.json", u.name),
                    serde_json::to_string_pretty(&dispatch).unwrap(),
                )
                .unwrap();
            scratch
                .write(
                    &format!("conf/{}/scenarios.json", u.name),
                    serde_json::to_string_pretty(&run.file).unwrap(),
                )
                .unwrap();
        }
    }

    fn build(&self, env: &Env, root: &Path, plan: &Plan) -> Result<(), String> {
        let smokes: Vec<String> = plan
            .units
            .iter()
            .map(|u| format!("units/{0}/src/{0}/smoke.py", ident(&u.name)))
            .collect();
        let smokes: Vec<&str> = smokes.iter().map(String::as_str).collect();
        let with = |head: &[&'static str], tail: &[&str]| -> Vec<String> {
            head.iter()
                .map(|s| (*s).to_owned())
                .chain(tail.iter().map(|s| (*s).to_owned()))
                .collect()
        };
        let run = |program: &str, args: Vec<String>| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            step(root, program, &args)
        };
        run(
            "ruff",
            with(
                &[
                    "check",
                    "--no-cache",
                    "--quiet",
                    "--fix",
                    "--exit-zero",
                    "--select",
                    "I,F401",
                ],
                &smokes,
            ),
        )?;
        run("ruff", with(&["format", "--no-cache", "--quiet"], &smokes))?;

        let all: Vec<&Unit> = plan.units.iter().collect();
        let dirs: Vec<String> = all
            .iter()
            .map(|u| format!("units/{}/src", ident(&u.name)))
            .collect();
        let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
        run("ruff", with(&["check", "--no-cache", "--quiet"], &dirs))?;
        run(
            "ruff",
            with(&["format", "--check", "--no-cache", "--quiet"], &dirs),
        )?;

        let packages: Vec<(&str, &str)> = all
            .iter()
            .zip(&dirs)
            .map(|(u, d)| (*d, self.version(u)))
            .collect();
        let out = ty_check(root, &packages, Some(&env.top));
        if !out.success {
            return Err(failure(root, &out));
        }
        let out = mypy_strict(root, &packages, Some(&env.top));
        if !out.success {
            return Err(failure(root, &out));
        }
        Ok(())
    }

    fn run(
        &self,
        env: &Env,
        root: &Path,
        plan: &Plan,
        phase: Phase,
        mock: Option<&str>,
    ) -> Result<usize, String> {
        let mut failures = String::new();
        match phase {
            Phase::RoundTrip => {
                for (label, python, units) in self.groups(env, plan) {
                    let mut args = self.python_args("run.py");
                    for u in units {
                        args.push(
                            root.join("units")
                                .join(ident(&u.name))
                                .join("src")
                                .display()
                                .to_string(),
                        );
                        args.push(
                            root.join("rt")
                                .join(&u.name)
                                .join("dispatch.py")
                                .display()
                                .to_string(),
                        );
                        args.push(
                            root.join("rt")
                                .join(&u.name)
                                .join("cases.json")
                                .display()
                                .to_string(),
                        );
                    }
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    let out = run_in(root, python.to_str().unwrap(), &args, &[]);
                    if !out.success {
                        let _ = write!(
                            failures,
                            "round trip on Python {label}: {}",
                            failure(root, &out)
                        );
                    }
                }
            }
            Phase::Behaviour => {
                // The scripts' packages target 3.11, so both interpreters can
                // import them.
                for (script, _) in self.scripts {
                    for python in [&env.min, &env.top] {
                        let mut args = self.python_args(script);
                        args.push(root.display().to_string());
                        args.push(root.join("packages.json").display().to_string());
                        let args: Vec<&str> = args.iter().map(String::as_str).collect();
                        let out = run_in(root, python.to_str().unwrap(), &args, &[]);
                        if !out.success {
                            let _ = write!(failures, "{script}: {}", failure(root, &out));
                        }
                    }
                }
            }
            Phase::Conformance => {
                let mut args = vec![
                    "conformance.py".to_owned(),
                    mock.unwrap_or_default().to_owned(),
                ];
                for run in &plan.conformance {
                    let u = &plan.units[run.unit];
                    let package = root.join("units").join(ident(&u.name)).join("src");
                    let conf = root.join("conf").join(&u.name);
                    args.push(package.display().to_string());
                    args.push(conf.join("dispatch.json").display().to_string());
                    args.push(conf.join("scenarios.json").display().to_string());
                }
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                let out = run_in(root, env.min.to_str().unwrap(), &args, &[]);
                if !out.success {
                    return Err(failure(root, &out));
                }
                // `<mode> <spec>: N passed, M failed` per run and mode.
                let (mut blocking, mut asynchronous) = (0, 0);
                for line in out.stdout.lines() {
                    let Some((head, rest)) = line.split_once(": ") else {
                        continue;
                    };
                    if !rest.ends_with(" failed") {
                        continue;
                    }
                    let n = Summary::parse(line).map_or(0, |s| s.passed);
                    match head.split_once(' ').map(|(m, _)| m) {
                        Some("sync") => blocking += n,
                        Some("async") => asynchronous += n,
                        _ => {}
                    }
                }
                let mut total = 0;
                for (mode, n) in [(false, blocking), (true, asynchronous)] {
                    let want: usize = plan
                        .conformance
                        .iter()
                        .filter(|r| self.run_modes(&plan.units[r.unit]).contains(&mode))
                        .map(|r| r.scenarios)
                        .sum();
                    if n != want {
                        let name = if mode { "async" } else { "sync" };
                        return Err(format!(
                            "{n} of {want} scenarios passed with the {name} client:\n{}",
                            out.stdout
                        ));
                    }
                    total += n;
                }
                let both: usize = plan
                    .conformance
                    .iter()
                    .filter(|r| self.run_modes(&plan.units[r.unit]).len() == 2)
                    .map(|r| r.scenarios)
                    .sum();
                return Ok(total - both);
            }
            Phase::Build => {}
        }
        if failures.is_empty() {
            Ok(0)
        } else {
            Err(failures)
        }
    }
}

#[test]
fn python_pydantic2_httpx2_session() {
    run(&PYDANTIC_HTTPX2, "python-pydantic2-httpx2-session");
}

#[test]
fn python_dataclasses_httpx2_session() {
    run(&DATACLASSES_HTTPX2, "python-dataclasses-httpx2-session");
}

#[test]
fn python_pydantic2_aiohttp_session() {
    run(&PYDANTIC_AIOHTTP, "python-pydantic2-aiohttp-session");
}

#[test]
fn python_dataclasses_aiohttp_session() {
    run(&DATACLASSES_AIOHTTP, "python-dataclasses-aiohttp-session");
}
