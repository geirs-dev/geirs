//! One toolchain check session per language.
//!
//! [`run`] owns the steps every language's toolchain checks share:
//!
//! 1. opt-in and toolchain probing ([`crate::toolchain`]), then
//!    [`Adapter::prepare`];
//! 2. the units: every usable fixture and extra spec, each on the option
//!    sets [`crate::matrix::plan`] draws (client axes on clients only),
//!    generated once. A spec with
//!    operations is generated with the transport, so its models build once,
//!    inside the client. The subjects of conformance and behavior are also
//!    generated on set 0;
//! 3. one [`Scratch`] directory, written by [`Adapter::write`], then pruned;
//! 4. one [`Adapter::build`];
//! 5. each phase of [`Spec::phases`] on that build, conformance against one
//!    `geirs-mock`;
//! 6. one panic that lists every failure by phase.
//!
//! The adapter supplies what differs per language: its project files, its
//! build and run commands, and how it reads its tools' results.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use geirs_config::Target;
use geirs_core::{Diagnostics, Ir};
use geirs_plugin::{Output, Registry};
use serde_json::Value;

use crate::generate::{Scratch, Streaming, package_name, target, usable_fixtures_with};
use crate::matrix::{Axis, OptionSet, option_sets, plan};
use crate::scenario::{ScenarioFile, StreamExtras, load_runnable_with, scenarios_dir};
use crate::toolchain::{Language, Toolchain};

/// A step of a session, in run order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    /// Compile, lint and type check every unit.
    Build,
    /// Every case of [`crate::roundtrip::cases_with_authored`] on every
    /// unit: the generated ones, then a fixture's `cases.json`.
    RoundTrip,
    /// The language's hand-written tests of generated clients.
    Behaviour,
    /// Every runnable scenario of `conformance/scenarios`, through
    /// `geirs-mock`.
    Conformance,
}

/// What a language's session builds and runs.
#[allow(missing_debug_implementations)] // `Registry` has no `Debug`
pub struct Spec {
    pub language: Language,
    /// `geirs_registry::registry()` (testkit cannot depend on the
    /// registry, which depends on every language crate).
    pub registry: Registry,
    /// Probed in order; the first missing one skips the session.
    pub tools: &'static [Toolchain],
    /// The model backend (`codable`).
    pub models: &'static str,
    /// The transport of the specs with operations, or `"none"`.
    pub transport: &'static str,
    /// The options the session varies ([`crate::matrix`]).
    pub axes: &'static [Axis],
    /// Options of the transport, varied on client units only (`async`).
    pub client_axes: &'static [Axis],
    /// Fixtures built on every option set, next to Acme.
    pub everywhere: Vec<&'static str>,
    /// Test-only specs (`edges`), built like fixtures: `(name, ir)`.
    pub extra: Vec<(&'static str, Ir)>,
    /// Whether specs with streaming responses take part.
    pub streaming: Streaming,
    /// Whether conformance runs the scenarios that need the stream handle
    /// (`docs/conformance.md` §4.1).
    pub stream_extras: StreamExtras,
    /// The phases after [`Phase::Build`], in order.
    pub phases: &'static [Phase],
    /// Specs (fixture or extra names) the behavior tests use; each is also
    /// built on set 0.
    pub behaviour: Vec<&'static str>,
    /// Conformance scenarios this transport cannot run on set 0, as
    /// `<spec>/<name>`. Each must exist: a stale entry fails the session.
    pub skips: &'static [&'static str],
    /// Authored round-trip cases this language fails, as
    /// `<spec>/<type>/<case>`, each for a filed decoder bug. They are left
    /// out of every unit of the spec. Each must exist: a stale entry fails
    /// the session.
    pub case_skips: &'static [&'static str],
    /// `[targets.options]` lines whose clients also run the whole corpus,
    /// skips included: each adds one unit per scenario spec, on set 0 plus
    /// that line (`nullable = "generic"`).
    pub conformance_options: &'static [&'static str],
}

/// One generated package.
#[derive(Debug)]
pub struct Unit {
    /// Unique and stable: [`package_name`] plus the set's suffix
    /// (`fx-enums`, `fx-enums-o2`). The adapter adapts it to its language.
    pub name: String,
    /// The fixture or extra spec name (`enums`, `edges`).
    pub spec: String,
    pub ir: Ir,
    pub set: OptionSet,
    /// Generated with the transport.
    pub client: bool,
    /// Index into [`Spec::conformance_options`] for a conformance variant
    /// (`fx-acme-c1`), `None` for a planned unit.
    pub variant: Option<usize>,
    /// The target it was generated with.
    pub target: Target,
    pub output: Output,
    /// What generation reported (warnings only: an error fails the plan).
    pub diagnostics: Diagnostics,
    /// The round-trip cases of `ir`, generated then authored, as JSON.
    pub cases_json: String,
}

/// The scenarios of one spec, run against its set-0 unit or one of its
/// conformance variants.
#[derive(Debug)]
pub struct ConformanceRun {
    /// Index into [`Plan::units`].
    pub unit: usize,
    /// The scenario file without the skipped scenarios.
    pub file: Value,
    /// How many scenarios it holds.
    pub scenarios: usize,
}

/// Everything a session builds.
#[derive(Debug)]
pub struct Plan {
    pub units: Vec<Unit>,
    pub conformance: Vec<ConformanceRun>,
}

impl Plan {
    /// The unit of `spec` on set 0.
    pub fn default_unit(&self, spec: &str) -> Option<&Unit> {
        self.units
            .iter()
            .find(|u| u.spec == spec && u.set.id == 0 && u.variant.is_none())
    }
}

/// A language's side of a session. Every method may panic with a message;
/// `build` and `run` return the tool output as `Err` instead, so the
/// session can report it with its phase.
pub trait Adapter {
    /// What [`Adapter::prepare`] makes (a Python environment), or `()`.
    type Env;

    fn spec(&self) -> Spec;

    /// The `[targets.options]` lines every unit gets before its set's
    /// (`package = "FxEnums"`).
    fn base_options(&self, unit: &str) -> String;

    /// Runs once the tools are found. `Err` skips the session, or fails it
    /// under `GEIRS_REQUIRE_TOOLCHAINS=1`.
    fn prepare(&self, scratch: &Path) -> Result<Self::Env, String>;

    /// Writes the units and the project files into `scratch`. The session
    /// prunes it afterwards.
    fn write(&self, env: &Self::Env, scratch: &mut Scratch, plan: &Plan);

    /// Builds everything once.
    fn build(&self, env: &Self::Env, root: &Path, plan: &Plan) -> Result<(), String>;

    /// Runs `phase` on the build. `mock` is the `geirs-mock` base URL, only
    /// for [`Phase::Conformance`]. Returns how many cases or scenarios
    /// passed; for conformance the session checks it against the corpus.
    fn run(
        &self,
        env: &Self::Env,
        root: &Path,
        plan: &Plan,
        phase: Phase,
        mock: Option<&str>,
    ) -> Result<usize, String>;
}

/// Runs the session of `adapter` in the scratch directory `name`.
///
/// # Panics
///
/// Once, at the end, listing every failure by phase; or at once when the
/// tools are missing under `GEIRS_REQUIRE_TOOLCHAINS=1`.
pub fn run<A: Adapter>(adapter: &A, name: &str) {
    let spec = adapter.spec();
    let what = format!("{name} toolchain session");
    if !spec.language.opted_in(&what) || !spec.tools.iter().all(|t| t.ensure(&what)) {
        return;
    }
    let mut scratch = Scratch::new(name);
    let env = match adapter.prepare(scratch.path()) {
        Ok(env) => env,
        Err(e) if crate::toolchain::toolchains_required() => {
            panic!("{what}: {e}; GEIRS_REQUIRE_TOOLCHAINS=1 makes this a failure")
        }
        Err(e) => {
            eprintln!("SKIPPED {what}: {e}");
            return;
        }
    };
    let mut mock = None;
    let failures = session(adapter, &spec, &mut scratch, &env, || {
        mock.get_or_insert_with(crate::mock::start_mock)
            .base
            .clone()
    });
    assert!(
        failures.is_empty(),
        "{what} (in {}):\n{}",
        scratch.path().display(),
        failures.join("\n")
    );
}

/// Plans, writes, builds and runs every phase; returns the failures, each
/// prefixed with its phase. A build failure ends the session. `mock` gives
/// the `geirs-mock` base URL, and is called only for conformance.
fn session<A: Adapter>(
    adapter: &A,
    spec: &Spec,
    scratch: &mut Scratch,
    env: &A::Env,
    mut mock: impl FnMut() -> String,
) -> Vec<String> {
    let plan = make_plan(adapter, spec);
    adapter.write(env, scratch, &plan);
    scratch
        .prune()
        .unwrap_or_else(|e| panic!("{}: {e}", scratch.path().display()));
    let root = scratch.path();
    if let Err(out) = adapter.build(env, root, &plan) {
        return vec![format!("[Build] {out}")];
    }
    let mut failures = Vec::new();
    for &phase in spec.phases {
        let base = (phase == Phase::Conformance).then(&mut mock);
        match adapter.run(env, root, &plan, phase, base.as_deref()) {
            Err(out) => failures.push(format!("[{phase:?}] {out}")),
            Ok(passed) if phase == Phase::Conformance => {
                let want: usize = plan.conformance.iter().map(|c| c.scenarios).sum();
                if passed != want {
                    failures.push(format!("[Conformance] {passed} of {want} scenarios passed"));
                }
            }
            Ok(_) => {}
        }
    }
    failures
}

fn make_plan<A: Adapter>(adapter: &A, spec: &Spec) -> Plan {
    let sets = option_sets(spec.axes, spec.client_axes);
    let usable = usable_fixtures_with(spec.streaming);
    let authored: BTreeMap<String, PathBuf> = usable
        .iter()
        .filter_map(|(f, _)| Some((f.name.clone(), f.cases.clone()?)))
        .collect();
    let mut specs: Vec<(String, String, Ir)> = usable
        .into_iter()
        .map(|(f, ir)| (package_name(&f), f.name, ir))
        .collect();
    specs.extend(
        spec.extra
            .iter()
            .map(|(n, ir)| (format!("fx-{n}"), (*n).to_owned(), ir.clone())),
    );
    let files = if spec.phases.contains(&Phase::Conformance) {
        load_runnable_with(&scenarios_dir(), spec.streaming, spec.stream_extras)
            .unwrap_or_else(|e| panic!("conformance scenarios: {e}"))
    } else {
        Vec::new()
    };
    let needs_default: BTreeSet<&str> = files
        .iter()
        .map(|(_, f)| f.spec.as_str())
        .chain(spec.behaviour.iter().copied())
        .collect();
    let mut pairs: Vec<(&(String, String, Ir), &OptionSet)> =
        plan(&specs, |(_, n, _)| n, &sets, &spec.everywhere);
    for s in &specs {
        let has_default = pairs.iter().any(|(p, set)| p.1 == s.1 && set.id == 0);
        if needs_default.contains(s.1.as_str())
            && !has_default
            && let Some(zero) = sets.first()
        {
            pairs.push((s, zero));
        }
    }
    pairs.sort_by(|(a, x), (b, y)| a.1.cmp(&b.1).then(x.id.cmp(&y.id)));
    let has_client = |ir: &Ir| !ir.operations.is_empty() && spec.transport != "none";
    // Without a client, two sets that differ only in client values build
    // the same package.
    let mut seen = BTreeSet::new();
    pairs.retain(|(s, set)| {
        has_client(&s.2) || seen.insert((s.1.clone(), set.without_client().values))
    });
    let skipped: RefCell<BTreeSet<String>> = RefCell::new(BTreeSet::new());
    let generate = |base: &str, name: &str, ir: &Ir, set: &OptionSet, variant: Option<usize>| {
        let unit = match variant {
            Some(v) => format!("{base}-c{}", v + 1),
            None => format!("{base}{}", set.suffix("-")),
        };
        let client = has_client(ir);
        let set = if client {
            set.clone()
        } else {
            set.without_client()
        };
        let transport = if client { spec.transport } else { "none" };
        let extra = variant.map_or("", |v| spec.conformance_options[v]);
        let options = format!(
            "{}\n{}\n{extra}",
            adapter.base_options(&unit),
            set.options()
        );
        let t = target(spec.language.id(), spec.models, transport, &options);
        let generated = geirs_plugin::generate(ir, &t, &spec.registry)
            .unwrap_or_else(|e| panic!("{unit}: {e:?}"));
        Unit {
            name: unit,
            spec: name.to_owned(),
            ir: ir.clone(),
            set,
            client,
            variant,
            target: t,
            output: generated.output,
            diagnostics: generated.diagnostics,
            cases_json: serde_json::to_string(&without_case_skips(
                crate::roundtrip::cases_with_authored(ir, authored.get(name).map(PathBuf::as_path)),
                name,
                spec.case_skips,
                &mut skipped.borrow_mut(),
            ))
            .unwrap_or_else(|e| panic!("{e}")),
        }
    };
    let mut units: Vec<Unit> = pairs
        .into_iter()
        .map(|((base, name, ir), set)| generate(base, name, ir, set, None))
        .collect();
    if let Some(zero) = sets.first() {
        for v in 0..spec.conformance_options.len() {
            for (_, file) in &files {
                if let Some((base, name, ir)) = specs.iter().find(|s| s.1 == file.spec) {
                    units.push(generate(base, name, ir, zero, Some(v)));
                }
            }
        }
    }
    let stale: Vec<&str> = spec
        .case_skips
        .iter()
        .copied()
        .filter(|s| !skipped.borrow().contains(*s))
        .collect();
    assert!(
        stale.is_empty(),
        "round-trip case skips that match no case: {stale:?}"
    );
    let conformance = conformance_runs(&units, &files, spec.skips);
    Plan { units, conformance }
}

/// `cases` without the ones `skips` names for `spec`; adds the names it
/// dropped to `skipped`.
fn without_case_skips(
    mut cases: Vec<crate::roundtrip::TypeCases>,
    spec: &str,
    skips: &[&str],
    skipped: &mut BTreeSet<String>,
) -> Vec<crate::roundtrip::TypeCases> {
    for tc in &mut cases {
        tc.cases.retain(|c| {
            let key = format!("{spec}/{}/{}", tc.type_id, c.name);
            let skip = skips.contains(&key.as_str());
            if skip {
                skipped.insert(key);
            }
            !skip
        });
    }
    cases
}

fn conformance_runs(
    units: &[Unit],
    files: &[(std::path::PathBuf, ScenarioFile)],
    skips: &[&str],
) -> Vec<ConformanceRun> {
    let mut dropped = Vec::new();
    let mut runs = Vec::new();
    for (i, unit) in units.iter().enumerate() {
        if unit.set.id != 0 {
            continue;
        }
        let Some((_, file)) = files.iter().find(|(_, f)| f.spec == unit.spec) else {
            continue;
        };
        let (json, gone) = if unit.variant.is_none() {
            crate::conformance::without_skipped(file, skips)
        } else {
            crate::conformance::without_skipped(file, &[])
        };
        let scenarios = file.scenarios.len() - gone.len();
        dropped.extend(gone);
        runs.push(ConformanceRun {
            unit: i,
            file: json,
            scenarios,
        });
    }
    for (path, file) in files {
        assert!(
            runs.iter().any(|r| units[r.unit].spec == file.spec),
            "{}: no fixture `{}`",
            path.display(),
            file.spec
        );
    }
    if !files.is_empty() {
        let mut want: Vec<&str> = skips.to_vec();
        want.sort_unstable();
        dropped.sort_unstable();
        assert_eq!(dropped, want, "the skipped conformance scenarios changed");
    }
    runs
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::{Adapter, Phase, Plan, Spec, session};
    use crate::generate::{Scratch, Streaming};
    use crate::matrix::Axis;
    use crate::scenario::StreamExtras;
    use crate::toolchain::Language;

    const AXES: &[Axis] = &[Axis {
        name: "access",
        values: &["", "access = \"internal\""],
    }];

    const CLIENT_AXES: &[Axis] = &[Axis {
        name: "client",
        values: &["", "coroutines = \"1.10.0\""],
    }];

    /// Records each call; fails where told to. Kotlin, because its
    /// generator runs no external formatter.
    #[derive(Default)]
    struct Fake {
        log: RefCell<Vec<String>>,
        plan: RefCell<Option<(usize, BTreeSet<String>)>>,
        fail_build: bool,
        fail: Option<Phase>,
        short_by: usize,
        /// Units whose cases include an authored one.
        authored: RefCell<usize>,
    }

    impl Adapter for Fake {
        type Env = ();

        fn spec(&self) -> Spec {
            Spec {
                language: Language::Kotlin,
                registry: geirs_registry::registry(),
                tools: &[],
                models: "kotlinx-serialization",
                transport: "okhttp",
                axes: AXES,
                client_axes: CLIENT_AXES,
                everywhere: vec!["enums"],
                extra: Vec::new(),
                streaming: Streaming::Skip,
                stream_extras: StreamExtras::Skip,
                phases: &[Phase::RoundTrip, Phase::Behaviour, Phase::Conformance],
                behaviour: vec!["client-shapes"],
                skips: &[],
                case_skips: &[],
                conformance_options: &["access = \"internal\""],
            }
        }

        fn base_options(&self, unit: &str) -> String {
            format!("package = \"fx.{}\"", unit.replace('-', "_"))
        }

        fn prepare(&self, _: &Path) -> Result<(), String> {
            Ok(())
        }

        fn write(&self, (): &(), scratch: &mut Scratch, plan: &Plan) {
            self.log.borrow_mut().push("write".to_owned());
            for u in &plan.units {
                let client = &u.set.values[u.set.client_from..];
                assert!(
                    u.client || client.iter().all(|v| v.is_empty()),
                    "{}: client options without a client",
                    u.name
                );
            }
            *self.authored.borrow_mut() = plan
                .units
                .iter()
                .filter(|u| u.cases_json.contains("\"fit:"))
                .count();
            let names = plan.units.iter().map(|u| u.name.clone()).collect();
            *self.plan.borrow_mut() = Some((plan.units.len(), names));
            let variants = plan.units.iter().filter(|u| u.variant.is_some()).count();
            assert_eq!(
                plan.conformance.len(),
                2 * variants,
                "set 0 and one variant per spec"
            );
            scratch.write("marker", "x").unwrap();
        }

        fn build(&self, (): &(), _: &Path, _: &Plan) -> Result<(), String> {
            self.log.borrow_mut().push("build".to_owned());
            if self.fail_build {
                Err("boom".to_owned())
            } else {
                Ok(())
            }
        }

        fn run(
            &self,
            (): &(),
            _: &Path,
            plan: &Plan,
            phase: Phase,
            mock: Option<&str>,
        ) -> Result<usize, String> {
            self.log.borrow_mut().push(format!("{phase:?} {mock:?}"));
            if self.fail == Some(phase) {
                return Err("bad".to_owned());
            }
            let all: usize = plan.conformance.iter().map(|c| c.scenarios).sum();
            Ok(all - self.short_by)
        }
    }

    fn go(fake: &Fake, name: &str) -> Vec<String> {
        let mut scratch = Scratch::new(&format!("session-unit-{name}-{}", std::process::id()));
        let failures = session(fake, &fake.spec(), &mut scratch, &(), || {
            "http://mock".to_owned()
        });
        std::fs::remove_dir_all(scratch.path()).unwrap();
        failures
    }

    #[test]
    fn generates_once_builds_once_and_runs_every_phase_in_order() {
        let fake = Fake::default();
        assert_eq!(go(&fake, "ok"), Vec::<String>::new());
        assert_eq!(
            *fake.log.borrow(),
            [
                "write",
                "build",
                "RoundTrip None",
                "Behaviour None",
                "Conformance Some(\"http://mock\")"
            ]
        );
        let (count, names) = fake.plan.borrow().clone().unwrap();
        assert_eq!(count, names.len(), "unit names are unique");
        assert!(names.contains("fx-acme") && names.contains("fx-acme-o1"));
        assert!(
            names.contains("fx-client-shapes"),
            "a behaviour spec gets set 0"
        );
        let of = |spec: &str| {
            names
                .iter()
                .filter(|n| {
                    n.strip_prefix(spec)
                        .is_some_and(|r| r.is_empty() || r.starts_with("-o"))
                })
                .count()
        };
        assert_eq!(of("fx-acme"), 4, "a client gets every set");
        assert_eq!(of("fx-enums"), 2, "one unit per set without client values");
        assert!(
            names.contains("fx-acme-c1"),
            "one conformance variant per scenario spec"
        );
    }

    #[test]
    fn a_build_failure_ends_the_session() {
        let fake = Fake {
            fail_build: true,
            ..Fake::default()
        };
        assert_eq!(go(&fake, "build"), ["[Build] boom"]);
        assert_eq!(*fake.log.borrow(), ["write", "build"]);
    }

    #[test]
    fn every_phase_failure_is_reported() {
        let fake = Fake {
            fail: Some(Phase::RoundTrip),
            short_by: 1,
            ..Fake::default()
        };
        let failures = go(&fake, "phases");
        assert!(*fake.authored.borrow() > 0, "no unit has an authored case");
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert_eq!(failures[0], "[RoundTrip] bad");
        assert!(
            failures[1].starts_with("[Conformance] ") && failures[1].ends_with("scenarios passed"),
            "{}",
            failures[1]
        );
    }
}
