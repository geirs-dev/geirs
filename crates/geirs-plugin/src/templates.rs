//! Templates: embedded defaults, user overrides, versions and eject.
//!
//! Every embedded template starts with a version line:
//!
//! ```jinja
//! {# geirs:template serde/models.rs.jinja v1 #}
//! ```
//!
//! Bump `vN` whenever the view model the template receives changes (a key
//! added, removed or renamed) or its output changes in a way overrides
//! should pick up. A user override (a file with the same relative path in
//! the target's `templates` directory) that declares an older version, or
//! none, raises `W-TEMPLATE-STALE`.
//!
//! When generated code depends on something only the new version defines
//! (a runtime helper the other files call), an older override would produce
//! broken code. Such a template declares the oldest compatible version:
//!
//! ```jinja
//! {# geirs:template dataclasses/_model_runtime.py.jinja v2 min v2 #}
//! ```
//!
//! and an override older than `min` (or without a version line) fails
//! generation with an error naming the template to re-eject, instead of the
//! `W-TEMPLATE-STALE` hint.
//!
//! Lookup order: the target's `templates` directory, then the embedded
//! defaults. Other files in the override directory are loadable too (for
//! `{% include %}`/`{% import %}` of the user's own partials).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use geirs_core::Diagnostics;
use geirs_core::diag::codes;
use minijinja::value::Kwargs;
use minijinja::{Environment, ErrorKind, UndefinedBehavior, Value};
use serde::Serialize;

use crate::wrap::{WrapStyle, wrap_parts};
use crate::{PluginError, Result};

/// An embedded default template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Template {
    /// Relative path, prefixed with the plugin id
    /// (`serde/models.rs.jinja`). Also the path a user override must have
    /// inside the target's `templates` directory.
    pub name: &'static str,
    /// The template text (`include_str!`).
    pub source: &'static str,
}

/// Parses the `{# geirs:template <name> v<N> [min v<M>] #}` line at the top
/// of a template. Returns `(name, N)`.
pub fn template_version(source: &str) -> Option<(&str, u32)> {
    version_line(source).map(|(name, v, _)| (name, v))
}

/// The oldest override version that still works with the generated code
/// (`min v<M>` on the version line), if the template declares one.
pub fn template_min_version(source: &str) -> Option<u32> {
    version_line(source).and_then(|(_, _, min)| min)
}

fn version_line(source: &str) -> Option<(&str, u32, Option<u32>)> {
    let first = source.lines().next()?.trim();
    let inner = first.strip_prefix("{#")?.strip_suffix("#}")?.trim();
    let mut words = inner.strip_prefix("geirs:template")?.split_whitespace();
    let name = words.next()?;
    let version = |w: Option<&str>| w?.strip_prefix('v')?.parse::<u32>().ok();
    let n = version(words.next())?;
    let min = match words.next() {
        Some("min") => Some(version(words.next())?),
        Some(_) => return None,
        None => None,
    };
    Some((name, n, min))
}

/// The template environment of one target.
#[derive(Debug)]
pub struct TemplateSet {
    env: Environment<'static>,
}

impl TemplateSet {
    /// Builds the environment: embedded `defaults` plus overrides read from
    /// `override_dir` (when set). Raises `W-TEMPLATE-STALE` into `diags` for
    /// overrides older than their default.
    pub fn new(
        defaults: &[Template],
        override_dir: Option<&Path>,
        diags: &mut Diagnostics,
    ) -> Result<Self> {
        let mut overrides = BTreeMap::new();
        if let Some(dir) = override_dir {
            read_dir_recursive(dir, dir, &mut overrides).map_err(|e| PluginError::Template {
                name: dir.display().to_string(),
                message: format!("cannot read the template directory: {e}"),
            })?;
        }
        let mut embedded: BTreeMap<String, &'static str> = BTreeMap::new();
        for t in defaults {
            embedded.insert(t.name.to_owned(), t.source);
        }
        for (name, text) in &overrides {
            let Some(default) = embedded.get(name) else {
                continue;
            };
            let want = template_version(default).map_or(0, |(_, v)| v);
            let have = template_version(text).map(|(_, v)| v);
            if let Some(min) = template_min_version(default)
                && have.is_none_or(|h| h < min)
            {
                let found = have.map_or_else(|| "no version line".to_owned(), |h| format!("v{h}"));
                return Err(PluginError::Template {
                    name: name.clone(),
                    message: format!(
                        "the override is {found}, but the generated code needs v{min} or later of this template (the built-in one is v{want}); re-eject it with `geirs templates eject` and apply your changes again, or delete the override"
                    ),
                });
            }
            match template_version(text) {
                Some((_, have)) if have >= want => {}
                Some((_, have)) => diags.emit_hint(
                    codes::W_TEMPLATE_STALE,
                    name,
                    format!(
                        "template override `{name}` is v{have}; the built-in template is v{want}"
                    ),
                    "compare it with `geirs templates eject` output and update it, then bump its version line",
                ),
                None => diags.emit_hint(
                    codes::W_TEMPLATE_STALE,
                    name,
                    format!(
                        "template override `{name}` has no `{{# geirs:template {name} v{want} #}}` line; the built-in template is v{want}"
                    ),
                    "start the override from `geirs templates eject` output",
                ),
            }
        }
        let overrides = Arc::new(overrides);
        let mut env = Environment::new();
        env.set_undefined_behavior(UndefinedBehavior::Strict);
        env.set_trim_blocks(true);
        env.set_lstrip_blocks(true);
        env.set_keep_trailing_newline(true);
        env.set_auto_escape_callback(|_| minijinja::AutoEscape::None);
        env.add_filter("indent_lines", indent_lines);
        env.add_filter("wrap_call", wrap_call);
        env.add_function("wrap_call", wrap_call);
        env.set_loader(move |name| {
            if let Some(text) = overrides.get(name) {
                return Ok(Some(text.clone()));
            }
            Ok(embedded.get(name).map(|s| (*s).to_owned()))
        });
        Ok(Self { env })
    }

    /// The top-level variables template `name` reads from its view (what
    /// minijinja reports as undeclared: not set, imported or looped inside
    /// the template), without the environment's global functions
    /// (`wrap_call`, `range`, ...). Used by the view-schema check in
    /// `geirs-testkit`.
    pub fn undeclared_variables(&self, name: &str) -> Result<std::collections::BTreeSet<String>> {
        let tpl = self
            .env
            .get_template(name)
            .map_err(|e| template_error(name, &e))?;
        let globals: std::collections::BTreeSet<&str> =
            self.env.globals().map(|(k, _)| k).collect();
        Ok(tpl
            .undeclared_variables(false)
            .into_iter()
            .filter(|v| !globals.contains(v.as_str()))
            .collect())
    }

    /// Renders template `name` with `ctx` (a view model).
    pub fn render(&self, name: &str, ctx: &impl Serialize) -> Result<String> {
        let tpl = self
            .env
            .get_template(name)
            .map_err(|e| template_error(name, &e))?;
        tpl.render(ctx).map_err(|e| template_error(name, &e))
    }
}

fn bad_arg(msg: impl Into<String>) -> minijinja::Error {
    minijinja::Error::new(ErrorKind::InvalidOperation, msg.into())
}

/// `lines | indent_lines(prefix)`: prefixes every non-empty line of a list
/// with `prefix` (a string such as `"\t"`, or a number of spaces). Empty
/// lines stay empty, so no trailing whitespace is produced. Returns a list.
fn indent_lines(
    lines: Vec<String>,
    prefix: Value,
) -> std::result::Result<Vec<String>, minijinja::Error> {
    let prefix = match prefix.as_str() {
        Some(s) => s.to_owned(),
        None => {
            let n = usize::try_from(prefix.clone()).map_err(|_| {
                bad_arg("indent_lines: the prefix is a string or a number of spaces")
            })?;
            " ".repeat(n)
        }
    };
    Ok(lines
        .into_iter()
        .map(|l| {
            if l.is_empty() {
                l
            } else {
                format!("{prefix}{l}")
            }
        })
        .collect())
}

/// `parts | wrap_call(open, close, width, indent="", part_indent=None,
/// close_on_last=false)`, also callable as `wrap_call(parts, open, ...)`.
/// See [`wrap_parts`]; `part_indent` defaults to `indent` plus four spaces.
fn wrap_call(
    parts: Vec<String>,
    open: String,
    close: String,
    width: usize,
    kwargs: Kwargs,
) -> std::result::Result<Vec<String>, minijinja::Error> {
    let indent: Option<String> = kwargs.get("indent")?;
    let part_indent: Option<String> = kwargs.get("part_indent")?;
    let close_on_last: Option<bool> = kwargs.get("close_on_last")?;
    kwargs.assert_all_used()?;
    let indent = indent.unwrap_or_default();
    let part_indent = part_indent.unwrap_or_else(|| format!("{indent}    "));
    Ok(wrap_parts(
        &indent,
        &open,
        &parts,
        &close,
        width,
        WrapStyle {
            part_indent: &part_indent,
            close_on_last: close_on_last.unwrap_or(false),
        },
    ))
}

fn template_error(name: &str, e: &minijinja::Error) -> PluginError {
    let mut message = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        message.push_str(": ");
        message.push_str(&s.to_string());
        source = s.source();
    }
    if let Some(line) = e.line() {
        message.push_str(&format!(" (line {line})"));
    }
    PluginError::Template {
        name: name.to_owned(),
        message,
    }
}

fn read_dir_recursive(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, String>,
) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            read_dir_recursive(root, &path, out)?;
        } else if let Ok(rel) = path.strip_prefix(root) {
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.insert(rel, std::fs::read_to_string(&path)?);
        }
    }
    Ok(())
}

/// Copies templates into `dir` (keeping their relative paths). Refuses to
/// overwrite an existing file unless `force`. Returns the written paths.
pub fn eject_templates(templates: &[Template], dir: &Path, force: bool) -> Result<Vec<PathBuf>> {
    let mut written = Vec::new();
    for t in templates {
        let path = t.name.split('/').fold(dir.to_path_buf(), |p, s| p.join(s));
        if path.exists() && !force {
            return Err(PluginError::Other(format!(
                "{} exists (pass --force to overwrite)",
                path.display()
            )));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| PluginError::Other(e.to_string()))?;
        }
        std::fs::write(&path, t.source).map_err(|e| PluginError::Other(e.to_string()))?;
        written.push(path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Template = Template {
        name: "x/hello.jinja",
        source: "{# geirs:template x/hello.jinja v2 #}\nhello {{ who }}\n",
    };

    #[test]
    fn parses_versions() {
        assert_eq!(template_version(T.source), Some(("x/hello.jinja", 2)));
        assert_eq!(template_min_version(T.source), None);
        assert_eq!(template_version("hello"), None);
        let with_min = "{# geirs:template x/a.jinja v3 min v2 #}\n";
        assert_eq!(template_version(with_min), Some(("x/a.jinja", 3)));
        assert_eq!(template_min_version(with_min), Some(2));
        assert_eq!(
            template_version("{# geirs:template x/a.jinja v3 junk #}"),
            None
        );
    }

    #[test]
    fn override_older_than_min_is_an_error() {
        const M: Template = Template {
            name: "x/rt.jinja",
            source: "{# geirs:template x/rt.jinja v3 min v2 #}\nnew\n",
        };
        let dir = std::env::temp_dir().join(format!("geirs-tpl-min-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("x")).unwrap();
        let write = |text: &str| std::fs::write(dir.join("x/rt.jinja"), text).unwrap();
        for old in [
            "{# geirs:template x/rt.jinja v1 #}\nold\n",
            "old, no version\n",
        ] {
            write(old);
            let mut d = Diagnostics::default();
            let err = TemplateSet::new(&[M], Some(&dir), &mut d)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("x/rt.jinja") && err.contains("needs v2"),
                "{err}"
            );
            assert!(err.contains("geirs templates eject"), "{err}");
        }
        // At `min`: works, with the stale hint.
        write("{# geirs:template x/rt.jinja v2 #}\nok\n");
        let mut d = Diagnostics::default();
        let set = TemplateSet::new(&[M], Some(&dir), &mut d).unwrap();
        assert_eq!(set.render("x/rt.jinja", &()).unwrap(), "ok\n");
        assert_eq!(d.0[0].code, "W-TEMPLATE-STALE");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn override_wins_and_stale_warns() {
        let dir = std::env::temp_dir().join(format!("geirs-tpl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("x")).unwrap();
        std::fs::write(
            dir.join("x/hello.jinja"),
            "{# geirs:template x/hello.jinja v1 #}\nbonjour {{ who }}\n",
        )
        .unwrap();
        let mut d = Diagnostics::default();
        let set = TemplateSet::new(&[T], Some(&dir), &mut d).unwrap();
        let ctx = serde_json::json!({"who": "toi"});
        assert_eq!(set.render("x/hello.jinja", &ctx).unwrap(), "bonjour toi\n");
        assert_eq!(d.len(), 1);
        assert_eq!(d.0[0].code, "W-TEMPLATE-STALE");

        let mut d = Diagnostics::default();
        let set = TemplateSet::new(&[T], None, &mut d).unwrap();
        assert_eq!(set.render("x/hello.jinja", &ctx).unwrap(), "hello toi\n");
        assert!(d.is_empty());
        // Strict undefined: a missing key is an error, not an empty string.
        assert!(set.render("x/hello.jinja", &serde_json::json!({})).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn eject_refuses_to_overwrite() {
        let dir = std::env::temp_dir().join(format!("geirs-eject-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let w = eject_templates(&[T], &dir, false).unwrap();
        assert_eq!(std::fs::read_to_string(&w[0]).unwrap(), T.source);
        assert!(eject_templates(&[T], &dir, false).is_err());
        assert!(eject_templates(&[T], &dir, true).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn set(src: &'static [Template]) -> TemplateSet {
        TemplateSet::new(src, None, &mut Diagnostics::default()).unwrap()
    }

    fn render_inline(src: &str, ctx: serde_json::Value) -> String {
        let name: &'static str = "x/inline.jinja";
        let leaked: &'static [Template] = Box::leak(Box::new([Template {
            name,
            source: Box::leak(src.to_owned().into_boxed_str()),
        }]));
        set(leaked).render(name, &ctx).unwrap()
    }

    #[test]
    fn indent_lines_prefixes_non_empty_lines() {
        let ctx = serde_json::json!({"l": ["a", "", "b"]});
        let out = render_inline(
            "{% for x in l | indent_lines(2) %}[{{ x }}]{% endfor %}",
            ctx.clone(),
        );
        assert_eq!(out, "[  a][][  b]");
        let out = render_inline(
            "{% for x in l | indent_lines(\"\t\") %}[{{ x }}]{% endfor %}",
            ctx,
        );
        assert_eq!(out, "[\ta][][\tb]");
        let out = render_inline(
            "{% for x in [\"é\"] | indent_lines(\"  \") %}{{ x }}{% endfor %}",
            serde_json::json!({}),
        );
        assert_eq!(out, "  é");
    }

    #[test]
    fn builtin_indent_is_spaces_only_and_skips_blank_lines() {
        // The builtin works on a string: `lines | join("\n") | indent(4, true)`.
        let out = render_inline(
            "{{ l | join(\"\\n\") | indent(4, true) }}",
            serde_json::json!({"l": ["a", "", "b"]}),
        );
        assert_eq!(out, "    a\n\n    b");
    }

    #[test]
    fn join_builtin_emits_lines() {
        let out = render_inline(
            "{{ l | join(\"\\n\") }}\n",
            serde_json::json!({"l": ["a", "b"]}),
        );
        assert_eq!(out, "a\nb\n");
    }

    #[test]
    fn wrap_call_filter_and_function() {
        let ctx = serde_json::json!({"p": ["aa", "bb"]});
        let t = "{% for x in p | wrap_call(\"f(\", \")\", W) %}{{ x }}|{% endfor %}";
        // "f(aa, bb)" is 9 bytes.
        assert_eq!(
            render_inline(&t.replace('W', "9"), ctx.clone()),
            "f(aa, bb)|"
        );
        assert_eq!(
            render_inline(&t.replace('W', "8"), ctx.clone()),
            "f(|    aa,|    bb,|)|"
        );
        let t = "{% for x in wrap_call(p, \"f(\", \") {\", 8, indent=\"\", part_indent=\"\\t\", close_on_last=true) %}{{ x }}|{% endfor %}";
        assert_eq!(render_inline(t, ctx), "f(|\taa,|\tbb) {|");
        // Non-ASCII: bytes, not chars ("é" is two bytes).
        let t = "{{ p | wrap_call(\"(\", \")\", 5) | length }}";
        assert_eq!(render_inline(t, serde_json::json!({"p": ["éé"]})), "3");
        assert_eq!(
            render_inline(&t.replace("5)", "6)"), serde_json::json!({"p": ["éé"]})),
            "1"
        );
    }

    const MACROS: Template = Template {
        name: "x/_macros.txt.jinja",
        source: "{# geirs:template x/_macros.txt.jinja v2 min v2 #}\n{% macro hi(who) %}hello {{ who }}{% endmacro %}\n",
    };
    const USER: Template = Template {
        name: "x/page.txt.jinja",
        source: "{# geirs:template x/page.txt.jinja v1 #}\n{% import \"x/_macros.txt.jinja\" as m %}\n{% from \"x/_macros.txt.jinja\" import hi %}\n{{ m.hi(a) }}, {{ hi(b) }}\n",
    };

    #[test]
    fn built_in_macro_file_can_be_imported() {
        let s = set(Box::leak(Box::new([USER, MACROS])));
        let ctx = serde_json::json!({"a": "x", "b": "y"});
        assert_eq!(
            s.render("x/page.txt.jinja", &ctx).unwrap(),
            "hello x, hello y\n"
        );
    }

    #[test]
    fn macro_file_override_is_picked_up_ejected_and_checked() {
        let dir = std::env::temp_dir().join(format!("geirs-tpl-macro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let defaults: &'static [Template] = Box::leak(Box::new([USER, MACROS]));
        // Eject includes the macro file.
        let written = eject_templates(defaults, &dir, false).unwrap();
        assert!(written.iter().any(|p| p.ends_with("_macros.txt.jinja")));
        let path = dir.join("x/_macros.txt.jinja");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), MACROS.source);
        // An override at v2 is used by the (not overridden) importer.
        std::fs::remove_file(dir.join("x/page.txt.jinja")).unwrap();
        std::fs::write(
            &path,
            "{# geirs:template x/_macros.txt.jinja v2 #}\n{% macro hi(who) %}bonjour {{ who }}{% endmacro %}\n",
        )
        .unwrap();
        let mut d = Diagnostics::default();
        let s = TemplateSet::new(defaults, Some(&dir), &mut d).unwrap();
        assert!(d.is_empty());
        let ctx = serde_json::json!({"a": "x", "b": "y"});
        assert_eq!(
            s.render("x/page.txt.jinja", &ctx).unwrap(),
            "bonjour x, bonjour y\n"
        );
        // Older than `min`: generation fails and names the macro file.
        std::fs::write(&path, "{# geirs:template x/_macros.txt.jinja v1 #}\n").unwrap();
        let err = TemplateSet::new(defaults, Some(&dir), &mut Diagnostics::default())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("x/_macros.txt.jinja") && err.contains("needs v2"),
            "{err}"
        );
        // A macro file without `min` and an old version is only a stale hint.
        const SOFT: Template = Template {
            name: "x/_macros.txt.jinja",
            source: "{# geirs:template x/_macros.txt.jinja v3 #}\n{% macro hi(who) %}hello {{ who }}{% endmacro %}\n",
        };
        let soft: &'static [Template] = Box::leak(Box::new([USER, SOFT]));
        let mut d = Diagnostics::default();
        TemplateSet::new(soft, Some(&dir), &mut d).unwrap();
        assert_eq!(d.0[0].code, "W-TEMPLATE-STALE");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn undeclared_variables_lists_view_keys() {
        let s = set(Box::leak(Box::new([USER, MACROS])));
        let v = s.undeclared_variables("x/page.txt.jinja").unwrap();
        assert_eq!(v.into_iter().collect::<Vec<_>>(), ["a", "b"]);
        let s = set(Box::leak(Box::new([Template {
            name: "x/w.jinja",
            source: "{% for l in wrap_call(p, \"(\", \")\", 9) %}{{ l }}{% endfor %}",
        }])));
        let v = s.undeclared_variables("x/w.jinja").unwrap();
        assert_eq!(v.into_iter().collect::<Vec<_>>(), ["p"]);
    }
}
