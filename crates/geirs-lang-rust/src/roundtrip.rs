//! The Rust round-trip runner: a small binary crate that depends on a
//! generated crate, reads a round-trip case file
//! (`geirs_testkit::roundtrip` format) and checks every case.
//!
//! ```text
//! <harness>/Cargo.toml        depends on the generated crate by path
//! <harness>/src/main.rs       one `match` arm per type: TypeId → models::Name
//! cargo run -- cases.json     prints `FAIL <type> <case>: …`, exits 1 on failure
//! ```
//!
//! Other languages write the same runner in their own test framework
//! (`docs/writing-a-plugin.md`, "Round-trip runner").

use geirs_core::{Ir, TypeKind};
use geirs_plugin::Naming;

use crate::RustNaming;

const MAIN_HEAD: &str = r#"//! Round-trip runner (generated for tests).

use serde_json::Value;

#[derive(serde::Deserialize)]
struct TypeCases {
    #[serde(rename = "type")]
    type_id: String,
    cases: Vec<Case>,
}

#[derive(serde::Deserialize)]
struct Case {
    name: String,
    json: Value,
    expect: String,
    #[serde(default)]
    encoded: Option<Value>,
}

fn json_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x == y || x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_equal(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| json_equal(v, w)))
        }
        _ => a == b,
    }
}

fn check<T>(case: &Case) -> Result<(), String>
where
    T: serde::de::DeserializeOwned + serde::Serialize + std::fmt::Debug,
{
    let decoded = serde_json::from_value::<T>(case.json.clone());
    if case.expect == "decode_error" {
        return match decoded {
            Ok(v) => Err(format!("expected a decode error, decoded {v:?}")),
            Err(_) => Ok(()),
        };
    }
    let value = decoded.map_err(|e| format!("decode failed: {e}"))?;
    if case.expect == "unknown_preserved" && !format!("{value:?}").contains("Unknown") {
        return Err(format!("expected an unknown variant, got {value:?}"));
    }
    let back = serde_json::to_value(&value).map_err(|e| format!("encode failed: {e}"))?;
    let want = case.encoded.as_ref().unwrap_or(&case.json);
    if json_equal(&back, want) {
        Ok(())
    } else {
        Err(format!("re-encoded as {back}, expected {want}"))
    }
}

fn main() -> std::process::ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: roundtrip <cases.json>");
        return std::process::ExitCode::FAILURE;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{path}: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let files: Vec<TypeCases> = match serde_json::from_str(&text) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{path}: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let (mut passed, mut failed) = (0usize, 0usize);
    for tc in &files {
        for case in &tc.cases {
            match dispatch(&tc.type_id, case) {
                Ok(()) => passed += 1,
                Err(e) => {
                    failed += 1;
                    println!("FAIL {} {}: {e}", tc.type_id, case.name);
                }
            }
        }
    }
    println!("{passed} passed, {failed} failed");
    if failed == 0 {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
"#;

/// `(path, content)` of the harness crate for the generated crate
/// `crate_name` found at `crate_path` (relative to the harness directory).
/// Form-only types without a JSON codec are not dispatched (they have no
/// cases).
pub fn harness(ir: &Ir, crate_name: &str, crate_path: &str) -> Vec<(String, String)> {
    let ident = crate_name.replace('-', "_");
    let mut arms = String::new();
    for (id, def) in &ir.types {
        let form_only_with_files =
            def.usage.form && !def.usage.json && matches!(&def.kind, TypeKind::Struct(_));
        if form_only_with_files {
            continue;
        }
        let name = RustNaming.type_name(&def.name);
        arms.push_str(&format!(
            "        {:?} => check::<{ident}::models::{name}>(case),\n",
            id.as_str()
        ));
    }
    let main = format!(
        "{MAIN_HEAD}\nfn dispatch(type_id: &str, case: &Case) -> Result<(), String> {{\n    match type_id {{\n{arms}        other => Err(format!(\"unknown type {{other}}\")),\n    }}\n}}\n"
    );
    let cargo = format!(
        "[package]\nname = \"{crate_name}-roundtrip\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\n{crate_name} = {{ path = {crate_path:?} }}\nserde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\n"
    );
    vec![
        ("Cargo.toml".to_owned(), cargo),
        ("src/main.rs".to_owned(), main),
    ]
}
