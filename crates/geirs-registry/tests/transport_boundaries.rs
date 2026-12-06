//! ADR `plugin-language-model-transport`: a transport sees models only through the codec contract, so no
//! transport module of a language crate names a model-backend module.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

/// `(crate, transport directories under src/, model-backend modules)`.
const BOUNDARIES: &[(&str, &[&str], &[&str])] = &[
    ("go", &["transports"], &["encoding_json_v2"]),
    ("java", &["httpclient"], &["jackson"]),
    ("kotlin", &["okhttp"], &["serialization"]),
    ("python", &["transports"], &["pydantic2", "dataclasses"]),
    ("rust", &["transports"], &["serde_backend"]),
    ("swift", &["urlsession"], &["codable"]),
    ("typescript", &["fetch", "queries"], &["plain", "schema"]),
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn names_module(line: &str, module: &str) -> bool {
    ["crate::", "super::"].iter().any(|prefix| {
        let needle = format!("{prefix}{module}");
        line.match_indices(&needle).any(|(i, _)| {
            !line[i + needle.len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
    })
}

#[test]
fn transports_do_not_name_model_backend_modules() {
    let mut offences = Vec::new();
    for (lang, dirs, models) in BOUNDARIES {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../geirs-lang-{lang}/src"));
        for dir in *dirs {
            let mut files = Vec::new();
            rust_files(&src.join(dir), &mut files);
            assert!(!files.is_empty(), "no sources in {lang}/{dir}");
            for file in files {
                for (n, line) in fs::read_to_string(&file).unwrap().lines().enumerate() {
                    if line.trim_start().starts_with("//") {
                        continue;
                    }
                    for module in *models {
                        if names_module(line, module) {
                            offences.push(format!("{}:{}: {module}", file.display(), n + 1));
                        }
                    }
                }
            }
        }
    }
    assert!(offences.is_empty(), "{}", offences.join("\n"));
}
