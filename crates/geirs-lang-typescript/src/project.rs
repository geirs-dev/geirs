//! Project files: `package.json`, `tsconfig.json`, `eslint.config.js`,
//! `biome.json` and the root module `src/index.ts`.
//!
//! Runs after the backends: the `exports` map and the root module list
//! what they wrote (`src/client.ts`, `src/operations/`, runtime files).
//! Dependencies the backends required ([`Output::require_dependency`])
//! become `dependencies` (`zod` or `valibot` for the schema backends; the
//! `plain` models and the `fetch` client have none).

use geirs_plugin::{EmitCtx, Output, Result, client_name};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::fmt;
use crate::options::TsOptions;

/// Pinned versions of the tools the generated package's scripts use.
pub const DEV_DEPENDENCIES: &[(&str, &str)] = &[
    ("@biomejs/biome", "2.6.2"),
    ("@eslint/js", "10.0.1"),
    ("eslint", "10.13.0"),
    ("typescript", "6.0.3"),
    ("typescript-eslint", "8.72.0"),
];

#[derive(Serialize)]
struct IndexView {
    exports: Vec<String>,
    schemas: bool,
}

#[derive(Serialize)]
struct EslintView {}

/// The default of the option `package` for a spec titled `title`.
pub fn default_package(title: &str) -> String {
    client_name(title).kebab()
}

/// The npm package name: option `package`, else [`default_package`].
pub fn package_name(cx: &EmitCtx, options: &TsOptions) -> String {
    options
        .package
        .clone()
        .unwrap_or_else(|| default_package(&cx.ir.info.title))
}

pub fn emit(cx: &EmitCtx, out: &mut Output) -> Result<()> {
    let options: TsOptions = cx.options()?;
    let has_client = out.contains("src/client.ts");
    let has_operations = out.contains("src/operations/index.ts");

    // package.json
    let mut exports = Map::new();
    let entry = |p: &str| json!({ "types": format!("./dist/{p}.d.ts"), "default": format!("./dist/{p}.js") });
    exports.insert(".".into(), entry("index"));
    if has_client {
        exports.insert("./client".into(), entry("client"));
    }
    // Unified schema names: the root and `./schemas` export every type
    // with its schema; a second entry with the bare types would let one
    // file import two `Pet`s.
    let unified = crate::schema::unified(cx);
    if !unified {
        exports.insert("./models".into(), entry("models/index"));
        exports.insert("./models/*".into(), entry("models/*"));
    }
    if out.contains("src/schemas/index.ts") {
        exports.insert("./schemas".into(), entry("schemas/index"));
        exports.insert("./schemas/*".into(), entry("schemas/*"));
    }
    if has_operations {
        exports.insert("./operations".into(), entry("operations/index"));
        exports.insert("./operations/*".into(), entry("operations/*"));
    }
    let libraries: Vec<_> = crate::queries::libraries(cx)?
        .into_iter()
        .filter(|l| out.contains(&format!("src/{}/index.ts", l.dir())))
        .collect();
    for library in &libraries {
        let dir = library.dir();
        exports.insert(format!("./{dir}"), entry(&format!("{dir}/index")));
        exports.insert(format!("./{dir}/*"), entry(&format!("{dir}/*")));
    }
    exports.insert("./package.json".into(), json!("./package.json"));
    let mut dev = Map::new();
    for (name, version) in DEV_DEPENDENCIES {
        dev.insert((*name).to_owned(), json!(version));
    }
    let mut pkg = Map::new();
    pkg.insert("name".into(), json!(package_name(cx, &options)));
    pkg.insert("version".into(), json!(options.version));
    pkg.insert(
        "description".into(),
        json!(format!("TypeScript client for {}", cx.ir.info.title)),
    );
    pkg.insert("type".into(), json!("module"));
    pkg.insert("sideEffects".into(), json!(false));
    pkg.insert("exports".into(), Value::Object(exports));
    pkg.insert("files".into(), json!(["dist"]));
    pkg.insert(
        "scripts".into(),
        json!({
            "build": "tsc -p tsconfig.json",
            "check": "tsc -p tsconfig.json --noEmit",
            "lint": "eslint .",
            "format": "biome format --write ."
        }),
    );
    pkg.insert("engines".into(), json!({ "node": ">=18" }));
    if !out.dependencies().is_empty() {
        let deps: Map<String, Value> = out
            .dependencies()
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        pkg.insert("dependencies".into(), Value::Object(deps));
    }
    if !libraries.is_empty() {
        let peers: Map<String, Value> = libraries
            .iter()
            .map(|l| (l.package().to_owned(), json!(l.peer_range())))
            .collect();
        let meta: Map<String, Value> = libraries
            .iter()
            .map(|l| (l.package().to_owned(), json!({ "optional": true })))
            .collect();
        pkg.insert("peerDependencies".into(), Value::Object(peers));
        pkg.insert("peerDependenciesMeta".into(), Value::Object(meta));
    }
    pkg.insert("devDependencies".into(), Value::Object(dev));
    out.add("package.json", json_text_expanded(&Value::Object(pkg)))?;

    // tsconfig.json
    let target = options.target.as_str();
    let tsconfig = json!({
        "compilerOptions": {
            "target": target,
            "lib": [target, "DOM"],
            "module": "NodeNext",
            "moduleResolution": "NodeNext",
            "types": [],
            "strict": true,
            "noUncheckedIndexedAccess": true,
            "exactOptionalPropertyTypes": true,
            "verbatimModuleSyntax": true,
            "isolatedModules": true,
            "noImplicitOverride": true,
            "noImplicitReturns": true,
            "noFallthroughCasesInSwitch": true,
            "noUnusedLocals": true,
            "noUnusedParameters": true,
            "forceConsistentCasingInFileNames": true,
            "declaration": true,
            "rootDir": "src",
            "outDir": "dist"
        },
        "include": ["src"]
    });
    out.add("tsconfig.json", json_text(&tsconfig))?;

    // biome.json (formatter only: ESLint lints).
    let biome = json!({
        "$schema": "https://biomejs.dev/schemas/2.6.2/schema.json",
        "files": { "includes": ["**", "!dist"] },
        "formatter": {
            "enabled": true,
            "indentStyle": "space",
            "indentWidth": 2,
            "lineWidth": fmt::WIDTH
        },
        "javascript": {
            "formatter": {
                "quoteStyle": "double",
                "trailingCommas": "all",
                "semicolons": "always"
            }
        },
        "linter": { "enabled": false },
        "assist": { "enabled": false }
    });
    out.add("biome.json", json_text(&biome))?;

    out.add(
        "eslint.config.js",
        cx.render("typescript/eslint.config.js.jinja", &EslintView {})?,
    )?;

    // src/index.ts
    let mut lines = vec![
        if unified {
            "export * from \"./schemas/index.js\";".to_owned()
        } else {
            "export * from \"./models/index.js\";".to_owned()
        },
        "export type { Decoder } from \"./runtime/codec.js\";".to_owned(),
        "export { DecodeError } from \"./runtime/codec.js\";".to_owned(),
    ];
    if out.contains("src/runtime/validation.ts") {
        lines.push("export type { ValidationIssue } from \"./runtime/validation.js\";".to_owned());
        lines.push("export { ValidationError } from \"./runtime/validation.js\";".to_owned());
    }
    if out.contains("src/runtime/files.ts") {
        lines.push("export type { FileUpload, NamedFile } from \"./runtime/files.js\";".to_owned());
    }
    if out.contains("src/runtime/http.ts") {
        lines.push(
            "export type { Credential, BasicCredential } from \"./runtime/auth.js\";".to_owned(),
        );
        lines.push("export { ApiError, RequestError } from \"./runtime/errors.js\";".to_owned());
        lines.push(
            "export type { Client, ClientConfig, RawResponse, RequestOptions } from \"./runtime/http.js\";"
                .to_owned(),
        );
        lines.push("export { createClient } from \"./runtime/http.js\";".to_owned());
        lines.push("export type { Credentials } from \"./security.js\";".to_owned());
    }
    if let Some(stream) = out.get("src/runtime/stream.ts") {
        let mut types = Vec::new();
        for name in ["EventStream", "JsonLines", "SseEvent"] {
            if stream.contains(&format!("export interface {name}<"))
                || stream.contains(&format!("export class {name}<"))
            {
                types.push(name);
            }
        }
        lines.push(format!(
            "export type {{ {} }} from \"./runtime/stream.js\";",
            types.join(", ")
        ));
        lines.push("export { StreamDecodeError } from \"./runtime/stream.js\";".to_owned());
    }
    out.add(
        "src/index.ts",
        cx.render(
            "typescript/index.ts.jinja",
            &IndexView {
                exports: lines,
                schemas: unified,
            },
        )?,
    )?;
    Ok(())
}

/// JSON as Biome formats it: objects expanded (one member per line),
/// arrays on one line when they fit, two-space indentation.
pub fn json_text(v: &Value) -> String {
    let mut out = String::new();
    write_json(v, 0, 0, false, &mut out);
    out.push('\n');
    out
}

/// JSON with arrays expanded too (Biome's layout of `package.json`).
pub fn json_text_expanded(v: &Value) -> String {
    let mut out = String::new();
    write_json(v, 0, 0, true, &mut out);
    out.push('\n');
    out
}

fn write_json(v: &Value, indent: usize, column: usize, expand: bool, out: &mut String) {
    match v {
        Value::Object(m) if m.is_empty() => out.push_str("{}"),
        Value::Object(m) => {
            out.push_str("{\n");
            let n = m.len();
            for (i, (k, x)) in m.iter().enumerate() {
                let key = serde_json::to_string(k).unwrap_or_default();
                let lead = format!("{}{key}: ", fmt::pad(indent + 1));
                out.push_str(&lead);
                write_json(x, indent + 1, fmt::width(&lead), expand, out);
                if i + 1 < n {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&fmt::pad(indent));
            out.push('}');
        }
        Value::Array(a) if a.is_empty() => out.push_str("[]"),
        Value::Array(a) => {
            let items: Vec<String> = a
                .iter()
                .map(|x| serde_json::to_string(x).unwrap_or_default())
                .collect();
            let flat = format!("[{}]", items.join(", "));
            let all_scalar = a.iter().all(|x| !x.is_object() && !x.is_array());
            if !expand && all_scalar && column + fmt::width(&flat) < fmt::WIDTH {
                out.push_str(&flat);
                return;
            }
            out.push_str("[\n");
            let n = a.len();
            for (i, x) in a.iter().enumerate() {
                out.push_str(&fmt::pad(indent + 1));
                write_json(x, indent + 1, (indent + 1) * 2, expand, out);
                if i + 1 < n {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&fmt::pad(indent));
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_layout() {
        let v = json!({"a": ["x", "y"], "b": {"c": 1}, "d": {}});
        assert_eq!(
            json_text(&v),
            "{\n  \"a\": [\"x\", \"y\"],\n  \"b\": {\n    \"c\": 1\n  },\n  \"d\": {}\n}\n"
        );
    }
}
