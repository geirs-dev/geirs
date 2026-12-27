# Templates

geirs writes every file from a template, and you can replace any of them.
Try the configuration first. Options, type overrides and renames
([`geirs.toml` reference](config.md)) keep working when you upgrade geirs.
Check your template overrides after each upgrade.

Templates use the [minijinja](https://docs.rs/minijinja) syntax. A template
changes the layout of the code, not the decisions behind it: geirs chooses the
names, types, nullability and imports, and passes them to the template as a
small *view*. The
[design record](https://github.com/geirs-dev/geirs/blob/main/adr/plugin-minijinja-templates.md)
gives the reason.

## Ejecting the default templates

To customize a template, copy the defaults of a language, its model backend
and its transport into a directory:

```bash
geirs templates eject python overrides --models pydantic2 --transport httpx2
```

The command writes one directory for the language and one for each backend:

```text
overrides/python/pyproject.toml.jinja
overrides/pydantic2/struct.py.jinja
overrides/pydantic2/_macros.py.jinja
overrides/httpx2/client.py.jinja
overrides/httpx2/_transport_runtime.py.jinja
...
```

Then set `templates` in the target to that directory:

```toml
[[targets]]
language  = "python"
models    = "pydantic2"
transport = "httpx2"
out       = "clients/python"
templates = "overrides"
```

Keep only the files you change. geirs uses the defaults for the rest.

## Reading a template's view

The first line of each template gives its name and view version. The
comment under it lists the keys the template receives. Read it before you edit
the template:

```jinja
{# geirs:template pydantic2/struct.py.jinja v2 #}
{#- View: name, base (the base class expression), deprecated_message ("" or the finished literal of
    the `typing_extensions.deprecated` argument), doc (finished docstring lines, unindented, may be
    empty), extra ("ignore" or "allow"), revalidate (`revalidate_instances="always"`), bytes (base64
    JSON for `bytes` fields), fields: [{name, ty, optional, nullable, alias, constraint_args,
    read_only, deprecated_message, doc}] (see `_macros.py.jinja`). A struct with neither docstring
    nor fields still has the config line, so the body is never empty. -#}
{% import "pydantic2/_macros.py.jinja" as m %}
# {{ name }}: generated, do not subclass.
{% if deprecated_message %}
@typing_extensions.deprecated({{ deprecated_message }})
{% endif %}
class {{ name }}({{ base }}):
...
```

The pydantic backend splits a struct in two templates:

- `struct.py.jinja` lays out the class: the decorator, the docstring,
  `model_config`, then the fields.
- `_macros.py.jinja` writes one field.

To change how geirs writes a field, override only the macro file. Each field
arrives as flags (`optional`, `nullable`, `read_only` and so on) and
finished strings (`ty`, `alias`, `doc`).

In TypeScript, you can change less. `struct.ts.jinja` receives each property as
finished text (`doc`, `decl`) and only frames the `interface`. Templates don't
control the codec functions or the `zod` and `valibot` schemas of each type.

## Upgrading your templates

The language's formatter (ruff, rustfmt, gofmt, Biome) formats the output of
your templates too.

An upgrade of geirs can change a template's view. The version in its first line
then goes up, and your copy is out of date:

- geirs warns `W-TEMPLATE-STALE` when your copy may still work.
- geirs stops with an error when the output would not work.

In both cases, eject the new default and port your change to it.

## Using template helpers

Besides minijinja's built-in filters, templates use two helpers:

- `lines | indent_lines(prefix)` indents each line.
- `parts | wrap_call(open, close, width)` writes the parts on one line when
  they fit in `width` bytes, and one part per line otherwise.

To share macros, import a macro file with
`{% import "<dir>/_macros.<ext>.jinja" as m %}`. Eject and override macro
files like any other template.

## Adding a backend or a language

Templates can't add a backend or a language. Those are Rust crates in the geirs
repository, and geirs does not load plugins from outside it. To write one, see
[Writing a plugin](https://github.com/geirs-dev/geirs/blob/main/docs/writing-a-plugin.md).
