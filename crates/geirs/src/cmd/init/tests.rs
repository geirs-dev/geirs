use super::prompt::Scripted;
use super::*;

fn spec_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/specs")
        .join(name)
}

/// A scratch directory holding `openapi.yaml` (the `filters` fixture: three
/// operations tagged `public`, `dangerous` and `admin`).
fn project(name: &str) -> PathBuf {
    let dir = geirs_testkit::generate::scratch_dir(&format!("init-{name}"));
    std::fs::copy(
        spec_fixture("filters/openapi.yaml"),
        dir.join("openapi.yaml"),
    )
    .unwrap();
    dir
}

fn args(languages: &[&str]) -> InitArgs {
    InitArgs {
        spec: None,
        language: languages.iter().map(|l| (*l).to_owned()).collect(),
        models: None,
        transport: None,
        out: None,
        options: Vec::new(),
        config: PathBuf::from("geirs.toml"),
        force: false,
        yes: false,
    }
}

const QUIET: Ui = Ui { quiet: true };

/// Runs `init` in `dir` with scripted answers; every answer must be used.
fn ask(dir: &Path, args: &InitArgs, answers: &[&str]) -> (Result<ExitCode>, Vec<String>) {
    let mut script = Scripted::new(answers);
    let result = run(args, QUIET, dir, Some(&mut script));
    if result.is_ok() {
        assert!(
            script.finished(),
            "unused answers; asked: {:#?}",
            script.asked
        );
    }
    (result, script.asked)
}

fn config(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("geirs.toml")).unwrap()
}

#[test]
fn spec_names() {
    for yes in [
        "openapi.yaml",
        "OpenAPI.json",
        "swagger.yml",
        "pets.openapi.yaml",
        "api-openapi.json",
    ] {
        assert!(is_spec_name(yes), "{yes}");
    }
    for no in ["openapi", "config.yaml", "openapi.toml", "notopenapi.yaml"] {
        assert!(!is_spec_name(no), "{no}");
    }
}

#[test]
fn several_languages_ask_per_language() {
    let dir = project("several");
    let (result, asked) = ask(
        &dir,
        &args(&[]),
        &[
            "",                  // Which OpenAPI spec? → openapi.yaml
            "typescript,python", // Languages
            "zod",               // typescript: Models
            "",                  // HTTP client → fetch
            "tanstack-query",    // Extensions
            "",                  // package → filters-client
            "",                  // Output directory → clients/typescript
            "",                  // python: Models → pydantic2
            "",                  // HTTP client → httpx2
            "filters_api",       // package
            "",                  // Output directory → clients/python
            "y",                 // Generate only some tags?
            "public,admin",      // Tags to include
            "",                  // Write geirs.toml? → yes
            "n",                 // Run `geirs generate` now?
        ],
    );
    assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    // Python has no extension, so the question is not asked for it.
    let python = asked.iter().position(|q| q == "## python").unwrap();
    assert!(
        asked[..python].iter().any(|q| q == "Extensions"),
        "{asked:#?}"
    );
    assert!(
        !asked[python..].iter().any(|q| q == "Extensions"),
        "{asked:#?}"
    );
    let text = config(&dir);
    for line in [
        "input = \"openapi.yaml\"",
        "[filter]\ninclude_tags = [\"public\", \"admin\"]",
        "language = \"typescript\"\nmodels = \"zod\"\ntransport = \"fetch\"\nout = \"clients/typescript\"",
        "[targets.extensions.tanstack-query]",
        "package = \"filters-client\"",
        "language = \"python\"\nmodels = \"pydantic2\"\ntransport = \"httpx2\"\nout = \"clients/python\"",
        "package = \"filters_api\"",
    ] {
        assert!(text.contains(line), "missing `{line}` in\n{text}");
    }
    let parsed = Config::parse(&text).unwrap();
    assert_eq!(parsed.targets.len(), 2);
}

#[test]
fn one_language_defaults_to_clients_and_can_generate() {
    let dir = project("one");
    let (result, asked) = ask(
        &dir,
        &args(&[]),
        &[
            "",       // spec
            "python", // Languages
            "",       // Models
            "none",   // HTTP client: models only, so no Extensions
            "",       // package
            "",       // Output directory → clients
            "",       // Generate only some tags? → no
            "",       // Write?
            "",       // Run `geirs generate` now? → yes
        ],
    );
    assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    assert!(!asked.iter().any(|q| q.starts_with("## ")), "{asked:#?}");
    assert!(
        config(&dir).contains("out = \"clients\""),
        "{}",
        config(&dir)
    );
    assert!(dir.join("clients/pyproject.toml").is_file());
}

#[test]
fn flags_answer_their_questions() {
    let dir = project("flags");
    let mut a = args(&["rust"]);
    a.spec = Some(PathBuf::from("openapi.yaml"));
    a.out = Some(PathBuf::from("gen/rust"));
    a.options = vec!["crate=my-api".into()];
    // Rust has one model backend: only the transport is asked.
    let (result, asked) = ask(&dir, &a, &["", "", "", "n"]);
    assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    assert_eq!(
        asked[..2],
        [
            "HTTP client".to_owned(),
            "Generate only some tags?".to_owned()
        ],
        "{asked:#?}"
    );
    let text = config(&dir);
    assert!(text.contains("out = \"gen/rust\""), "{text}");
    assert!(text.contains("crate = \"my-api\""), "{text}");
}

#[test]
fn outputs_may_not_overlap() {
    let dir = project("overlap");
    let (result, _) = ask(
        &dir,
        &args(&["go", "rust"]),
        // spec; go: HTTP client, module, out; rust: HTTP client, out.
        &["", "", "", "", "", "clients/go/rust"],
    );
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("overlaps the output of another target"),
        "{err}"
    );
    assert!(overlaps(Path::new("./clients"), Path::new("clients/go")));
    assert!(!overlaps(
        Path::new("clients/go"),
        Path::new("clients/golang")
    ));
}

#[test]
fn options_are_checked_while_typed() {
    let dir = project("option");
    let (result, _) = ask(&dir, &args(&["python"]), &["", "", "", "not-a-package"]);
    let err = result.unwrap_err().to_string();
    assert!(err.contains("does not match"), "{err}");
}

#[test]
fn an_existing_config_is_kept_unless_confirmed() {
    let dir = project("existing");
    std::fs::write(dir.join("geirs.toml"), "keep").unwrap();
    let (result, _) = ask(&dir, &args(&["rust"]), &["n"]);
    assert!(result.unwrap_err().is::<Cancelled>());
    assert_eq!(config(&dir), "keep");
}

#[test]
fn without_a_terminal_several_languages_take_the_defaults() {
    let dir = project("batch");
    let result = run(&args(&["go", "python"]), QUIET, &dir, None);
    assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    let text = config(&dir);
    assert!(text.contains("out = \"clients/go\""), "{text}");
    assert!(text.contains("out = \"clients/python\""), "{text}");
    assert!(text.contains("# [filter]"), "{text}");

    let mut a = args(&["go", "python"]);
    a.force = true;
    a.models = Some("pydantic2".into());
    let err = run(&a, QUIET, &dir, None).unwrap_err().to_string();
    assert!(err.contains("need a single --language"), "{err}");
}

#[test]
fn option_questions_come_from_the_schema() {
    let schema = serde_json::json!({
        "properties": {
            "package": {"description": "The npm package name (`acme-client`), which importers use. Default: the title."},
            "x": {},
        }
    });
    assert_eq!(option_question(&schema, "package"), "The npm package name");
    assert_eq!(option_question(&schema, "x"), "x");
}

#[test]
fn a_spec_that_does_not_exist_yet_is_kept_once_confirmed() {
    let dir = geirs_testkit::generate::scratch_dir("init-missing");
    let (result, asked) = ask(
        &dir,
        &args(&["python"]),
        &[
            "specs/billing/openapi.yaml", // Path to the OpenAPI spec
            "",                           // does not exist yet. Continue? → yes
            "",                           // Models
            "none",                       // HTTP client
            "",                           // package
            "",                           // Output directory
            "",                           // Write?
        ],
    );
    assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    assert!(asked[1].contains("does not exist yet"), "{asked:#?}");
    let text = config(&dir);
    assert!(
        text.contains("input = \"specs/billing/openapi.yaml\""),
        "{text}"
    );
    assert!(text.contains("package = \"billing_client\""), "{text}");
}

#[test]
fn a_missing_spec_is_asked_again_when_declined() {
    let dir = project("missing-retry");
    let mut a = args(&["rust"]);
    a.spec = Some(PathBuf::from("nope.yaml"));
    let (result, asked) = ask(&dir, &a, &["n", "openapi.yaml", "", "", "", "", "n"]);
    assert_eq!(result.unwrap(), ExitCode::SUCCESS, "{asked:#?}");
    assert!(config(&dir).contains("input = \"openapi.yaml\""));
}

#[test]
fn without_a_terminal_a_missing_spec_fails() {
    let dir = project("missing-batch");
    let mut a = args(&["rust"]);
    a.spec = Some(PathBuf::from("nope.yaml"));
    let err = run(&a, QUIET, &dir, None).unwrap_err().to_string();
    assert!(err.contains("not found"), "{err}");
}

#[test]
fn names_come_from_the_spec_path() {
    let root = Path::new("/work/shop");
    for (spec, name) in [
        ("pets.yaml", "pets"),
        ("pets.openapi.yaml", "pets"),
        ("Pets-OpenAPI.json", "Pets"),
        ("api/billing/openapi.yaml", "billing"),
        ("swagger.json", "shop"),
    ] {
        assert_eq!(name_from_path(root, Path::new(spec)), name, "{spec}");
    }
}
