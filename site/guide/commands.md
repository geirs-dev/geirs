---
description: "Every geirs command and its flags: init, generate, check, lint, plugins, templates eject, ir and config schema."
---

# Commands

To list the commands, run `geirs --help`. To see the flags of one command,
run `geirs <command> --help` or `geirs help <command>`.

| Command | What it does |
|---|---|
| `geirs init [<spec>] [flags]` | Asks what to generate and writes a `geirs.toml` ([below](#geirs-init)) |
| `geirs generate [-c geirs.toml] [-t <target>] [--url <url>] [--deny-warnings]` | Generates every target in `geirs.toml`, or the targets `-t` names. Deletes files it no longer writes and keeps yours |
| `geirs generate <spec> -l <language> -o <dir>` | Generates one client without a `geirs.toml` |
| `geirs check [-c geirs.toml] [-t <target>] [--url <url>]` | Exits with status 1 when a target's committed output is out of date. Writes nothing; use it in CI |
| `geirs lint <spec> [--deny-warnings] [-v] [--format text\|json]` | Reads a spec and prints its diagnostics, without generating anything |
| `geirs plugins [<language>] [--json]` | Lists the built-in languages and backends, or the options of one language |
| `geirs templates eject <language> [--models <id>] [--transport <id>] [--extension <id>]… <dir>` | Copies the default templates so you can edit them ([Templates](/docs/templates)) |
| `geirs ir dump [<spec>] [-c geirs.toml] [--pretty\|--compact]` | Prints, as JSON, the model geirs builds from a spec ([Debugging generated code](#debugging-generated-code)) |
| `geirs ir schema` | Prints the JSON Schema of what `geirs ir dump` prints |
| `geirs config schema` | Prints the JSON Schema of `geirs.toml` ([Editor completion](./configuration)) |

## `geirs init`

`geirs init` writes `geirs.toml` in the current directory. It asks for:

1. **The spec:** a file named `openapi.*` or `swagger.*` here or one directory
   down, or another path.
2. **The languages:** each one becomes a `[[targets]]` entry.
3. **For each language:** the model backend when there are several, the HTTP
   client (or `none` for models only), the extensions, the name of the package
   (TypeScript, Python and Go) and the output directory.
4. **The tags to keep**, when you want only a part of the spec.
5. **A last confirmation**, to write the file and to run `geirs generate`.

Ctrl-C or Esc stops without writing anything.

If the spec does not exist yet, you can confirm its path anyway. geirs then
names the package after the path (`specs/billing/openapi.yaml` gives
`billing`), and generates nothing until the file exists.

### Flags

A flag answers its question, so geirs doesn't ask it:

| Flag | Effect |
|---|---|
| `-l <language>[,<language>…]` | Sets the languages |
| `-o <dir>` | Sets the output directory. The default is `clients` for one language, and `clients/<language>` for several |
| `--models <id>`, `--transport <id>` | Set the backends |
| `--option <key>=<value>` | Sets a language option |
| `-c <file>` | Writes the configuration to another file |
| `--force` | Overwrites the file if it exists. Without it, `geirs init` asks first, or fails when it can't ask |
| `-y` | Asks nothing |

`-o`, `--models`, `--transport` and `--option` work only with a single
language. Two targets can't share an output directory, or put one inside the
other.

### Without questions

With `-y`, in CI, or without a terminal, `geirs init` asks nothing and generates
nothing. You must pass `-l`. Each language gets its first backends and default
options:

```bash
geirs init openapi.yaml -y -l typescript,python
```

## Select targets with -t

To run `generate` or `check` on some targets only, pass `-t`. Repeat it to
select several:

| `-t` value | Example |
|---|---|
| a language | `rust` |
| a language and its backends | `python/pydantic2` or `python/pydantic2/httpx2` |
| an `out` directory, as written in `geirs.toml` | `clients/rust` |
| a position, counted from 0 | `0` |

Without `-c`, geirs uses the nearest `geirs.toml` or `.geirs.toml`, in the
current directory or a parent.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Success |
| `1` | Diagnostics with errors (or with warnings, under `--deny-warnings`), a stale target, or a fatal error |
| `2` | Command-line usage error |

## Debugging generated code

When the generated code isn't what you expect from the spec, check how
geirs read the spec. `geirs ir dump <spec>` prints, as JSON, the model geirs
builds from the spec before it writes any code. With `-c`, the model
includes your filters and renames. Attach it to a bug report.
