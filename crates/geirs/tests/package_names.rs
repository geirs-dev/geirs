//! The name of a generated package (ADR `plugin-default-package-names`),
//! read from the files each language writes, with an ad-hoc target and with
//! a `geirs.toml`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // tests may panic

use std::path::Path;
use std::process::Command;

struct Case {
    language: &'static str,
    models: &'static str,
    /// The option that names the package, and an explicit value.
    explicit: (&'static str, &'static str),
    /// A file and the text that shows the package's name in it.
    shows: fn(&str) -> (String, String),
    /// The names for each of [`TITLES`].
    defaults: [&'static str; 5],
}

const TITLES: [&str; 5] = ["Pet Store", "", "2Checkout API", "Pet Store Client", "日本"];

const CASES: &[Case] = &[
    Case {
        language: "typescript",
        models: "plain",
        explicit: ("package", "@acme/pets"),
        shows: |n| ("package.json".into(), format!("\"name\": \"{n}\"")),
        defaults: [
            "pet-store-client",
            "api-client",
            "2-checkout-api-client",
            "pet-store-client",
            "api-client",
        ],
    },
    Case {
        language: "python",
        models: "pydantic2",
        explicit: ("package", "acme_pets"),
        shows: |n| {
            (
                "pyproject.toml".into(),
                format!("name = \"{}\"", n.replace('_', "-")),
            )
        },
        defaults: [
            "pet_store_client",
            "api_client",
            "v2_checkout_api_client",
            "pet_store_client",
            "api_client",
        ],
    },
    Case {
        language: "go",
        models: "encoding-json-v2",
        explicit: ("module", "example.com/pets"),
        shows: |n| ("go.mod".into(), format!("module {n}\n")),
        defaults: [
            "pet-store-client",
            "api-client",
            "2-checkout-api-client",
            "pet-store-client",
            "api-client",
        ],
    },
    Case {
        language: "rust",
        models: "serde",
        explicit: ("crate", "acme-pets"),
        shows: |n| ("Cargo.toml".into(), format!("name = \"{n}\"")),
        defaults: [
            "pet-store-client",
            "api-client",
            "v2-checkout-api-client",
            "pet-store-client",
            "api-client",
        ],
    },
    Case {
        language: "swift",
        models: "codable",
        explicit: ("package", "AcmePets"),
        shows: |n| ("Package.swift".into(), format!("name: \"{n}\"")),
        defaults: [
            "PetStoreClient",
            "ApiClient",
            "V2CheckoutApiClient",
            "PetStoreClient",
            "ApiClient",
        ],
    },
    Case {
        language: "kotlin",
        models: "kotlinx-serialization",
        explicit: ("package", "com.acme.pets"),
        shows: |n| {
            (
                format!("src/main/kotlin/{}/Pet.kt", n.replace('.', "/")),
                format!("package {n}\n"),
            )
        },
        defaults: [
            "petstore.client",
            "api.client",
            "v2checkoutapi.client",
            "petstore.client",
            "api.client",
        ],
    },
    Case {
        language: "java",
        models: "jackson",
        explicit: ("package", "com.acme.pets"),
        shows: |n| {
            (
                format!("src/main/java/{}/Pet.java", n.replace('.', "/")),
                format!("package {n};\n"),
            )
        },
        defaults: [
            "petstore.client",
            "api.client",
            "v2checkoutapi.client",
            "petstore.client",
            "api.client",
        ],
    },
];

fn geirs(dir: &Path, args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_geirs"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_spec(dir: &Path, title: &str) {
    let spec = format!(
        "openapi: 3.1.0\ninfo: {{title: {title:?}, version: 1.0.0}}\npaths: {{}}\ncomponents:\n  schemas:\n    Pet:\n      type: object\n      properties: {{name: {{type: string}}}}\n"
    );
    std::fs::write(dir.join("openapi.yaml"), spec).unwrap();
}

/// Generates with flags, then with a config, and checks both outputs.
fn check(case: &Case, dir: &Path, option: Option<(&str, &str)>, name: &str) {
    let Case {
        language, models, ..
    } = case;
    let mut args = vec![
        "generate",
        "openapi.yaml",
        "-l",
        language,
        "--transport",
        "none",
        "-o",
        "flags",
    ];
    let flag = option.map(|(key, value)| format!("{key}={value}"));
    if let Some(flag) = &flag {
        args.extend(["--option", flag]);
    }
    geirs(dir, &args);
    let options = option.map_or(String::new(), |(key, value)| {
        format!("[targets.options]\n{key} = \"{value}\"\n")
    });
    let config = format!(
        "input = \"openapi.yaml\"\n[[targets]]\nlanguage = \"{language}\"\nmodels = \"{models}\"\ntransport = \"none\"\nout = \"config\"\n{options}"
    );
    std::fs::write(dir.join("geirs.toml"), config).unwrap();
    geirs(dir, &["generate"]);

    let (path, text) = (case.shows)(name);
    for out in ["flags", "config"] {
        let file = dir.join(out).join(&path);
        let content = std::fs::read_to_string(&file)
            .unwrap_or_else(|e| panic!("{language}, {out}: {}: {e}", file.display()));
        assert!(
            content.contains(&text),
            "{language}, {out}: no `{text}` in\n{content}"
        );
    }
}

fn check_language(language: &str) {
    let case = CASES.iter().find(|c| c.language == language).unwrap();
    for (i, (title, name)) in TITLES.iter().zip(case.defaults).enumerate() {
        let dir = geirs_testkit::generate::scratch_dir(&format!("names-{language}-{i}"));
        write_spec(&dir, title);
        check(case, &dir, None, name);
    }
    let dir = geirs_testkit::generate::scratch_dir(&format!("names-{language}-explicit"));
    write_spec(&dir, "Pet Store");
    check(case, &dir, Some(case.explicit), case.explicit.1);
}

macro_rules! languages {
    ($($language:ident),+) => {
        $(#[test]
        fn $language() {
            check_language(stringify!($language));
        })+

        #[test]
        fn every_language_is_covered() {
            let registered: Vec<_> = geirs_registry::languages().iter().map(|l| l.id()).collect();
            assert_eq!(registered, [$(stringify!($language)),+]);
        }
    };
}

languages!(go, java, kotlin, python, rust, swift, typescript);
