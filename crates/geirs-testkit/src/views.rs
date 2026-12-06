//! The view-schema check for template tests.
//!
//! A per-construct template reads a *view* (names, type expressions,
//! booleans) built in Rust. [`assert_view`] keeps the two in step: every
//! top-level variable the template reads must be a key of the view, and
//! every top-level key of the view must be read by the template (dead view
//! fields are errors, unless listed in `allow_unused`). It then renders the
//! template under strict undefined and returns the output.
//!
//! ```ignore
//! let set = TemplateSet::new(TEMPLATES, None, &mut Diagnostics::default())?;
//! let out = geirs_testkit::views::assert_view(&set, "serde/struct.rs.jinja", &view, &[]);
//! ```
//!
//! Only top-level keys are checked: a template that reads `f.name` for each
//! `f` of `fields` references `fields`, not the keys of the field views.

use std::collections::BTreeSet;

use geirs_plugin::TemplateSet;
use serde::Serialize;

/// Checks `view` against template `template` and renders it.
///
/// `allow_unused` lists view keys the template intentionally does not read
/// (for example a key only an override may use). Errors name the template
/// and the offending key.
fn check_view(
    set: &TemplateSet,
    template: &str,
    view: &impl Serialize,
    allow_unused: &[&str],
) -> Result<String, String> {
    let value = serde_json::to_value(view)
        .map_err(|e| format!("template `{template}`: the view does not serialize: {e}"))?;
    let serde_json::Value::Object(map) = value else {
        return Err(format!(
            "template `{template}`: the view must serialize to a map of named keys"
        ));
    };
    let provided: BTreeSet<&str> = map.keys().map(String::as_str).collect();
    let read = set
        .undeclared_variables(template)
        .map_err(|e| e.to_string())?;
    let missing: Vec<&str> = read
        .iter()
        .map(String::as_str)
        .filter(|k| !provided.contains(k))
        .collect();
    if let Some(key) = missing.first() {
        return Err(format!(
            "template `{template}` reads `{key}`, which the view does not provide (missing: {})",
            missing.join(", ")
        ));
    }
    let dead: Vec<&str> = provided
        .iter()
        .copied()
        .filter(|k| !read.contains(*k) && !allow_unused.contains(k))
        .collect();
    if let Some(key) = dead.first() {
        return Err(format!(
            "the view has key `{key}`, which template `{template}` never reads (unused: {}); \
             remove it or list it in `allow_unused`",
            dead.join(", ")
        ));
    }
    set.render(template, view).map_err(|e| e.to_string())
}

/// Checks `view` against `template`, panicking with a message that names the key; returns the rendered text.
#[track_caller]
pub fn assert_view(
    set: &TemplateSet,
    template: &str,
    view: &impl Serialize,
    allow_unused: &[&str],
) -> String {
    match check_view(set, template, view, allow_unused) {
        Ok(out) => out,
        Err(e) => panic!("{e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geirs_core::Diagnostics;
    use geirs_plugin::Template;

    static T: &[Template] = &[Template {
        name: "t/x.jinja",
        source: "{# geirs:template t/x.jinja v1 #}\n{{ name }}{% for f in fields %} {{ f.n }}{% endfor %}\n",
    }];

    fn set() -> TemplateSet {
        TemplateSet::new(T, None, &mut Diagnostics::default()).unwrap()
    }

    #[test]
    fn matching_view_renders() {
        let v = serde_json::json!({"name": "A", "fields": [{"n": "x"}, {"n": "y"}]});
        assert_eq!(assert_view(&set(), "t/x.jinja", &v, &[]), "A x y");
    }

    #[test]
    fn missing_key_names_template_and_key() {
        let v = serde_json::json!({"name": "A"});
        let e = check_view(&set(), "t/x.jinja", &v, &[]).unwrap_err();
        assert!(e.contains("t/x.jinja") && e.contains("`fields`"), "{e}");
    }

    #[test]
    fn dead_key_is_an_error_unless_allowed() {
        let v = serde_json::json!({"name": "A", "fields": [], "extra": 1});
        let e = check_view(&set(), "t/x.jinja", &v, &[]).unwrap_err();
        assert!(e.contains("t/x.jinja") && e.contains("`extra`"), "{e}");
        assert_eq!(
            check_view(&set(), "t/x.jinja", &v, &["extra"]).unwrap(),
            "A"
        );
    }

    #[test]
    fn nested_key_errors_come_from_strict_rendering() {
        let v = serde_json::json!({"name": "A", "fields": [{"m": "x"}]});
        let e = check_view(&set(), "t/x.jinja", &v, &[]).unwrap_err();
        assert!(e.contains("t/x.jinja"), "{e}");
    }

    #[test]
    fn non_map_view_and_unknown_template_fail() {
        assert!(check_view(&set(), "t/x.jinja", &1, &[]).is_err());
        let e = check_view(&set(), "t/none.jinja", &serde_json::json!({}), &[]).unwrap_err();
        assert!(e.contains("t/none.jinja"), "{e}");
    }
}
