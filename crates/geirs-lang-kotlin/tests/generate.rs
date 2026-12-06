//! `geirs generate` with the Kotlin language and the kotlinx-serialization
//! backend: output snapshots for every usable fixture and Acme,
//! determinism, options, per-target renames and overrides, deprecation,
//! form-only types, read-only fields.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_config::Target;
use geirs_core::Ir;
use geirs_plugin::{Generated, generate};
use geirs_testkit::generate::{
    Streaming, snapshot_fixtures, target, tree_snapshot, usable_fixtures_with,
};
use geirs_testkit::{fixtures, normalize_fixture_by_name};

fn kotlin(options: &str) -> Target {
    target("kotlin", "kotlinx-serialization", "none", options)
}

fn run(ir: &Ir, t: &Target) -> Generated {
    generate(ir, t, &geirs_registry::registry()).unwrap_or_else(|e| panic!("{e:#?}"))
}

fn file<'a>(g: &'a Generated, suffix: &str) -> &'a str {
    let path = g.output.paths().find(|p| p.ends_with(suffix)).unwrap();
    g.output.get(path).unwrap()
}

/// Every model file of the package, concatenated in path order.
fn models(g: &Generated) -> String {
    g.output
        .paths()
        .filter(|p| {
            p.ends_with(".kt") && !p.ends_with("/ModelRuntime.kt") && !p.ends_with("/Client.kt")
        })
        .filter_map(|p| g.output.get(p))
        .collect::<Vec<_>>()
        .join("\n")
}

fn runtime(g: &Generated) -> &str {
    file(g, "/ModelRuntime.kt")
}

fn fixture(name: &str) -> Ir {
    normalize_fixture_by_name(name).unwrap()
}

/// One snapshot per fixture: the whole generated tree.
#[test]
fn output_snapshots() {
    snapshot_fixtures(&usable_fixtures_with(Streaming::Include), 30, |f, ir| {
        let g = run(ir, &kotlin(""));
        insta::assert_snapshot!(geirs_testkit::snapshot_name(f), tree_snapshot(&g.output));
    });
}

#[test]
fn byte_identical_on_a_second_run() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        let a = run(&ir, &kotlin(""));
        let b = run(&ir, &kotlin(""));
        assert!(a.output == b.output, "{} is not deterministic", f.name);
    }
}

#[test]
fn every_error_fixture_is_excluded_and_every_other_is_usable() {
    let usable: Vec<String> = usable_fixtures_with(Streaming::Include)
        .into_iter()
        .map(|(f, _)| f.name)
        .collect();
    for f in fixtures() {
        assert_eq!(
            usable.contains(&f.name),
            !f.name.starts_with("errors/"),
            "{}",
            f.name
        );
    }
}

#[test]
fn project_layout_and_options() {
    let ir = fixture("enums");
    let g = run(&ir, &kotlin(""));
    let paths: Vec<&str> = g.output.paths().collect();
    assert!(paths.contains(&"build.gradle.kts"), "{paths:?}");
    assert!(paths.contains(&"settings.gradle.kts"), "{paths:?}");
    assert!(
        paths
            .iter()
            .any(|p| p.starts_with("src/main/kotlin/enums/client/")
                && !p.ends_with("/ModelRuntime.kt")),
        "{paths:?}"
    );
    assert!(
        paths.contains(&"src/main/kotlin/enums/client/ModelRuntime.kt"),
        "{paths:?}"
    );
    let build = g.output.get("build.gradle.kts").unwrap();
    assert!(
        build.contains("kotlin(\"jvm\") version \"2.4.21\""),
        "{build}"
    );
    assert!(build.contains("explicitApi()"));
    assert!(build.contains("JvmTarget.JVM_11"));
    assert!(build.contains("kotlinx-serialization-json:1.12.0"));
    let settings = g.output.get("settings.gradle.kts").unwrap();
    assert!(
        settings.contains("rootProject.name = \"enums-client\""),
        "{settings}"
    );
    assert!(models(&g).contains("\npackage enums.client\n"));

    // An Android app's module: no versions, no repositories, no settings.
    let g = run(
        &ir,
        &kotlin(
            "package = \"com.example.pets\"\ngradle = \"module\"\naccess = \"internal\"\njvm_target = \"17\"",
        ),
    );
    assert!(
        g.output
            .paths()
            .any(|p| p.starts_with("src/main/kotlin/com/example/pets/")
                && !p.ends_with("/ModelRuntime.kt"))
    );
    assert!(!g.output.contains("settings.gradle.kts"));
    let build = g.output.get("build.gradle.kts").unwrap();
    assert!(build.contains("    kotlin(\"jvm\")\n"), "{build}");
    assert!(!build.contains("version"), "{build}");
    assert!(!build.contains("explicitApi"), "{build}");
    assert!(build.contains("JvmTarget.JVM_17"));
    assert!(!build.contains("repositories"));
    let m = models(&g);
    assert!(m.contains("\npackage com.example.pets\n"));
    assert!(!m.contains("public "), "{m}");
    assert!(!runtime(&g).contains("public "));

    let g = run(&ir, &kotlin("gradle = \"none\"\nproject = \"pets\""));
    assert!(!g.output.contains("build.gradle.kts"));
    assert!(g.output.paths().filter(|p| p.ends_with(".kt")).count() >= 2);
}

#[test]
fn keyword_package_segments_are_escaped() {
    let ir = fixture("enums");
    let g = run(&ir, &kotlin("package = \"com.example.in\""));
    assert!(
        g.output
            .paths()
            .any(|p| p.starts_with("src/main/kotlin/com/example/in/")
                && !p.ends_with("/ModelRuntime.kt"))
    );
    assert!(models(&g).contains("package com.example.`in`"));
}

#[test]
fn bad_options_are_rejected() {
    let ir = fixture("enums");
    for bad in [
        "access = \"private\"",
        "datetime = \"instant\"",
        "uuid = \"kotlin\"",
        "package = \"Com.Example\"",
        "package = \"1bad\"",
        "gradle = \"maven\"",
        "jvm_target = \"9\"",
        "bogus = 1",
    ] {
        let r = generate(&ir, &kotlin(bad), &geirs_registry::registry());
        assert!(r.is_err(), "{bad} accepted");
    }
}

#[test]
fn nullable_matrix_states() {
    let ir = fixture("nullable-matrix");
    let g = run(&ir, &kotlin(""));
    let m = models(&g);
    assert!(m.contains("public val req: String,"), "{m}");
    assert!(m.contains("public val reqNull: String?,"), "{m}");
    assert!(m.contains("public val opt: String? = null,"), "{m}");
    assert!(
        m.contains("public val optNull: Nullable<String> = Nullable.Absent,"),
        "{m}"
    );
    assert!(m.contains("@EncodeDefault(EncodeDefault.Mode.NEVER)"));
    let r = runtime(&g);
    assert!(r.contains("sealed interface Nullable<out T>"), "{r}");
    assert!(r.contains("decodeNotNullMark()"));
}

#[test]
fn enums_open_and_closed() {
    let ir = fixture("enums");
    let g = run(&ir, &kotlin(""));
    let m = models(&g);
    assert!(m.contains("public sealed interface Awkward {"), "{m}");
    assert!(m.contains("public data class Unknown(override val value: String) : Awkward"));
    assert!(m.contains("public fun of(value: String): Awkward = when (value) {"));
    assert!(m.contains("override val value: Long get() = 1L"), "{m}");
}

#[test]
fn closed_enums_are_enum_classes() {
    // `x-geirs-closed` (or the fixture's closed enums) give an enum class.
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        let models = models(&run(&ir, &kotlin("")));
        if models.contains("enum class ") {
            assert!(
                models.contains(".entries.firstOrNull { it.value == value }"),
                "{}",
                f.name
            );
            return;
        }
    }
    panic!("no fixture has a closed enum");
}

#[test]
fn unions_of_every_style() {
    for (name, needle) in [
        ("tagged-union-internal-explicit", "jsonTag(obj, "),
        ("tagged-union-external", "obj.entries.singleOrNull()"),
        ("tagged-union-adjacent", "obj["),
        ("untagged-union", "// not this variant: try the next one"),
    ] {
        let g = run(&fixture(name), &kotlin(""));
        let m = models(&g);
        assert!(m.contains("sealed interface "), "{name}: {m}");
        assert!(m.contains(needle), "{name}: {needle}\n{m}");
    }
}

#[test]
fn variants_named_like_their_union_are_suffixed() {
    let g = run(&fixture("reserved-words"), &kotlin(""));
    let m = models(&g);
    assert!(m.contains("public data object SelfVariant : Self {"), "{m}");
}

#[test]
fn additional_and_read_only_use_the_wrapping_serializer() {
    let g = run(&fixture("additional-properties"), &kotlin(""));
    let m = models(&g);
    assert!(m.contains("@KeepGeneratedSerializer"), "{m}");
    assert!(m.contains("@Transient"));
    assert!(m.contains("= emptyMap(),"));
    assert!(m.contains("generatedSerializer()"));

    let g = run(&fixture("defaults-and-examples"), &kotlin(""));
    let m = models(&g);
    assert!(
        m.contains("private val readOnly: Set<String> = setOf("),
        "{m}"
    );
    assert!(m.contains("JsonObject(obj - readOnly)"), "{m}");
}

#[test]
fn deprecated_items_are_annotated_and_suppressed_once() {
    let g = run(&fixture("deprecated"), &kotlin(""));
    let m = models(&g);
    assert!(m.contains("@file:Suppress(\"DEPRECATION\")"), "{m}");
    assert!(m.contains("@Deprecated(\"this is deprecated in the API description\")"));
    let g = run(&fixture("enums"), &kotlin(""));
    assert!(!models(&g).contains("Suppress"));
}

#[test]
fn form_only_types_use_file_upload_and_no_serializer() {
    let g = run(&fixture("multipart"), &kotlin(""));
    let m = models(&g);
    assert!(m.contains("FileUpload"), "{m}");
    assert!(runtime(&g).contains("class FileUpload("));
    assert!(m.contains("Sent as a form body only"));
}

#[test]
fn date_time_and_uuid_modes() {
    let ir = fixture("acme");
    let g = run(&ir, &kotlin(""));
    let m = models(&g);
    assert!(m.contains("@file:UseSerializers("), "{m}");
    assert!(m.contains("OffsetDateTime"));
    assert!(runtime(&g).contains("object OffsetDateTimeSerializer"));
    let g = run(&ir, &kotlin("datetime = \"string\"\nuuid = \"string\""));
    let m = models(&g);
    assert!(!m.contains("OffsetDateTime"), "{m}");
    assert!(!m.contains("UUID"));
    assert!(!runtime(&g).contains("OffsetDateTimeSerializer"));
}

fn with_names(extra: &str) -> Target {
    let text = format!(
        "[[targets]]\nlanguage = \"kotlin\"\nmodels = \"kotlinx-serialization\"\ntransport = \"none\"\nout = \"out\"\n{extra}"
    );
    geirs_config::Config::parse(&text)
        .unwrap()
        .targets
        .remove(0)
}

#[test]
fn per_target_names_override() {
    let ir = fixture("nullable-matrix");
    let t = with_names(
        "[targets.names]\n\"type:Matrix\" = \"Grid\"\n\"field:Matrix.req_null\" = \"maybe\"\n",
    );
    let g = run(&ir, &t);
    let m = models(&g);
    assert!(m.contains("public data class Grid("), "{m}");
    assert!(
        m.contains("@SerialName(\"req_null\")\n    public val maybe: String?,"),
        "{m}"
    );
}

#[test]
fn type_override_skips_the_type() {
    let ir = fixture("enums");
    let id = ir.types.keys().next().unwrap().as_str().to_owned();
    let t = with_names(&format!(
        "[targets.types]\n\"{id}\" = {{ type = \"com.example.Thing\" }}\n"
    ));
    let g = run(&ir, &t);
    let def = ir.types.get(&geirs_core::TypeId::new(id)).unwrap();
    let name = geirs_plugin::Naming::type_name(&geirs_lang_kotlin::KotlinNaming, &def.name);
    let m = models(&g);
    assert!(!m.contains(&format!("interface {name} ")), "{m}");
    assert!(!m.contains(&format!("class {name}(")), "{m}");
}

#[test]
fn validation_on_warns_and_is_ignored() {
    let g = run(&fixture("constraints"), &kotlin("validation = \"on\""));
    assert!(
        g.diagnostics.iter().any(|d| d.code == "W-SPEC-IGNORED"),
        "{:?}",
        g.diagnostics
    );
    assert!(models(&g).contains("Constraints:"));
}

#[test]
fn templates_are_listed_with_versions() {
    let r = geirs_registry::report(&geirs_registry::registry());
    let k = r.languages.iter().find(|l| l.id == "kotlin").unwrap();
    assert_eq!(k.models.len(), 1);
    assert_eq!(k.models[0].id, "kotlinx-serialization");
    assert!(k.templates.iter().all(|t| t.version >= 1));
    assert!(k.models[0].templates.iter().all(|t| t.version >= 1));
    let ids: Vec<&str> = k.transports.iter().map(|t| t.id.as_str()).collect();
    assert!(ids.contains(&"okhttp"), "{ids:?}");
    assert!(
        k.transports
            .iter()
            .all(|t| t.templates.iter().all(|t| t.version >= 1))
    );
}
