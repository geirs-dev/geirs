//! The Kotlin round-trip runner: one Gradle project that compiles the
//! sources of every generated package (each in its own Kotlin package)
//! together with a runner, in explicit API mode with warnings as errors,
//! then runs every case of the round-trip case files.
//!
//! ```text
//! <harness>/settings.gradle.kts
//! <harness>/build.gradle.kts                   source dirs: every package's src/main/kotlin
//! <harness>/src/main/kotlin/geirs/rt/Main.kt   the checker (same for all) and main()
//! <harness>/src/main/kotlin/geirs/rt/<T>.kt    one `when` arm per type: TypeId → serializer
//! <harness>/cases/<label>.json                 the cases
//! ```
//!
//! Decoding and encoding use the default `Json` configuration: the models
//! must not depend on how the caller configures it. Comparison is
//! semantic (key order ignored, numbers by value).

use geirs_core::{Ir, Primitive, StringFormat, TypeKind, TypeRef};
use geirs_plugin::Naming;

use crate::KotlinNaming;
use crate::naming::package_code;
use crate::options::{DateTimeMode, UuidMode};
use crate::serialization::fallback_case;

/// One generated package under test.
#[derive(Debug)]
pub struct Entry<'a> {
    pub ir: &'a Ir,
    /// The Kotlin package of the generated sources (`fx_enums`).
    pub package: String,
    /// Where the package is, relative to the harness directory
    /// (`../fx-enums`).
    pub package_path: String,
    /// A label (the case file name, `fx-enums`).
    pub label: String,
    /// `datetime` and `uuid` as generated.
    pub datetime: DateTimeMode,
    pub uuid: UuidMode,
    /// The contents of the case file.
    pub cases_json: String,
}

/// The Kotlin Gradle plugin and kotlinx.serialization versions of the
/// harness (the defaults of the options).
fn versions() -> (String, String) {
    let d = crate::KotlinOptions::default();
    (d.kotlin, d.serialization)
}

const MAIN: &str = r#"// Round-trip runner (generated for tests).

package geirs.rt

import kotlinx.serialization.KSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import java.math.BigDecimal
import kotlin.system.exitProcess

internal class Case(
    val name: String,
    val json: JsonElement,
    val expect: String,
    val encoded: JsonElement?,
)

internal class Failure(message: String) : Exception(message)

/** Semantic equality: key order ignored, numbers by value. */
internal fun same(a: JsonElement, b: JsonElement): Boolean = when {
    a is JsonObject && b is JsonObject -> a.keys == b.keys && a.all { (k, v) -> same(v, b.getValue(k)) }
    a is JsonArray && b is JsonArray -> a.size == b.size && a.indices.all { same(a[it], b[it]) }
    a is JsonNull || b is JsonNull -> a is JsonNull && b is JsonNull
    a is JsonPrimitive && b is JsonPrimitive && !a.isString && !b.isString ->
        a.content == b.content ||
            (a.content.toBigDecimalOrNull()?.let { x -> b.content.toBigDecimalOrNull()?.let { x.compareTo(it) == 0 } } ?: false)
    a is JsonPrimitive && b is JsonPrimitive -> a.isString == b.isString && a.content == b.content
    else -> false
}

internal class Runner {
    private var passed = 0
    private val failures = mutableListOf<String>()

    fun run(label: String, dispatch: (String, Case) -> Unit) {
        val files = Json.parseToJsonElement(File("cases/$label.json").readText()).jsonArray
        for (typeCases in files) {
            val type = typeCases.jsonObject.getValue("type").jsonPrimitive.content
            for (c in typeCases.jsonObject.getValue("cases").jsonArray) {
                val o = c.jsonObject
                val case = Case(
                    o.getValue("name").jsonPrimitive.content,
                    o.getValue("json"),
                    o.getValue("expect").jsonPrimitive.content,
                    o["encoded"]?.takeIf { it !is JsonNull },
                )
                try {
                    dispatch(type, case)
                    passed++
                } catch (e: Exception) {
                    failures += "FAIL $label $type ${case.name}: $e"
                }
            }
        }
    }

    fun <T> check(serializer: KSerializer<T>, case: Case, isUnknown: ((T) -> Boolean)? = null) {
        val decoded = try {
            Json.decodeFromString(serializer, case.json.toString())
        } catch (e: IllegalArgumentException) {
            if (case.expect == "decode_error") return
            throw Failure("decode failed: $e")
        }
        if (case.expect == "decode_error") throw Failure("expected a decode error, decoded $decoded")
        if (case.expect == "unknown_preserved" && (isUnknown == null || !isUnknown(decoded))) {
            throw Failure("expected the unknown variant, got $decoded")
        }
        val back = Json.parseToJsonElement(Json.encodeToString(serializer, decoded))
        val want = case.encoded ?: case.json
        if (!same(back, want)) throw Failure("re-encoded as $back, expected $want")
        // Decoding the re-encoded value gives an equal value (unless the
        // encoding dropped something on purpose, such as read-only fields).
        if (case.encoded == null) {
            val again = Json.decodeFromString(serializer, back.toString())
            if (again.toString() != decoded.toString()) throw Failure("decoded again as $again, first as $decoded")
        }
    }

    fun finish() {
        println("$passed passed, ${failures.size} failed")
        failures.forEach(::println)
        if (failures.isNotEmpty()) exitProcess(1)
    }
}
"#;

/// The serializer expression of `ty`, fully qualified.
fn ser(e: &Entry, pkg: &str, ty: &TypeRef) -> String {
    let naming = KotlinNaming;
    match ty {
        TypeRef::Primitive(p) => match p {
            Primitive::Integer { bits, signed } => format!(
                "{}.serializer()",
                match (bits, signed) {
                    (8, true) => "Byte",
                    (16, true) => "Short",
                    (32, true) => "Int",
                    (8, false) => "UByte",
                    (16, false) => "UShort",
                    (32, false) => "UInt",
                    (_, false) => "ULong",
                    _ => "Long",
                }
            ),
            Primitive::Float { bits: 32 } => "Float.serializer()".into(),
            Primitive::Float { .. } => "Double.serializer()".into(),
            Primitive::Bool => "Boolean.serializer()".into(),
            Primitive::Binary => format!("{pkg}.Base64Serializer"),
            Primitive::JsonValue => "kotlinx.serialization.json.JsonElement.serializer()".into(),
            Primitive::String { format } => match format {
                Some(StringFormat::DateTime) if e.datetime == DateTimeMode::Offset => {
                    format!("{pkg}.OffsetDateTimeSerializer")
                }
                Some(StringFormat::Uuid) if e.uuid == UuidMode::Java => {
                    format!("{pkg}.UuidSerializer")
                }
                _ => "String.serializer()".into(),
            },
        },
        TypeRef::Named { id } => match e.ir.types.get(id) {
            Some(def) => match &def.kind {
                TypeKind::Alias(a) if def.recursive_via.is_empty() => ser(e, pkg, &a.target),
                _ => format!("{pkg}.{}.serializer()", naming.type_name(&def.name)),
            },
            None => format!("{pkg}.{}.serializer()", id.as_str()),
        },
        TypeRef::Array { items } => format!(
            "kotlinx.serialization.builtins.ListSerializer({})",
            ser(e, pkg, items)
        ),
        TypeRef::Map { values } => format!(
            "kotlinx.serialization.builtins.MapSerializer(String.serializer(), {})",
            ser(e, pkg, values)
        ),
        TypeRef::Nullable { inner } => format!("{}.nullable", ser(e, pkg, inner)),
    }
}

/// `fx-enums-alt` → `runFxEnumsAlt`.
fn run_fn(label: &str) -> String {
    let mut s = "run".to_owned();
    for part in label.split(|c: char| !c.is_ascii_alphanumeric()) {
        let mut c = part.chars();
        if let Some(f) = c.next() {
            s.push(f.to_ascii_uppercase());
            s.push_str(c.as_str());
        }
    }
    s
}

fn dispatch_file(e: &Entry) -> String {
    let naming = KotlinNaming;
    let pkg = package_code(&e.package);
    let mut arms = String::new();
    for (id, def) in &e.ir.types {
        if def.usage.form && !def.usage.json {
            continue;
        }
        let id_lit = naming.string_literal(id.as_str());
        let s = ser(e, &pkg, &TypeRef::Named { id: id.clone() });
        match fallback_case(&naming, def) {
            Some(unknown) => arms.push_str(&format!(
                "            {id_lit} -> rt.check({s}, case) {{ it is {pkg}.{}.{unknown} }}\n",
                naming.type_name(&def.name)
            )),
            None => arms.push_str(&format!("            {id_lit} -> rt.check({s}, case)\n")),
        }
    }
    format!(
        "// Round-trip runner (generated for tests).\n\n@file:Suppress(\"DEPRECATION\")\n\npackage geirs.rt\n\nimport kotlinx.serialization.builtins.nullable\nimport kotlinx.serialization.builtins.serializer\n\ninternal fun {f}(rt: Runner) {{\n    rt.run({label}) {{ type, case ->\n        when (type) {{\n{arms}            else -> throw Failure(\"unknown type $type\")\n        }}\n    }}\n}}\n",
        f = run_fn(&e.label),
        label = naming.string_literal(&e.label),
    )
}

/// `(path, content)` of the harness project for `entries`.
pub fn harness(entries: &[Entry]) -> Vec<(String, String)> {
    let (kotlin, serialization) = versions();
    let mut files = Vec::new();
    let mut dirs = String::new();
    let mut calls = String::new();
    for e in entries {
        dirs.push_str(&format!(
            "            kotlin.srcDir({:?})\n",
            format!("{}/src/main/kotlin", e.package_path)
        ));
        calls.push_str(&format!("    {}(rt)\n", run_fn(&e.label)));
        files.push((
            format!(
                "src/main/kotlin/geirs/rt/{}.kt",
                run_fn(&e.label).trim_start_matches("run")
            ),
            dispatch_file(e),
        ));
        files.push((format!("cases/{}.json", e.label), e.cases_json.clone()));
    }
    files.push((
        "src/main/kotlin/geirs/rt/Main.kt".to_owned(),
        format!(
            "{MAIN}\npublic fun main() {{\n    val rt = Runner()\n{calls}    rt.finish()\n}}\n"
        ),
    ));
    // One big compilation: the compiler runs in Gradle's JVM, with room.
    files.push((
        "gradle.properties".to_owned(),
        "org.gradle.jvmargs=-Xmx4g\nkotlin.compiler.execution.strategy=in-process\n".to_owned(),
    ));
    files.push((
        "settings.gradle.kts".to_owned(),
        "pluginManagement {\n    repositories {\n        gradlePluginPortal()\n        mavenCentral()\n    }\n}\n\ndependencyResolutionManagement {\n    repositories {\n        mavenCentral()\n    }\n}\n\nrootProject.name = \"geirs-roundtrip\"\n".to_owned(),
    ));
    files.push((
        "build.gradle.kts".to_owned(),
        format!(
            "plugins {{\n    kotlin(\"jvm\") version \"{kotlin}\"\n    kotlin(\"plugin.serialization\") version \"{kotlin}\"\n    application\n}}\n\njava {{\n    sourceCompatibility = JavaVersion.VERSION_17\n    targetCompatibility = JavaVersion.VERSION_17\n}}\n\nkotlin {{\n    explicitApi()\n    compilerOptions {{\n        allWarningsAsErrors.set(true)\n        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)\n    }}\n    sourceSets {{\n        main {{\n{dirs}        }}\n    }}\n}}\n\ndependencies {{\n    implementation(\"org.jetbrains.kotlinx:kotlinx-serialization-json:{serialization}\")\n}}\n\napplication {{\n    mainClass.set(\"geirs.rt.MainKt\")\n}}\n"
        ),
    ));
    files
}
