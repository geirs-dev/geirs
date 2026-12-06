//! The Kotlin conformance runner (`docs/conformance.md` §3): one Gradle
//! project that compiles the sources of every generated `okhttp` client (each
//! in its own package) with one runner file per client, then runs every
//! scenario of the corpus against `geirs-mock`.
//!
//! ```text
//! <runner>/settings.gradle.kts, build.gradle.kts, gradle.properties
//! <runner>/src/main/kotlin/geirs/cf/Main.kt          the checker (same for all) and main()
//! <runner>/src/main/kotlin/<package>/Conformance.kt  one `when` arm per (operation, request content), from the client's plan
//! <runner>/scenarios/<label>.json                    the scenario file of the spec
//! gradle run --args="http://127.0.0.1:PORT"          prints `<spec>: N passed, M failed`, then `FAIL <spec>/<scenario>: …` per failure
//! ```
//!
//! Each runner file lives in the package of its client, so the client's
//! types and the codec's snippets (`defaultJson`, `encodeText`) need no
//! qualification, and a client generated with `access = "internal"` works
//! too. The calls are generated from the same plan as the client
//! ([`crate::okhttp::plan`]), so every call is type-checked by the Kotlin
//! compiler. Inputs are decoded from the scenario's JSON into the
//! parameter, body and part types with the codec's `decode_json`; results
//! are re-encoded with `encode_json` and compared semantically.

use std::fmt::Write as _;

use geirs_config::Target;
use geirs_core::Ir;
use geirs_plugin::client::{ErrorValue, StatusTest, StreamKind, value_type};
use geirs_plugin::{EmitCtx, Naming};

use crate::KotlinNaming;
use crate::naming::package_code;
use crate::okhttp::plan::{
    BodyPlan, BodyPlanKind, Holder, MethodPlan, OpPlan, PartPlan, PartValue, Payload, Plan,
    ResponseItem, ResponsePlan, SchemeKind, Shape, pattern, plan,
};
use crate::options::KotlinOptions;

const MAIN: &str = include_str!("conformance_main.kt.txt");

pub fn with_emit_ctx<R>(ir: &Ir, target: &Target, f: impl FnOnce(&EmitCtx) -> R) -> R {
    geirs_plugin::with_emit_ctx(&crate::KOTLIN, ir, target, f)
}

/// One client under test.
#[derive(Debug)]
pub struct Runner {
    /// The Kotlin package of the client (`fx_enums`).
    pub package: String,
    /// Where the generated package is, relative to the runner directory
    /// (`../fx-enums`).
    pub package_path: String,
    /// The label of its scenario file (`fx-enums`: `scenarios/fx-enums.json`).
    pub label: String,
    /// The text of its `Conformance.kt`.
    pub source: String,
}

/// `(path, content)` of the runner project for `runners` (the scenario files
/// are the caller's: `scenarios/<label>.json`). `okhttp` and `coroutines`
/// are the versions to build with.
pub fn project(runners: &[Runner], okhttp: &str, coroutines: &str) -> Vec<(String, String)> {
    let d = KotlinOptions::default();
    let mut files = Vec::new();
    let mut dirs = String::new();
    let mut calls = String::new();
    for r in runners {
        let _ = writeln!(
            dirs,
            "            kotlin.srcDir({:?})",
            format!("{}/src/main/kotlin", r.package_path)
        );
        let _ = writeln!(
            calls,
            "        {}.runConformance(rt)",
            package_code(&r.package)
        );
        files.push((
            format!(
                "src/main/kotlin/{}/Conformance.kt",
                r.package.replace('.', "/")
            ),
            r.source.clone(),
        ));
    }
    files.push((
        "src/main/kotlin/geirs/cf/Main.kt".to_owned(),
        MAIN.replace("//__CALLS__\n", &calls),
    ));
    files.push((
        "gradle.properties".to_owned(),
        "org.gradle.jvmargs=-Xmx4g\nkotlin.compiler.execution.strategy=in-process\n".to_owned(),
    ));
    files.push((
        "settings.gradle.kts".to_owned(),
        "pluginManagement {\n    repositories {\n        gradlePluginPortal()\n        mavenCentral()\n    }\n}\n\ndependencyResolutionManagement {\n    repositories {\n        mavenCentral()\n    }\n}\n\nrootProject.name = \"geirs-conformance\"\n".to_owned(),
    ));
    files.push((
        "build.gradle.kts".to_owned(),
        format!(
            "plugins {{\n    kotlin(\"jvm\") version \"{kotlin}\"\n    kotlin(\"plugin.serialization\") version \"{kotlin}\"\n    application\n}}\n\njava {{\n    sourceCompatibility = JavaVersion.VERSION_17\n    targetCompatibility = JavaVersion.VERSION_17\n}}\n\nkotlin {{\n    explicitApi()\n    compilerOptions {{\n        allWarningsAsErrors.set(true)\n        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)\n    }}\n    sourceSets {{\n        main {{\n{dirs}        }}\n    }}\n}}\n\ndependencies {{\n    implementation(\"org.jetbrains.kotlinx:kotlinx-serialization-json:{serialization}\")\n    implementation(\"com.squareup.okhttp3:okhttp:{okhttp}\")\n    implementation(\"org.jetbrains.kotlinx:kotlinx-coroutines-core:{coroutines}\")\n}}\n\napplication {{\n    mainClass.set(\"geirs.cf.MainKt\")\n}}\n",
            kotlin = d.kotlin,
            serialization = d.serialization,
        ),
    ));
    files
}

fn lit(s: &str) -> String {
    KotlinNaming.string_literal(s)
}

/// The text of the runner file of the client generated with `cx` (in the
/// client's package); `label` names its scenario file.
pub fn harness(cx: &EmitCtx, label: &str) -> String {
    let options: KotlinOptions = cx.options().unwrap_or_default();
    let package = package_code(&crate::project::package_name(cx, &options));
    let plan = plan(cx);
    let mut imports: std::collections::BTreeSet<String> = plan.imports.clone();
    let mut snip = |s: geirs_plugin::Snippet| {
        imports.extend(s.imports);
        s.code.to_string()
    };
    let mut arms = String::new();
    for op in &plan.ops {
        for (i, m) in op.methods.iter().enumerate() {
            arms.push_str(&arm(
                cx,
                &plan,
                op,
                m,
                i == 0,
                &Call::primary(op, m),
                &mut snip,
            ));
        }
        if let Some(v) = &op.stream {
            for (m, name) in op.methods.iter().zip(v.methods.iter().map(|s| &s.name)) {
                let call = Call {
                    name,
                    response: &v.response,
                    prefix: "stream:",
                };
                arms.push_str(&arm(cx, &plan, op, m, false, &call, &mut snip));
            }
        }
    }
    let client = plan.name("Client");
    let credentials = plan.name("Credentials");
    let mut auth = String::new();
    let mut args = Vec::new();
    let mut vars = String::new();
    if plan.has_kind(|k| *k == SchemeKind::Bearer) {
        vars.push_str("    var bearer: String? = null\n");
        args.push("bearerToken = bearer");
    }
    if plan.has_kind(|k| *k == SchemeKind::Basic) {
        let _ = writeln!(vars, "    var basic: {credentials}.BasicAuth? = null");
        args.push("basicAuth = basic");
    }
    if plan.has_kind(|k| matches!(k, SchemeKind::ApiKey { .. })) {
        vars.push_str("    val keys = mutableMapOf<String, String>()\n");
        args.push("apiKeys = keys");
    }
    for s in &plan.schemes {
        let id = lit(&s.id);
        match &s.kind {
            SchemeKind::Bearer => {
                let _ = writeln!(auth, "            {id} -> bearer = value");
            }
            SchemeKind::Basic => {
                let _ = writeln!(
                    auth,
                    "            {id} -> {{\n                val pair = value.split(\":\", limit = 2)\n                basic = {credentials}.BasicAuth(pair[0], pair.getOrElse(1) {{ \"\" }})\n            }}"
                );
            }
            SchemeKind::ApiKey { .. } => {
                let _ = writeln!(auth, "            {id} -> keys[{id}] = value");
            }
            SchemeKind::MutualTls => {}
        }
    }
    let new_client = if args.is_empty() {
        format!(
            "    if (auth.isNotEmpty()) throw geirs.cf.Failure(\"unknown security schemes ${{auth.keys}}\")\n    return {client}(rt.base, httpClient = rt.http)\n"
        )
    } else {
        format!(
            "{vars}    for ((scheme, value) in auth) {{\n        when (scheme) {{\n{auth}            else -> throw geirs.cf.Failure(\"unknown security scheme $scheme\")\n        }}\n    }}\n    return {client}(rt.base, httpClient = rt.http, credentials = {credentials}({}))\n",
            args.join(", ")
        )
    };
    let imports: String = imports.iter().map(|i| format!("import {i}\n")).collect();
    let imports = if imports.is_empty() {
        String::new()
    } else {
        format!("\n{imports}")
    };
    format!(
        "// Conformance runner (generated for tests).\n\n@file:Suppress(\"UNCHECKED_CAST\", \"DEPRECATION\", \"UNUSED_VARIABLE\")\n\npackage {package}\n{imports}\ninternal suspend fun runConformance(rt: geirs.cf.Runner) {{\n    rt.run({label}) {{ sc -> conformanceOutcome(rt, sc) }}\n}}\n\nprivate fun conformanceClient(rt: geirs.cf.Runner, auth: Map<String, String>): {client} {{\n{new_client}}}\n\nprivate suspend fun conformanceOutcome(rt: geirs.cf.Runner, sc: geirs.cf.Scenario): geirs.cf.Outcome = try {{\n    conformanceCall(conformanceClient(rt, sc.input.auth), sc.input, sc.operation)\n}} catch (e: {unexpected}) {{\n    geirs.cf.status(e.statusCode, e.body, null)\n}} catch (e: {decode}) {{\n    geirs.cf.decodeError()\n}}\n\nprivate suspend fun conformanceCall(client: {client}, input: geirs.cf.Input, operation: String): geirs.cf.Outcome {{\n    val options = {options}(headers = input.headers)\n    when ((if (input.stream) \"stream:\" else \"\") + operation + \"|\" + input.contentType) {{\n{arms}        else -> throw geirs.cf.Failure(\"no client method for operation $operation (content type ${{input.contentType}})\")\n    }}\n}}\n",
        label = lit(label),
        options = plan.name("RequestOptions"),
        unexpected = plan.name("UnexpectedStatusException"),
        decode = plan.name("DecodeException"),
    )
}

/// The method an arm calls: its name, its responses, and the prefix of the
/// arm's key (`stream:` for a `<op> stream` method).
struct Call<'a> {
    name: &'a str,
    response: &'a ResponsePlan,
    prefix: &'static str,
}

impl<'a> Call<'a> {
    fn primary(op: &'a OpPlan, m: &'a MethodPlan) -> Self {
        Self {
            name: &m.name,
            response: &op.response,
            prefix: "",
        }
    }
}

fn arm(
    cx: &EmitCtx,
    plan: &Plan,
    op: &OpPlan,
    m: &MethodPlan,
    first: bool,
    call: &Call,
    snip: &mut dyn FnMut(geirs_plugin::Snippet) -> String,
) -> String {
    let codec = cx.codec();
    let id = &op.op.id;
    let prefix = call.prefix;
    let pattern = match (m.content, first) {
        (None, _) => lit(&format!("{prefix}{id}|")),
        (Some(c), true) => format!(
            "{}, {}",
            lit(&format!("{prefix}{id}|")),
            lit(&format!("{prefix}{id}|{}", c.content_type))
        ),
        (Some(c), false) => lit(&format!("{prefix}{id}|{}", c.content_type)),
    };
    let mut s = format!("        {pattern} -> {{\n");
    let mut args = Vec::new();
    for (i, pp) in op.params.iter().enumerate() {
        let var = format!("a{i}");
        let read = if pp.holder == Holder::Value {
            "req"
        } else {
            "opt"
        };
        let ty = match &pp.param.ty {
            geirs_core::TypeRef::Nullable { inner } => inner.as_ref().clone(),
            other => other.clone(),
        };
        let decode = snip(codec.decode_json(cx, &ty, "it"));
        let _ = writeln!(
            s,
            "            val {var} = geirs.cf.{read}(input, {}) {{ {decode} }}",
            lit(&pp.param.wire_name)
        );
        args.push(format!("{} = {var}", pp.name));
    }
    if let Some(b) = &m.body {
        s.push_str(&body(cx, b, snip));
        args.push(format!("{} = b", b.arg));
    }
    args.push("options = options".to_owned());
    let invoke = format!("client.{}({})", call.name, args.join(", "));
    s.push_str("            try {\n");
    s.push_str(&convert(cx, call.response, &invoke, snip));
    let _ = writeln!(
        s,
        "            }} catch (e: {}) {{\n                val p = e.parsed\n                return geirs.cf.status(e.statusCode, e.body, {})\n            }}",
        plan.name("ApiException"),
        parsed(cx, call.response, snip)
    );
    s.push_str("        }\n");
    s
}

fn body(
    cx: &EmitCtx,
    b: &BodyPlan,
    snip: &mut dyn FnMut(geirs_plugin::Snippet) -> String,
) -> String {
    let codec = cx.codec();
    let mut s = String::new();
    match &b.kind {
        BodyPlanKind::Json { ty, .. } => {
            let f = if b.optional {
                "bodyJsonOpt"
            } else {
                "bodyJson"
            };
            let decode = snip(codec.decode_json(cx, ty, "it"));
            let _ = writeln!(s, "            val b = geirs.cf.{f}(input) {{ {decode} }}");
        }
        BodyPlanKind::Text => {
            let f = if b.optional {
                "bodyTextOpt"
            } else {
                "bodyText"
            };
            let _ = writeln!(s, "            val b = geirs.cf.{f}(input)");
        }
        BodyPlanKind::Bytes => {
            let f = if b.optional {
                "bodyBytesOpt"
            } else {
                "bodyBytes"
            };
            let _ = writeln!(s, "            val b = geirs.cf.{f}(input)");
        }
        BodyPlanKind::Form { parts, .. } | BodyPlanKind::Inline { parts, .. } => {
            let decl = b.decl_ty.to_string();
            let ty = decl.trim_end_matches('?');
            s.push_str("            val parts = geirs.cf.bodyParts(input)\n");
            let mut init = format!("{ty}(\n");
            for p in parts.iter() {
                let _ = writeln!(init, "                {} = {},", p.field, part(cx, p, snip));
            }
            init.push_str("            )");
            let value = if b.optional {
                format!("if (parts.isEmpty()) null else {init}")
            } else {
                init
            };
            let _ = writeln!(s, "            val b: {} = {value}", b.decl_ty);
        }
    }
    s
}

/// The expression reading one field of the form from the parts.
fn part(
    cx: &EmitCtx,
    p: &PartPlan,
    snip: &mut dyn FnMut(geirs_plugin::Snippet) -> String,
) -> String {
    let wire = lit(&p.part.wire_name);
    let read = match p.value {
        PartValue::Upload => {
            "{ geirs.cf.uploadPart(it) { bytes, name, type -> FileUpload(bytes, name, type) } }"
                .to_owned()
        }
        PartValue::RawBytes => "{ geirs.cf.partBytes(it) }".to_owned(),
        PartValue::Other => {
            let item = geirs_plugin::client::part_item(p.part);
            let decode = snip(cx.codec().decode_json(cx, item, "s"));
            format!("{{ geirs.cf.decodePart(it) {{ s -> {decode} }} }}")
        }
    };
    match (p.holder, p.array) {
        (Holder::Value, false) => format!("geirs.cf.partOne(parts, {wire}) {read}"),
        (Holder::Value, true) => format!("geirs.cf.partAll(parts, {wire}) {read}"),
        (Holder::Optional, false) => format!("geirs.cf.partMaybe(parts, {wire}) {read}"),
        (Holder::Optional, true) => format!("geirs.cf.partAllMaybe(parts, {wire}) {read}"),
        (Holder::Nullable, false) => format!(
            "geirs.cf.partMaybe(parts, {wire}) {read}?.let {{ Nullable.Value(it) }} ?: Nullable.Absent"
        ),
        (Holder::Nullable, true) => format!(
            "geirs.cf.partAllMaybe(parts, {wire}) {read}?.let {{ Nullable.Value(it) }} ?: Nullable.Absent"
        ),
    }
}

fn encode(
    cx: &EmitCtx,
    item: &ResponseItem,
    value: &str,
    snip: &mut dyn FnMut(geirs_plugin::Snippet) -> String,
) -> String {
    match &item.payload {
        Payload::None => "geirs.cf.okNone()".to_owned(),
        Payload::Json { ty, nullable } => format!(
            "geirs.cf.okJson({})",
            snip(
                cx.codec()
                    .encode_json(cx, &value_type(ty, *nullable), value)
            )
        ),
        Payload::Text => format!("geirs.cf.okText({value})"),
        Payload::Bytes | Payload::Stream(_) => format!("geirs.cf.okBytes({value})"),
    }
}

/// The JSON text of `value` of type `ty`.
fn encode_item(
    cx: &EmitCtx,
    ty: &geirs_core::TypeRef,
    value: &str,
    snip: &mut dyn FnMut(geirs_plugin::Snippet) -> String,
) -> String {
    snip(cx.codec().encode_json(cx, ty, value))
}

fn convert(
    cx: &EmitCtx,
    r: &ResponsePlan,
    call: &str,
    snip: &mut dyn FnMut(geirs_plugin::Snippet) -> String,
) -> String {
    match &r.shape {
        Shape::Nothing => {
            format!("                {call}\n                return geirs.cf.okNone()\n")
        }
        Shape::Stream { .. } => {
            let stream = match r.success.first().map(|i| &i.payload) {
                Some(Payload::Stream(s)) => Some(s),
                _ => None,
            };
            let collect = match stream {
                Some(s) if s.kind == StreamKind::Lines => {
                    let json = s.item_type().map_or_else(
                        || "\"null\"".to_owned(),
                        |t| encode_item(cx, &t, "it", snip),
                    );
                    format!("geirs.cf.okLines(r, r.status, r.headers) {{ {json} }}")
                }
                Some(s) => {
                    let data = match s.item_type() {
                        Some(t) => {
                            format!("geirs.cf.json({})", encode_item(cx, &t, "ev.data", snip))
                        }
                        None => "geirs.cf.text(ev.data)".to_owned(),
                    };
                    format!(
                        "geirs.cf.okEvents(r, r.status, r.headers, {{ r.lastEventId to r.retry }}) {{ ev -> geirs.cf.Ev(ev.event, {data}, ev.id, ev.retry) }}"
                    )
                }
                None => "geirs.cf.okNone()".to_owned(),
            };
            format!("                val r = {call}\n                return {collect}\n")
        }
        Shape::Value(_) => {
            let item = &r.success[0];
            format!(
                "                val r = {call}\n                return {}\n",
                encode(cx, item, "r", snip)
            )
        }
        Shape::Struct { body, .. } => {
            let body = body.as_deref().unwrap_or_default();
            let mut s = format!(
                "                val r = {call}\n                return when (val v = r.body) {{\n"
            );
            for item in &r.success {
                let ret = encode(cx, item, "v.value", snip);
                let ret = if matches!(item.payload, Payload::None) {
                    "geirs.cf.okNone()".to_owned()
                } else {
                    ret
                };
                let _ = writeln!(s, "                    is {body}.{} -> {ret}", item.case);
            }
            s.push_str("                }\n");
            s
        }
    }
}

/// The expression turning `p` (an `ApiException`'s `parsed`, non-null)
/// into a `geirs.cf.Value?`, by the status of `e`.
fn parsed(
    cx: &EmitCtx,
    response: &ResponsePlan,
    snip: &mut dyn FnMut(geirs_plugin::Snippet) -> String,
) -> String {
    let mut s = "when {\n                    p == null -> null\n".to_owned();
    for (item, success) in response.ordered() {
        if success {
            continue;
        }
        let cond = match StatusTest::of(item.status) {
            StatusTest::Exact(code) => format!("e.statusCode == {code}"),
            test => format!("e.statusCode {}", pattern(test)),
        };
        let value = match item.payload.error_value() {
            ErrorValue::Json(ty) => format!(
                "geirs.cf.json({})",
                snip(
                    cx.codec()
                        .encode_json(cx, &ty, &format!("(p as {})", item.value_ty))
                )
            ),
            ErrorValue::Text => "geirs.cf.text(p as String)".to_owned(),
            ErrorValue::Absent => {
                "throw geirs.cf.Failure(\"a parsed body for a status without one\")".to_owned()
            }
        };
        let _ = writeln!(s, "                    {cond} -> {value}");
    }
    s.push_str("                    else -> throw geirs.cf.Failure(\"a parsed body for an undocumented status\")\n                }");
    s
}
