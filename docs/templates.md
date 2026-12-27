# Templates

geirs writes every file from a template, and you can replace any of them.
Try the configuration first. Options, type overrides and renames
([`geirs.toml` reference](config.md)) keep working when you upgrade geirs.
Check your template overrides after each upgrade.

Plugins render their output with [minijinja](https://docs.rs/minijinja)
templates. geirs makes the decisions (names, types, nullability, imports) in
Rust. It passes them to the template as a small *view*. The template only
lays them out. [plugin-minijinja-templates](https://github.com/geirs-dev/geirs/blob/main/adr/plugin-minijinja-templates.md) gives the reason for this
split.

## Ejecting the default templates

To customize a template, copy the defaults of a language and its backends
into a directory. A backend is the plugin that writes models or the
transport code.

```bash
geirs templates eject python overrides --models pydantic2 --transport httpx2
```

The command writes one directory per plugin:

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

The Python, Rust, Go, Kotlin and Swift transports emit their helpers in a
transport runtime file, beside the model backend's model runtime file. If you have
an older client template override, re-eject the transport templates and port
any helper changes to the transport runtime template.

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
finished strings (`ty`, `alias`, `doc`). The decisions behind them stay in
Rust: names, types, escaping and which constraints apply.

When a template's text moves into another template, geirs marks the old one
`min`. For example, `class.py.jinja` no longer writes structs. geirs reports
an older copy of it as an error, so your copy cannot stop working without you
noticing.

TypeScript works differently. Biome's layout depends on line width, and
geirs applies that layout itself. `struct.ts.jinja` has one copy per model
backend (`plain`, `zod`, `valibot`). It receives each property as finished
text (`doc`, `decl`) and only frames the `interface`. geirs builds the codecs
and the `zod` and `valibot` schemas in Rust.

## Upgrading your templates

The language's formatter (ruff, rustfmt, gofmt, Biome) formats the output of
your templates too.

When an upgrade changes a template's view, the version in its first line goes
up, and geirs warns `W-TEMPLATE-STALE` for your copy. Eject the new default and
port your change to it.

A template that other generated files depend on, such as a runtime that the
models call, can also declare `min vN` on its first line. geirs reports a
copy older than `vN` as an error, not a warning, because the output would not
work with it.

## Using template helpers

Besides minijinja's built-in filters, templates use two helpers:

- `lines | indent_lines(prefix)` indents each line.
- `parts | wrap_call(open, close, width)` writes the parts on one line when
  they fit in `width` bytes, and one part per line otherwise.

To share macros, import a macro file with
`{% import "<dir>/_macros.<ext>.jinja" as m %}`. Eject and override macro
files like any other template. For details, see
`docs/writing-a-plugin.md` §10.

## Writing a custom backend or language

A model backend (for example `msgspec` next to `pydantic2`), a transport or a
whole language is a Rust crate in this workspace. Register it in
`crates/geirs-registry`. For an example transport, see
`crates/geirs-lang-python/src/transports/aiohttp`.

Plugins never read OpenAPI. They receive the normalized intermediate
representation ([`ir.md`](https://github.com/geirs-dev/geirs/blob/main/docs/ir.md)). They talk to each other through the
`CodecContract`. For the guide and the tests every plugin must pass, see
[`writing-a-plugin.md`](https://github.com/geirs-dev/geirs/blob/main/docs/writing-a-plugin.md).

geirs does not support plugins outside the workspace, such as a plugin in a
separate process.
