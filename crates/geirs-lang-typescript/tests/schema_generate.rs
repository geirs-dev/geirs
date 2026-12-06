//! The `zod` and `valibot` model backends: schema snapshots (every usable
//! fixture, both dialects, `validation = "on"`), the models are exactly the
//! `plain` ones, where the schema library is imported, the package
//! manifest, request-body validation in the `fetch` client, diagnostics.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use geirs_config::Target;
use geirs_core::Ir;
use geirs_plugin::{Generated, generate};
use geirs_testkit::generate::{
    Streaming, package_name, snapshot_settings, target, usable_fixtures_with,
};
use geirs_testkit::normalize_fixture_by_name;

const DIALECTS: &[(&str, &str)] = &[("zod", "z"), ("valibot", "v")];

fn run(ir: &Ir, t: &Target) -> Generated {
    generate(ir, t, &geirs_registry::registry()).unwrap_or_else(|e| panic!("{e:#?}"))
}

fn ts(models: &str, transport: &str, options: &str) -> Target {
    target(
        "typescript",
        models,
        transport,
        &format!("package = \"gen\"\n{options}"),
    )
}

fn file<'a>(g: &'a Generated, path: &str) -> &'a str {
    g.output
        .get(path)
        .unwrap_or_else(|| panic!("no {path} in {:?}", g.output.paths().collect::<Vec<_>>()))
}

fn transport_of(ir: &Ir) -> &'static str {
    if ir.operations.is_empty() {
        "none"
    } else {
        "fetch"
    }
}

/// The schema modules (and the operations that check bodies) of every
/// fixture, per dialect, with `validation = "on"` (constraints included);
/// the models and the rest are the `plain` snapshots'. One more snapshot
/// per dialect holds the runtime and `constraints` with validation off.
#[test]
fn schema_snapshots() {
    snapshot_settings().bind(|| {
        for (models, _) in DIALECTS {
            for (f, ir) in usable_fixtures_with(Streaming::Include) {
                let package = format!("package = {:?}\nvalidation = \"on\"", package_name(&f));
                let g = run(
                    &ir,
                    &target("typescript", models, transport_of(&ir), &package),
                );
                let mut s = String::new();
                for (path, content) in g.output.files() {
                    let validates =
                        path.starts_with("src/operations/") && content.contains("validateBody(");
                    if path.starts_with("src/schemas/") || validates {
                        s.push_str(&format!("=== {path} ===\n{content}"));
                    }
                }
                let name = geirs_testkit::snapshot_name(&f);
                insta::assert_snapshot!(format!("{name}-{models}"), s);
            }
            // The prefixed layout (hey-api's names), for two fixtures.
            for name in ["enums", "tagged-union-nested-allof"] {
                let ir = normalize_fixture_by_name(name).unwrap();
                let g = run(&ir, &ts(models, "none", "schema_names = \"prefixed\""));
                let mut s = String::new();
                for (path, content) in g.output.files() {
                    if path.starts_with("src/schemas/") || path == "src/index.ts" {
                        s.push_str(&format!("=== {path} ===\n{content}"));
                    }
                }
                insta::assert_snapshot!(format!("{name}-{models}-prefixed"), s);
            }
            let ir = normalize_fixture_by_name("constraints").unwrap();
            let g = run(&ir, &ts(models, "none", ""));
            let mut s = String::new();
            for (path, content) in g.output.files() {
                if path.starts_with("src/schemas/")
                    || path.starts_with("src/runtime/validation")
                    || path == format!("src/runtime/{models}.ts")
                    || path == "package.json"
                    || path == "src/index.ts"
                {
                    s.push_str(&format!("=== {path} ===\n{content}"));
                }
            }
            insta::assert_snapshot!(format!("schema-runtime-{models}"), s);
        }
    });
}

#[test]
fn the_models_are_the_plain_models() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        let plain = run(&ir, &ts("plain", transport_of(&ir), ""));
        for (models, _) in DIALECTS {
            for options in ["", "validation = \"on\"\ndatetime = \"date\""] {
                let g = run(&ir, &ts(models, transport_of(&ir), options));
                let p = if options.is_empty() {
                    plain.clone()
                } else {
                    run(&ir, &ts("plain", transport_of(&ir), "datetime = \"date\""))
                };
                for (path, content) in p.output.files() {
                    if path.starts_with("src/models/") || path.starts_with("src/runtime/codec") {
                        assert_eq!(
                            g.output.get(path),
                            Some(content),
                            "{}: {path} differs from the plain models ({models})",
                            f.name
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn byte_identical_on_a_second_run() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        for (models, _) in DIALECTS {
            let t = ts(models, transport_of(&ir), "validation = \"on\"");
            assert!(
                run(&ir, &t).output == run(&ir, &t).output,
                "{} ({models}) is not deterministic",
                f.name
            );
        }
    }
}

/// Only the schema modules and the dialect's runtime import the library;
/// with validation off no operation imports a schema, so a bundle holds
/// the library only when the application uses a schema. With unified names
/// the root re-exports the schemas (it imports no library itself).
#[test]
fn the_library_is_imported_by_schemas_only() {
    let ir = normalize_fixture_by_name("acme").unwrap();
    for (models, ns) in DIALECTS {
        for names in ["unified", "prefixed"] {
            for validation in ["off", "on"] {
                let g = run(
                    &ir,
                    &ts(
                        models,
                        "fetch",
                        &format!("validation = \"{validation}\"\nschema_names = \"{names}\""),
                    ),
                );
                let import = format!("import * as {ns} from \"{models}\";");
                for (path, content) in g.output.files() {
                    let schema_side = path.starts_with("src/schemas/")
                        || path == format!("src/runtime/{models}.ts");
                    if !schema_side {
                        assert!(!content.contains(&import), "{path} imports {models}");
                    }
                    if path.starts_with("src/operations/") || path == "src/client.ts" {
                        assert_eq!(
                            content.contains("../schemas/"),
                            validation == "on" && content.contains("validateBody("),
                            "{path} ({models}, {names}, validation {validation})"
                        );
                        if validation == "off" {
                            assert!(!content.contains("validateBody"), "{path}");
                        }
                    }
                }
                assert!(!file(&g, "src/models/index.ts").contains("schemas"));
                let root = file(&g, "src/index.ts");
                assert_eq!(
                    root.contains("export * from \"./schemas/index.js\";"),
                    names == "unified",
                    "{root}"
                );
                assert_eq!(
                    root.contains("export * from \"./models/index.js\";"),
                    names == "prefixed",
                    "{root}"
                );
            }
        }
    }
}

#[test]
fn the_package_depends_on_the_library_and_exports_the_schemas() {
    let ir = normalize_fixture_by_name("client-shapes").unwrap();
    for (models, _) in DIALECTS {
        let g = run(&ir, &ts(models, "fetch", ""));
        let pkg: serde_json::Value = serde_json::from_str(file(&g, "package.json")).unwrap();
        let version = match *models {
            "zod" => geirs_lang_typescript::schema::Dialect::Zod.version(),
            _ => geirs_lang_typescript::schema::Dialect::Valibot.version(),
        };
        assert_eq!(
            pkg["dependencies"],
            serde_json::json!({ *models: format!("^{version}") })
        );
        assert_eq!(
            pkg["exports"]["./schemas"]["default"],
            "./dist/schemas/index.js"
        );
        assert_eq!(
            pkg["exports"]["./schemas/*"]["types"],
            "./dist/schemas/*.d.ts"
        );
        let index = file(&g, "src/index.ts");
        assert!(index.contains("export { ValidationError } from \"./runtime/validation.js\";"));
        assert!(!file(&g, "src/runtime/validation.ts").contains("import "));
        // Unified names: no second entry with the bare types.
        assert!(
            pkg["exports"].get("./models").is_none(),
            "{}",
            pkg["exports"]
        );
        assert!(pkg["exports"].get("./models/*").is_none());
        let prefixed = run(&ir, &ts(models, "fetch", "schema_names = \"prefixed\""));
        let pkg: serde_json::Value = serde_json::from_str(file(&prefixed, "package.json")).unwrap();
        assert_eq!(
            pkg["exports"]["./models"]["default"],
            "./dist/models/index.js"
        );
        assert_eq!(
            pkg["exports"]["./schemas"]["default"],
            "./dist/schemas/index.js"
        );
    }
    // The plain models have neither.
    let g = run(&ir, &ts("plain", "fetch", ""));
    let pkg: serde_json::Value = serde_json::from_str(file(&g, "package.json")).unwrap();
    assert!(pkg.get("dependencies").is_none());
    assert!(pkg["exports"].get("./schemas").is_none());
}

#[test]
fn one_schema_per_model_with_matching_modules() {
    for (f, ir) in usable_fixtures_with(Streaming::Include) {
        for ((models, _), names) in DIALECTS.iter().zip(["unified", "prefixed"]) {
            let options = format!("schema_names = \"{names}\"");
            let g = run(&ir, &ts(models, transport_of(&ir), &options));
            let model_modules: Vec<&str> = g
                .output
                .paths()
                .filter_map(|p| p.strip_prefix("src/models/"))
                .collect();
            let schema_modules: Vec<&str> = g
                .output
                .paths()
                .filter_map(|p| p.strip_prefix("src/schemas/"))
                .collect();
            assert_eq!(model_modules, schema_modules, "{} ({models})", f.name);
            let schemas: usize = g
                .output
                .files()
                .filter(|(p, _)| p.starts_with("src/schemas/"))
                .map(|(_, c)| c.matches("export const ").count())
                .sum();
            assert_eq!(
                schemas,
                ir.types.len(),
                "{} ({models}): one schema per type",
                f.name
            );
        }
    }
}

#[test]
fn validation_on_checks_request_bodies_before_sending() {
    let ir = normalize_fixture_by_name("multipart").unwrap();
    for (models, ns) in DIALECTS {
        let off = run(&ir, &ts(models, "fetch", "validation = \"off\""));
        assert!(
            off.diagnostics
                .iter()
                .all(|d| d.code != "W-VALIDATION-UNSUPPORTED")
        );
        let on = run(&ir, &ts(models, "fetch", ""));
        assert!(
            on.diagnostics
                .iter()
                .all(|d| d.code != "W-VALIDATION-UNSUPPORTED"),
            "{:?}",
            on.diagnostics
        );
        let upload = file(&on, "src/operations/upload.ts");
        let check = upload.find("validateBody(UploadForm, args.body);").unwrap();
        // One import gives the type and the schema.
        assert!(upload.contains("import { UploadForm } from \"../schemas/uploadForm.js\";"));
        assert!(!upload.contains("type UploadForm"), "{upload}");
        let prefixed = run(
            &ir,
            &ts(
                models,
                "fetch",
                "validation = \"on\"\nschema_names = \"prefixed\"",
            ),
        );
        assert!(
            file(&prefixed, "src/operations/upload.ts")
                .contains(&format!("validateBody({ns}UploadForm, args.body);"))
        );
        let send = upload.find("new FormData()").unwrap();
        assert!(
            check < send,
            "the body is checked before it is built:\n{upload}"
        );
        assert!(upload.contains("@throws {ValidationError}"));
        assert!(!file(&off, "src/operations/upload.ts").contains("ValidationError"));
    }
    // JSON bodies, optional ones inside their `if`.
    let ir = normalize_fixture_by_name("client-shapes").unwrap();
    for (models, _) in DIALECTS {
        let g = run(&ir, &ts(models, "fetch", "validation = \"on\""));
        let n = g
            .output
            .files()
            .filter(|(p, c)| p.starts_with("src/operations/") && c.contains("validateBody("))
            .count();
        assert!(n > 0, "{models}: no operation checks its body");
    }
    // The plain models stay quiet by default and warn when asked to validate.
    let g = run(&ir, &ts("plain", "fetch", ""));
    assert!(
        g.diagnostics
            .iter()
            .all(|d| d.code != "W-VALIDATION-UNSUPPORTED")
    );
    let g = run(&ir, &ts("plain", "fetch", "validation = \"on\""));
    assert!(
        g.diagnostics
            .iter()
            .any(|d| d.code == "W-VALIDATION-UNSUPPORTED")
    );
}

#[test]
fn constraints_are_in_the_schemas_only_with_validation_on() {
    let ir = normalize_fixture_by_name("constraints").unwrap();
    for (models, _) in DIALECTS {
        let off = run(&ir, &ts(models, "none", "validation = \"off\""));
        let on = run(&ir, &ts(models, "none", ""));
        let page = |g: &Generated| file(g, "src/schemas/page.ts").to_owned();
        for c in [
            "minLength(1)",
            "maxLength(100)",
            "uniqueItems()",
            "multipleOf(0.5)",
        ] {
            assert!(
                page(&on).contains(c),
                "{models}: {c} missing:\n{}",
                page(&on)
            );
            assert!(!page(&off).contains(c), "{models}: {c} with validation off");
        }
    }
}

#[test]
fn recursive_types_are_annotated_and_lazy() {
    let ir = normalize_fixture_by_name("recursion").unwrap();
    let g = run(&ir, &ts("zod", "none", ""));
    let node = file(&g, "src/schemas/node.ts");
    assert!(
        node.contains("export const Node: z.ZodType<m.Node> = z.object({"),
        "{node}"
    );
    assert!(node.contains("z.lazy(() => Node)"), "{node}");
    let expr = file(&g, "src/schemas/expr.ts");
    // Not on a cycle: `satisfies`, so `ExprLit.shape` keeps its type.
    assert!(
        expr.contains("}) satisfies z.ZodType<m.ExprLit>;"),
        "{expr}"
    );
    let g = run(&ir, &ts("valibot", "none", "schema_names = \"prefixed\""));
    let node = file(&g, "src/schemas/node.ts");
    assert!(
        node.contains("export const vNode: v.GenericSchema<Node> = v.object({"),
        "{node}"
    );
    assert!(node.contains("v.lazy(() => vNode)"), "{node}");
}

/// Unified names: a schema module exports each type under its own name,
/// its schema under the same name (enum members on it) and its codecs.
#[test]
fn unified_names_put_type_schema_and_codecs_under_one_import() {
    let ir = normalize_fixture_by_name("enums").unwrap();
    for (models, ns) in DIALECTS {
        let g = run(&ir, &ts(models, "none", ""));
        let closed = file(&g, "src/schemas/closed.ts");
        assert!(
            closed.contains("import type * as m from \"../models/closed.js\";"),
            "{closed}"
        );
        assert!(
            closed.contains("export { decodeClosed, encodeClosed } from \"../models/closed.js\";"),
            "{closed}"
        );
        assert!(
            closed.contains("export type Closed = m.Closed;"),
            "{closed}"
        );
        assert!(
            closed.contains("export const Closed = Object.assign("),
            "{closed}"
        );
        assert!(
            closed.contains(&format!(
                " as const) satisfies {}",
                match *ns {
                    "z" => "z.ZodType<m.Closed>;",
                    _ => "v.GenericSchema<m.Closed>;",
                }
            )),
            "{closed}"
        );
        // Open enums re-export `isKnownX` too.
        let awkward = file(&g, "src/schemas/awkward.ts");
        assert!(awkward.contains("isKnownAwkward"), "{awkward}");
        // Prefixed: the models keep the names.
        let p = run(&ir, &ts(models, "none", "schema_names = \"prefixed\""));
        let closed = file(&p, "src/schemas/closed.ts");
        assert!(
            closed.contains(&format!("export const {ns}Closed = {ns}.")),
            "{closed}"
        );
        assert!(closed.contains("import type { Closed } from \"../models/closed.js\";"));
        assert!(!closed.contains("Object.assign") && !closed.contains("export {"));
    }
}

#[test]
fn schema_names_is_an_option_of_the_schema_backends_only() {
    let ir = normalize_fixture_by_name("enums").unwrap();
    let reg = geirs_registry::registry();
    for (models, bad) in [
        ("zod", "schema_names = \"short\""),
        ("plain", "schema_names = \"prefixed\""),
    ] {
        let t = ts(models, "none", bad);
        match generate(&ir, &t, &reg) {
            Err(geirs_plugin::GenerateError::Options(e)) => {
                assert!(e.join("\n").contains("schema_names"), "{e:?}");
            }
            other => panic!("{models}: expected an options error, got {other:?}"),
        }
    }
}

#[test]
fn deprecated_types_mark_their_schemas() {
    let ir = normalize_fixture_by_name("deprecated").unwrap();
    for (models, _) in DIALECTS {
        let g = run(&ir, &ts(models, "fetch", ""));
        let any = g.output.files().any(|(p, c)| {
            p.starts_with("src/schemas/")
                && c.starts_with("// Generated")
                && c.contains("@deprecated The API description marks this as deprecated.")
                && c.contains("eslint-disable @typescript-eslint/no-deprecated")
        });
        assert!(any, "{models}: no deprecated schema");
    }
}

#[test]
fn the_registry_lists_the_backends() {
    let ts = geirs_registry::languages()
        .into_iter()
        .find(|l| l.id() == "typescript")
        .unwrap();
    let ids: Vec<&str> = ts.model_backends().iter().map(|m| m.id()).collect();
    assert_eq!(ids, ["plain", "zod", "valibot"]);
}
