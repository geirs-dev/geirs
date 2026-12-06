//! End-to-end tests of the `geirs` binary.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::path::Path;
use std::process::{Command, Output};

use geirs_testkit::{acme_spec, fixtures_dir, snapshot_body, workspace_root};

fn geirs(args: &[&str]) -> Output {
    geirs_in(&workspace_root(), args)
}

fn geirs_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_geirs"))
        .args(args)
        .current_dir(dir)
        .env_remove("CLICOLOR_FORCE")
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn spec(rel: &str) -> String {
    fixtures_dir().join(rel).to_string_lossy().into_owned()
}

#[test]
fn ir_schema_validates_every_snapshot() {
    let out = geirs(&["ir", "schema"]);
    assert!(out.status.success());
    let schema: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let dir = workspace_root().join("crates/geirs-normalize/tests/snapshots");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("snap") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(snapshot_body(&text)).unwrap();
        let ir = &snapshot["ir"];
        if ir.is_null() {
            continue;
        }
        let errors: Vec<String> = validator.iter_errors(ir).map(|e| e.to_string()).collect();
        assert!(errors.is_empty(), "{}: {errors:#?}", path.display());
        checked += 1;
    }
    assert!(checked >= 27, "only {checked} IR snapshots checked");
}

#[test]
fn lint_acme_is_clean() {
    let out = geirs(&["lint", &acme_spec().to_string_lossy()]);
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(stdout(&out).contains("0 errors, 0 warnings,"));
    // Clean also with warnings denied (the pinned spec has none).
    let denied = geirs(&["lint", &acme_spec().to_string_lossy(), "--deny-warnings"]);
    assert!(denied.status.success(), "{}", stdout(&denied));
}

#[test]
fn lint_fails_on_errors_and_on_warnings_when_denied() {
    let out = geirs(&["lint", &spec("errors/ref-outside-spec/openapi.yaml")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).contains("E-REF-OUTSIDE-SPEC"));

    let warn = spec("untagged-union/openapi.yaml");
    assert!(geirs(&["lint", &warn]).status.success());
    assert_eq!(
        geirs(&["lint", &warn, "--deny-warnings"]).status.code(),
        Some(1)
    );
}

#[test]
fn lint_json_format() {
    let out = geirs(&[
        "lint",
        &spec("errors/schema-false/openapi.yaml"),
        "--format",
        "json",
    ]);
    let diags: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(diags[0]["code"], "E-SCHEMA-FALSE");
    assert_eq!(diags[0]["location"], "#/components/schemas/Never");
}

#[test]
fn dump_is_deterministic_and_respects_config() {
    let acme = acme_spec().to_string_lossy().into_owned();
    let a = geirs(&["ir", "dump", &acme, "--pretty"]);
    let b = geirs(&["ir", "dump", &acme, "--pretty"]);
    assert!(a.status.success());
    assert_eq!(a.stdout, b.stdout);
    let ir: serde_json::Value = serde_json::from_slice(&a.stdout).unwrap();
    assert_eq!(ir["ir_version"], 6);

    let compact = geirs(&["ir", "dump", &acme, "--compact"]);
    assert_eq!(stdout(&compact).lines().count(), 1);

    let cfg = fixtures_dir().join("filters/geirs.toml");
    let out = geirs(&[
        "ir",
        "dump",
        &spec("filters/openapi.yaml"),
        "--config",
        &cfg.to_string_lossy(),
    ]);
    let ir: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ir["operations"].as_array().unwrap().len(), 1);
}

#[test]
fn dump_refuses_specs_with_errors() {
    let out = geirs(&["ir", "dump", &spec("errors/ref-cycle/openapi.yaml")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn missing_file_is_an_io_error() {
    let out = geirs(&["lint", "does/not/exist.yaml"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).contains("E-IO"));
}

#[test]
fn config_schema_and_input_from_config() {
    let out = geirs(&["config", "schema"]);
    let schema: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert!(schema["properties"]["targets"].is_object());

    let dir = std::env::temp_dir().join(format!("geirs-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = dir.join("geirs.toml");
    let input = Path::new(&spec("enums/openapi.yaml")).to_path_buf();
    std::fs::write(&cfg, format!("input = {:?}\n", input.to_string_lossy())).unwrap();
    let out = geirs(&["lint", "--config", &cfg.to_string_lossy()]);
    assert!(out.status.success(), "{}", stdout(&out));
    let bad = dir.join("bad.toml");
    std::fs::write(&bad, "unknown_key = 1\n").unwrap();
    let out = geirs(&["lint", "--config", &bad.to_string_lossy()]);
    assert_eq!(out.status.code(), Some(1));
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---------------------------------------------------------------------------
// Stage 02: generate, plugins, templates eject
// ---------------------------------------------------------------------------

fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                out.push((rel, std::fs::read(&p).unwrap()));
            }
        }
    }
    walk(dir, dir, &mut out);
    out
}

fn write_config(dir: &Path, spec: &str, extra: &str) -> String {
    let config = dir.join("geirs.toml");
    std::fs::write(
        &config,
        format!(
            "input = {spec:?}\n{extra}\n[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\ntransport = \"none\"\nout = \"client\"\n[targets.options]\ncrate = \"pets\"\n"
        ),
    )
    .unwrap();
    config.to_string_lossy().into_owned()
}

#[test]
fn generate_is_byte_identical_and_cleans_up_only_its_own_files() {
    let dir = geirs_testkit::generate::scratch_dir("cli-generate");
    let config = write_config(&dir, &spec("standalone-schemas/openapi.yaml"), "");
    let out = geirs(&["generate", "--config", &config]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let client = dir.join("client");
    assert!(client.join(".geirs-manifest.json").is_file());
    let first = tree(&client);
    let rendered =
        String::from_utf8_lossy(&first.iter().find(|(p, _)| p == "Cargo.toml").unwrap().1)
            .into_owned();
    assert!(rendered.starts_with("# Generated by geirs "), "{rendered}");
    assert!(rendered.contains("name = \"pets\""));

    // Second run: nothing written, same bytes.
    let out = geirs(&["generate", "--config", &config]);
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(err.contains("Unchanged"), "{err}");
    assert_eq!(tree(&client), first);

    // A user file next to generated ones survives; a generated file that is
    // no longer produced is deleted.
    std::fs::write(client.join("src/user.rs"), "// mine\n").unwrap();
    std::fs::write(client.join("NOTES.md"), "mine\n").unwrap();
    let runtime = client.join("src/model_runtime.rs");
    assert!(runtime.is_file());
    let mut manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(client.join(".geirs-manifest.json")).unwrap(),
    )
    .unwrap();
    // Pretend an older version generated `src/old.rs`.
    std::fs::write(client.join("src/old.rs"), "// old\n").unwrap();
    manifest["files"]
        .as_array_mut()
        .unwrap()
        .push("src/old.rs".into());
    std::fs::write(client.join(".geirs-manifest.json"), manifest.to_string()).unwrap();
    let out = geirs(&["generate", "--config", &config]);
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(err.contains("1 deleted"), "{err}");
    assert!(!client.join("src/old.rs").exists());
    assert!(client.join("src/user.rs").exists());
    assert!(client.join("NOTES.md").exists());
}

#[test]
fn generate_selects_one_target_and_reports_option_errors() {
    let dir = geirs_testkit::generate::scratch_dir("cli-generate-target");
    let config = dir.join("geirs.toml");
    std::fs::write(
        &config,
        format!(
            "input = {:?}\n[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\ntransport = \"none\"\nout = \"a\"\n[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\ntransport = \"none\"\nout = \"b\"\n[targets.options]\ndatetime = \"sundial\"\n",
            spec("enums/openapi.yaml")
        ),
    )
    .unwrap();
    let c = config.to_string_lossy().into_owned();
    let out = geirs(&["generate", "-c", &c, "--target", "a"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.join("a/Cargo.toml").is_file());
    assert!(!dir.join("b").exists());
    let out = geirs(&["generate", "-c", &c, "--target", "1"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        err.contains("invalid [targets.options]") && err.contains("/datetime"),
        "{err}"
    );
    let out = geirs(&["generate", "-c", &c, "--target", "zzz"]);
    assert!(!out.status.success());
}

#[test]
fn generate_checks_extension_tables_before_normalizing() {
    let dir = geirs_testkit::generate::scratch_dir("cli-extension-options");
    let config = dir.join("geirs.toml");
    let write = |framework: &str| {
        std::fs::write(
            &config,
            format!(
                "input = {:?}\n[[targets]]\nlanguage = \"typescript\"\nmodels = \"zod\"\ntransport = \"fetch\"\nout = \"ts\"\n[targets.options]\npackage = \"pets\"\n[targets.extensions.tanstack-query]\nframework = {framework:?}\n",
                spec("query-helpers/openapi.yaml")
            ),
        )
        .unwrap();
        config.to_string_lossy().into_owned()
    };
    let out = geirs(&["generate", "-c", &write("vue")]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(dir.join("ts/src/tanstack-query/listPets.ts").is_file());

    let out = geirs(&["generate", "-c", &write("svelte")]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("extensions.tanstack-query.framework"), "{err}");
    assert!(err.contains("lists the extensions"), "{err}");
}

// ---------------------------------------------------------------------------
// Stage 10: check
// ---------------------------------------------------------------------------

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn check_passes_when_up_to_date_and_never_writes() {
    let dir = geirs_testkit::generate::scratch_dir("cli-check-fresh");
    let config = write_config(&dir, &spec("standalone-schemas/openapi.yaml"), "");
    let client = dir.join("client");

    // Nothing generated yet: stale, and check creates nothing.
    let out = geirs(&["check", "-c", &config]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("missing"), "{}", stderr(&out));
    assert!(!client.exists(), "check wrote the output directory");

    assert!(geirs(&["generate", "-c", &config]).status.success());
    // A user file next to generated ones is not drift.
    std::fs::write(client.join("NOTES.md"), "mine\n").unwrap();
    let before = tree(&client);
    let out = geirs(&["check", "-c", &config]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("up to date"), "{}", stderr(&out));
    let out = geirs(&["check", "-c", &config, "--target", "client"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(tree(&client), before);
}

#[test]
fn check_fails_on_edited_and_no_longer_generated_files() {
    let dir = geirs_testkit::generate::scratch_dir("cli-check-stale");
    let config = write_config(&dir, &spec("standalone-schemas/openapi.yaml"), "");
    let client = dir.join("client");
    assert!(geirs(&["generate", "-c", &config]).status.success());

    // A hand edit on line 1 of a generated file.
    let cargo = client.join("Cargo.toml");
    let text = std::fs::read_to_string(&cargo).unwrap();
    std::fs::write(&cargo, format!("# edited\n{text}")).unwrap();
    // A file an older version generated (in the manifest, still on disk).
    std::fs::write(client.join("src/old.rs"), "// old\n").unwrap();
    let manifest_path = client.join(".geirs-manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["files"]
        .as_array_mut()
        .unwrap()
        .push("src/old.rs".into());
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();
    let before = tree(&client);

    let out = geirs(&["check", "-c", &config]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("Cargo.toml: changed (line 1)"), "{err}");
    assert!(err.contains("src/old.rs: no longer generated"), "{err}");
    assert!(err.contains("manifest out of date"), "{err}");
    assert!(err.contains("1 target is stale"), "{err}");
    assert_eq!(tree(&client), before, "check changed the output directory");

    assert!(geirs(&["generate", "-c", &config]).status.success());
    assert!(geirs(&["check", "-c", &config]).status.success());
}

#[test]
fn check_fails_when_generated_files_are_deleted() {
    let dir = geirs_testkit::generate::scratch_dir("cli-check-deleted");
    let config = write_config(&dir, &spec("standalone-schemas/openapi.yaml"), "");
    let client = dir.join("client");
    assert!(geirs(&["generate", "-c", &config]).status.success());
    std::fs::remove_file(client.join("src/model_runtime.rs")).unwrap();

    let out = geirs(&["check", "-c", &config]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("src/model_runtime.rs: missing"), "{err}");
    assert!(err.contains("0 changed, 1 missing"), "{err}");
    assert!(!client.join("src/model_runtime.rs").exists());

    // The manifest itself deleted: every file is fine, the manifest is not.
    assert!(geirs(&["generate", "-c", &config]).status.success());
    std::fs::remove_file(client.join(".geirs-manifest.json")).unwrap();
    let out = geirs(&["check", "-c", &config]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("manifest out of date"), "{err}");
}

#[test]
fn check_reports_spec_and_target_errors() {
    let dir = geirs_testkit::generate::scratch_dir("cli-check-errors");
    let config = write_config(&dir, &spec("errors/ref-outside-spec/openapi.yaml"), "");
    let out = geirs(&["check", "-c", &config]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("E-REF-OUTSIDE-SPEC"),
        "{}",
        stderr(&out)
    );
    let config = write_config(&dir, &spec("enums/openapi.yaml"), "");
    let out = geirs(&["check", "-c", &config, "--target", "nope"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("no target `nope`"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn plugins_lists_the_rust_language() {
    let out = geirs(&["plugins"]);
    assert!(out.status.success());
    let text = stdout(&out);
    assert!(
        text.contains("rust") && text.contains("serde") && text.contains("none"),
        "{text}"
    );
    let out = geirs(&["plugins", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let rust = json["languages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == "rust")
        .unwrap();
    assert_eq!(rust["id"], "rust");
    assert_eq!(rust["models"][0]["id"], "serde");
    assert!(rust["options_schema"]["properties"]["datetime"].is_object());
    assert!(rust["models"][0]["supports"].as_array().unwrap().len() > 20);
}

#[test]
fn templates_eject_copies_the_defaults() {
    let dir = geirs_testkit::generate::scratch_dir("cli-eject");
    let target = dir.join("tpl");
    let t = target.to_string_lossy().into_owned();
    let out = geirs(&["templates", "eject", "rust", &t, "--models", "serde"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let alias = std::fs::read_to_string(target.join("serde/alias.rs.jinja")).unwrap();
    assert!(alias.starts_with("{# geirs:template serde/alias.rs.jinja v"));
    assert!(target.join("rust/Cargo.toml.jinja").is_file());
    // No overwrite without --force.
    assert!(!geirs(&["templates", "eject", "rust", &t]).status.success());
    assert!(
        geirs(&["templates", "eject", "rust", &t, "--force"])
            .status
            .success()
    );
    assert!(
        !geirs(&[
            "templates",
            "eject",
            "rust",
            &t,
            "--models",
            "nope",
            "--force"
        ])
        .status
        .success()
    );
    // The ejected set used as overrides produces the same output, with no warning.
    let config = write_config(&dir, &spec("enums/openapi.yaml"), "");
    let text = std::fs::read_to_string(&config).unwrap().replace(
        "out = \"client\"\n",
        &format!("out = \"client\"\ntemplates = {t:?}\n"),
    );
    std::fs::write(&config, text).unwrap();
    let out = geirs(&["generate", "-c", &config, "--deny-warnings"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn templates_eject_filters_extensions() {
    let dir = geirs_testkit::generate::scratch_dir("cli-eject-extensions");
    let eject = |name: &str, extra: &[&str]| {
        let t = dir.join(name).to_string_lossy().into_owned();
        let mut args = vec!["templates", "eject", "typescript", &t];
        args.extend_from_slice(extra);
        let out = geirs(&args);
        (out, dir.join(name))
    };
    let (out, all) = eject("all", &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(all.join("tanstack-query").is_dir() && all.join("pinia-colada").is_dir());

    let (out, models) = eject("models", &["--models", "zod"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(!models.join("tanstack-query").exists() && !models.join("pinia-colada").exists());

    let (out, one) = eject("one", &["--models", "zod", "--extension", "pinia-colada"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(one.join("pinia-colada").is_dir() && !one.join("tanstack-query").exists());

    let (out, _) = eject("bad", &["--extension", "nope"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("unknown extension `nope`"),
        "{}",
        stderr(&out)
    );
}

// ---------------------------------------------------------------------------
// CLI ergonomics: init, config discovery, ad-hoc targets, error output
// ---------------------------------------------------------------------------

#[test]
fn init_writes_a_config_that_generates() {
    let dir = geirs_testkit::generate::scratch_dir("cli-init");
    std::fs::copy(spec("enums/openapi.yaml"), dir.join("openapi.yaml")).unwrap();
    // No terminal: the language must be given.
    let out = geirs_in(&dir, &["init"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("--language is required"),
        "{}",
        stderr(&out)
    );
    // The only spec in the directory is found; required options get a default.
    let out = geirs_in(&dir, &["init", "-l", "python", "--transport", "none"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = std::fs::read_to_string(dir.join("geirs.toml")).unwrap();
    assert!(text.contains("input = \"openapi.yaml\""), "{text}");
    assert!(text.contains("models = \"pydantic2\""), "{text}");
    assert!(text.contains("out = \"clients\""), "{text}");
    assert!(text.contains("package = "), "{text}");
    // Never overwritten without --force.
    let out = geirs_in(&dir, &["init", "-l", "rust"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("--force"), "{}", stderr(&out));
    // Invalid options are refused before anything is written.
    let out = geirs_in(
        &dir,
        &["init", "-l", "rust", "--force", "--option", "edition=1999"],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("/edition"), "{}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(dir.join("geirs.toml")).unwrap(),
        text
    );
    // The written config generates, found from a subdirectory.
    let sub = dir.join("some/where");
    std::fs::create_dir_all(&sub).unwrap();
    let out = geirs_in(&sub, &["generate"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("using ../../geirs.toml"),
        "{}",
        stderr(&out)
    );
    assert!(dir.join("clients/pyproject.toml").is_file());
    assert!(geirs_in(&sub, &["check", "-q"]).status.success());
}

#[test]
fn missing_config_explains_the_ways_forward() {
    let dir = geirs_testkit::generate::scratch_dir("cli-no-config");
    let out = geirs_in(&dir, &["generate"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("no `geirs.toml`"), "{err}");
    assert!(err.contains("geirs init"), "{err}");
}

#[test]
fn hidden_config_is_discovered_after_the_plain_one() {
    let dir = geirs_testkit::generate::scratch_dir("cli-hidden-config");
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(
        dir.join(".geirs.toml"),
        "input = \"hidden.yaml\"\n[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\nout = \"r\"\n",
    )
    .unwrap();
    let out = geirs_in(&sub, &["generate"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("using ../.geirs.toml"), "{err}");
    assert!(err.contains("hidden.yaml"), "{err}");

    std::fs::write(
        dir.join("geirs.toml"),
        "input = \"plain.yaml\"\n[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\nout = \"r\"\n",
    )
    .unwrap();
    let err = stderr(&geirs_in(&sub, &["generate"]));
    assert!(err.contains("using ../geirs.toml"), "{err}");
    assert!(err.contains("plain.yaml"), "{err}");
}

#[test]
fn config_errors_are_printed_once_with_a_hint() {
    let dir = geirs_testkit::generate::scratch_dir("cli-bad-config");
    let config = dir.join("geirs.toml");
    std::fs::write(
        &config,
        "input = \"x.yaml\"\n[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\n",
    )
    .unwrap();
    let out = geirs_in(&dir, &["generate"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert_eq!(err.matches("missing field `out`").count(), 1, "{err}");
    assert!(err.contains("= hint:"), "{err}");
}

#[test]
fn targets_that_share_or_nest_an_out_are_rejected() {
    let dir = geirs_testkit::generate::scratch_dir("cli-overlapping-outs");
    let target = |out: &str| {
        format!(
            "[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\ntransport = \"none\"\nout = {out:?}\n"
        )
    };
    for (second, needle) in [
        (
            dir.join("gen").display().to_string(),
            "is the output of targets[0]",
        ),
        ("gen/ts".to_owned(), "is inside targets[0].out"),
    ] {
        std::fs::write(
            dir.join("geirs.toml"),
            format!(
                "input = {:?}\n{}{}",
                spec("standalone-schemas/openapi.yaml"),
                target("gen"),
                target(&second)
            ),
        )
        .unwrap();
        let out = geirs_in(&dir, &["generate"]);
        let err = stderr(&out);
        assert_eq!(out.status.code(), Some(1), "{needle}: {err}");
        assert!(err.contains(needle), "{err}");
        assert!(!dir.join("gen").exists(), "nothing is written");
    }
}

#[test]
fn every_target_is_preflighted_before_normalizing() {
    let dir = geirs_testkit::generate::scratch_dir("cli-preflight");
    std::fs::write(
        dir.join("geirs.toml"),
        "input = \"missing.yaml\"\n\
         [[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\ntransport = \"none\"\nout = \"a\"\n\
         [targets.options]\ncrat = \"x\"\n\
         [[targets]]\nlanguage = \"rsut\"\nmodels = \"serde\"\ntransport = \"none\"\nout = \"b\"\n",
    )
    .unwrap();
    let out = geirs_in(&dir, &["generate"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("'crat' was unexpected"), "{err}");
    assert!(err.contains("unknown language `rsut`"), "{err}");
    assert!(err.contains("geirs plugins rust"), "{err}");
    // Both reported before the (missing) spec is read.
    assert!(!err.contains("E-IO"), "{err}");
}

#[test]
fn targets_are_selected_by_language_and_ids() {
    let dir = geirs_testkit::generate::scratch_dir("cli-select");
    std::fs::write(
        dir.join("geirs.toml"),
        format!(
            "input = {:?}\n\
             [[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\ntransport = \"none\"\nout = \"r\"\n\
             [[targets]]\nlanguage = \"go\"\nmodels = \"encoding-json-v2\"\ntransport = \"none\"\nout = \"g\"\n\
             [targets.options]\nmodule = \"example.com/g\"\n",
            spec("enums/openapi.yaml")
        ),
    )
    .unwrap();
    assert!(geirs_in(&dir, &["generate", "-t", "go"]).status.success());
    assert!(dir.join("g/go.mod").is_file());
    assert!(!dir.join("r").exists());
    assert!(
        geirs_in(&dir, &["generate", "-t", "rust/serde", "-t", "./g/"])
            .status
            .success()
    );
    assert!(dir.join("r/Cargo.toml").is_file());
    let out = geirs_in(&dir, &["generate", "-t", "swift"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("0: r (rust/serde/none)"), "{err}");
    assert!(err.contains("1: g (go/encoding-json-v2/none)"), "{err}");
}

#[test]
fn generate_without_a_config() {
    let dir = geirs_testkit::generate::scratch_dir("cli-adhoc");
    let s = spec("enums/openapi.yaml");
    let out = geirs_in(&dir, &["generate", &s, "-o", "x"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("--language is required"),
        "{}",
        stderr(&out)
    );
    let out = geirs_in(
        &dir,
        &[
            "generate",
            &s,
            "-l",
            "rust",
            "-o",
            "x",
            "--transport",
            "none",
            "--option",
            "edition=\"2021\"",
        ],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let cargo = std::fs::read_to_string(dir.join("x/Cargo.toml")).unwrap();
    assert!(cargo.contains("edition = \"2021\""), "{cargo}");
    let out = geirs_in(
        &dir,
        &["check", &s, "-l", "rust", "-o", "x", "--transport", "none"],
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "edition differs, so the output is stale"
    );
    // A required option is derived from the API title.
    let out = geirs_in(&dir, &["generate", &s, "-l", "go", "-o", "g"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("using module = "), "{}", stderr(&out));
}

#[test]
fn check_quotes_the_first_changed_line() {
    let dir = geirs_testkit::generate::scratch_dir("cli-check-quote");
    let config = write_config(&dir, &spec("enums/openapi.yaml"), "");
    assert!(geirs(&["generate", "-c", &config]).status.success());
    let cargo = dir.join("client/Cargo.toml");
    let text = std::fs::read_to_string(&cargo).unwrap();
    std::fs::write(
        &cargo,
        text.replacen("name = \"pets\"", "name = \"cats\"", 1),
    )
    .unwrap();
    let out = geirs(&["check", "-c", &config]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("- name = \"cats\""), "{err}");
    assert!(err.contains("+ name = \"pets\""), "{err}");
    assert!(
        err.contains(&format!("geirs generate -c {config}")),
        "{err}"
    );
    assert!(
        !err.contains('\u{1b}'),
        "no colour when not a terminal: {err}"
    );
}

#[test]
fn plugins_shows_one_language_in_detail() {
    let out = geirs(&["plugins", "go"]);
    assert!(out.status.success());
    let text = stdout(&out);
    assert!(text.contains("module"), "{text}");
    assert!(text.contains("required"), "{text}");
    assert!(!geirs(&["plugins", "cobol"]).status.success());
}

#[test]
fn lint_follows_file_refs_and_names_the_file_of_a_problem() {
    let ok = geirs(&["lint", &spec("external-refs/openapi.yaml")]);
    assert!(ok.status.success(), "{}", stdout(&ok));
    assert!(stdout(&ok).contains("0 errors, 0 warnings,"));

    let dir = geirs_testkit::generate::scratch_dir("cli-external-refs");
    std::fs::create_dir_all(dir.join("schemas")).unwrap();
    std::fs::write(
        dir.join("openapi.yaml"),
        "openapi: 3.1.0\ninfo: {title: t, version: '1'}\npaths: {}\ncomponents:\n  schemas:\n    A: {$ref: 'schemas/a.yaml'}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("schemas/a.yaml"),
        "type: object\nproperties:\n  b: {$ref: 'missing.yaml'}\n",
    )
    .unwrap();
    let out = geirs(&["lint", &dir.join("openapi.yaml").to_string_lossy()]);
    assert_eq!(out.status.code(), Some(1));
    let text = stdout(&out);
    assert!(text.contains("E-REF-NOT-FOUND"), "{text}");
    assert!(text.contains("--> schemas/a.yaml#/properties/b"), "{text}");
    assert_eq!(text.matches("E-REF-NOT-FOUND").count(), 1, "{text}");
    assert!(!text.contains("E-REF-OUTSIDE-SPEC"), "{text}");
}

#[test]
fn generate_warnings_name_the_file_that_defines_the_schema() {
    let dir = geirs_testkit::generate::scratch_dir("cli-generate-external-warning");
    std::fs::create_dir_all(dir.join("schemas")).unwrap();
    std::fs::write(
        dir.join("openapi.yaml"),
        "openapi: 3.1.0\ninfo: {title: t, version: '1'}\npaths: {}\ncomponents:\n  schemas:\n    Code: {$ref: 'schemas/code.yaml'}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("schemas/code.yaml"),
        "type: object\nproperties:\n  code: {type: string, pattern: '^(?!x)[a-z]+$'}\n",
    )
    .unwrap();
    let config = write_config(&dir, &dir.join("openapi.yaml").to_string_lossy(), "");
    let config_text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{config_text}validation = \"on\"\n")).unwrap();
    let out = geirs(&["generate", "-c", &config]);
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(text.contains("W-PATTERN-UNSUPPORTED"), "{text}");
    assert!(
        text.contains("--> schemas/code.yaml#/properties/code"),
        "{text}"
    );
}

/// Serves `body` at `/openapi.yaml` (404 elsewhere) on a local port until
/// the test process exits; returns the base URL.
fn serve(body: Vec<u8>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let (status, content) = if request_line.starts_with("GET /openapi.yaml ") {
                ("200 OK", body.as_slice())
            } else {
                ("404 Not Found", &b""[..])
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                content.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(content).unwrap();
        }
    });
    base
}

#[test]
fn generate_and_check_fetch_the_spec_from_a_url() {
    let local = spec("standalone-schemas/openapi.yaml");
    let base = serve(std::fs::read(&local).unwrap());
    let url = format!("{base}/openapi.yaml");

    // With a config: --url replaces `input`, and gives the same output.
    let from_file = geirs_testkit::generate::scratch_dir("cli-url-file");
    let config = write_config(&from_file, &local, "");
    assert!(geirs(&["generate", "-c", &config]).status.success());
    let from_url = geirs_testkit::generate::scratch_dir("cli-url-config");
    let config = write_config(&from_url, "missing.yaml", "");
    let out = geirs(&["generate", "-c", &config, "--url", &url]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        tree(&from_url.join("client")),
        tree(&from_file.join("client"))
    );
    let out = geirs(&["check", "-c", &config, "--url", &url]);
    assert!(out.status.success(), "{}", stderr(&out));

    // Without a config, like a SPEC path.
    let adhoc = geirs_testkit::generate::scratch_dir("cli-url-adhoc");
    let out = geirs_in(
        &adhoc,
        &[
            "generate",
            "--url",
            &url,
            "-l",
            "rust",
            "-o",
            "x",
            "--transport",
            "none",
        ],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(adhoc.join("x/Cargo.toml").is_file());

    // A failed fetch is an error that names the URL.
    let missing = format!("{base}/nope.yaml");
    let out = geirs(&["check", "-c", &config, "--url", &missing]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains(&format!("cannot fetch {missing}")),
        "{}",
        stderr(&out)
    );
    let out = geirs(&["check", "-c", &config, "--url", "ftp://example.com/x"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("must start with https://"),
        "{}",
        stderr(&out)
    );

    // --url and a SPEC path are two sources.
    let out = geirs(&["generate", &local, "--url", &url, "-l", "rust", "-o", "x"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn transport_defaults_to_the_languages_own() {
    let dir = geirs_testkit::generate::scratch_dir("cli-default-transport");
    let config = dir.join("geirs.toml");
    std::fs::write(
        &config,
        format!(
            "input = {:?}\n[[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\nout = \"client\"\n[targets.options]\ncrate = \"pets\"\n",
            spec("standalone-schemas/openapi.yaml")
        ),
    )
    .unwrap();
    let config = config.to_string_lossy().into_owned();
    let out = geirs(&["generate", "-c", &config]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("rust/serde/reqwest"),
        "{}",
        stderr(&out)
    );
    assert!(dir.join("client/src/client.rs").is_file());
    // The default can be selected by its ID, like a written one.
    let out = geirs(&["check", "-c", &config, "-t", "rust/serde/reqwest"]);
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn a_missing_input_names_the_config() {
    let dir = geirs_testkit::generate::scratch_dir("cli-missing-input");
    std::fs::write(
        dir.join("geirs.toml"),
        "input = \"specs/openapi.yaml\"\n\
         [[targets]]\nlanguage = \"rust\"\nmodels = \"serde\"\ntransport = \"none\"\nout = \"a\"\n",
    )
    .unwrap();
    let out = geirs_in(&dir, &["generate"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("spec `specs/openapi.yaml` not found (`input` in geirs.toml)"),
        "{err}"
    );
    assert!(err.contains("= hint:") && !err.contains("E-IO"), "{err}");
}
