//! `[targets.options]`: the shared options, schema merging and validation.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Options every target accepts, whatever the language.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CommonOptions {
    /// Client-side validation of the spec's constraints (`minimum`,
    /// `maxLength`, `pattern`, …). `on`: generated code checks them
    /// (`CodecContract::validate`). `off`: constraints are kept as
    /// documentation only. Default: `on` when the model backend implements
    /// validation (`pydantic2`, `dataclasses`, `serde`, `zod`, `valibot`),
    /// `off` otherwise.
    #[schemars(transform = without_default)]
    pub validation: Validation,
}

/// The default of `validation` depends on the model backend, so the schema
/// states it in the description instead.
fn without_default(schema: &mut schemars::Schema) {
    schema.remove("default");
}

impl CommonOptions {
    /// The JSON Schema of the options every target takes.
    pub fn json_schema() -> Value {
        schemars::schema_for!(CommonOptions).to_value()
    }

    /// Fills in `validation` when `options` does not set it: `on` for a
    /// model backend that implements validation, `off` otherwise.
    pub fn apply_defaults(options: &mut Map<String, Value>, model_validates: bool) {
        if !options.contains_key("validation") {
            let value = if model_validates { "on" } else { "off" };
            options.insert("validation".to_owned(), Value::String(value.to_owned()));
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Validation {
    #[default]
    Off,
    On,
}

/// Merges object schemas into one schema for the whole options table:
/// `properties`, `required` and `$defs` are combined and
/// `additionalProperties` is `false`, so unknown keys are rejected.
///
/// Fails when two parts declare the same property (a plugin bug, caught by
/// the registry tests) or a part is not an object schema with `properties`.
pub fn merged_options_schema(parts: &[(&str, schemars::Schema)]) -> Result<Value, String> {
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut defs = Map::new();
    for (owner, schema) in parts {
        let v = schema.as_value();
        let Some(props) = v.get("properties").and_then(Value::as_object) else {
            if v.get("type").and_then(Value::as_str) == Some("object") {
                continue; // an object schema with no properties
            }
            return Err(format!(
                "options schema of `{owner}` is not an object schema"
            ));
        };
        for (k, s) in props {
            if properties.insert(k.clone(), s.clone()).is_some() {
                return Err(format!(
                    "option `{k}` of `{owner}` is also declared by another plugin"
                ));
            }
        }
        if let Some(r) = v.get("required").and_then(Value::as_array) {
            required.extend(r.iter().cloned());
        }
        if let Some(d) = v.get("$defs").and_then(Value::as_object) {
            for (k, s) in d {
                defs.insert(k.clone(), s.clone());
            }
        }
    }
    let mut out = Map::new();
    out.insert(
        "$schema".into(),
        Value::String("https://json-schema.org/draft/2020-12/schema".into()),
    );
    out.insert("type".into(), Value::String("object".into()));
    out.insert("properties".into(), Value::Object(properties));
    out.insert("additionalProperties".into(), Value::Bool(false));
    if !required.is_empty() {
        out.insert("required".into(), Value::Array(required));
    }
    if !defs.is_empty() {
        out.insert("$defs".into(), Value::Object(defs));
    }
    Ok(Value::Object(out))
}

/// Validates the table `[targets.extensions.<id>]` against the extension's
/// own schema (`None`: the table must be empty). Unknown keys are errors.
/// Messages start with `extensions.<id>`.
pub fn validate_extension_options(
    id: &str,
    schema: Option<&schemars::Schema>,
    table: &toml::Table,
) -> Result<Map<String, Value>, Vec<String>> {
    let mut schema = match schema {
        Some(s) => s.as_value().clone(),
        None => serde_json::json!({ "type": "object", "properties": {} }),
    };
    if let Some(object) = schema.as_object_mut() {
        object.insert("additionalProperties".into(), Value::Bool(false));
    }
    validate_options(&schema, &toml::Value::Table(table.clone())).map_err(|errors| {
        errors
            .into_iter()
            .map(|e| match e.strip_prefix('/') {
                Some(rest) => format!("extensions.{id}.{}", rest),
                None => format!("extensions.{id}: {e}"),
            })
            .collect()
    })
}

/// Converts a `[targets.options]` table to JSON and validates it against
/// `schema`. Returns the JSON object, or one message per violation
/// (`/path: message`).
pub fn validate_options(
    schema: &Value,
    options: &toml::Value,
) -> Result<Map<String, Value>, Vec<String>> {
    let json = serde_json::to_value(options).map_err(|e| vec![e.to_string()])?;
    let validator = jsonschema::validator_for(schema).map_err(|e| vec![e.to_string()])?;
    let errors: Vec<String> = validator
        .iter_errors(&json)
        .map(|e| {
            let at = e.instance_path().to_string();
            if at.is_empty() {
                e.to_string()
            } else {
                format!("{at}: {e}")
            }
        })
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    match json {
        Value::Object(m) => Ok(m),
        _ => Err(vec!["options must be a table".into()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(JsonSchema)]
    #[allow(dead_code)]
    struct Lang {
        crate_name: Option<String>,
        level: Option<u8>,
    }

    fn merged() -> Value {
        merged_options_schema(&[
            ("common", schemars::schema_for!(CommonOptions)),
            ("lang", schemars::schema_for!(Lang)),
        ])
        .unwrap()
    }

    #[test]
    fn accepts_and_rejects() {
        let s = merged();
        let ok: toml::Value = toml::from_str("validation = 'on'\ncrate_name = 'x'").unwrap();
        let m = validate_options(&s, &ok).unwrap();
        assert_eq!(m["validation"], "on");
        let bad: toml::Value = toml::from_str("validation = 'sometimes'\nbogus = 1").unwrap();
        let errs = validate_options(&s, &bad).unwrap_err();
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(errs.iter().any(|e| e.contains("bogus")), "{errs:?}");
        assert!(
            errs.iter().any(|e| e.starts_with("/validation")),
            "{errs:?}"
        );
    }

    #[test]
    fn duplicate_property_is_rejected() {
        let e = merged_options_schema(&[
            ("a", schemars::schema_for!(CommonOptions)),
            ("b", schemars::schema_for!(CommonOptions)),
        ])
        .unwrap_err();
        assert!(e.contains("validation"), "{e}");
    }
}
