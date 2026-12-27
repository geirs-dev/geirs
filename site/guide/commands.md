---
description: "Every geirs command and its flags: init, generate, check, lint, plugins, templates eject, ir and config schema."
---

# Commands

To list the commands, run `geirs --help`. To see the flags of one command,
run `geirs <command> --help` or `geirs help <command>`.

| Command | What it does |
|---|---|
| `geirs init [<spec>] [-l <language>[,<language>…]] [-o <dir>] [-c <file>] [--force] [-y]` | Writes a `geirs.toml` with one target per language. On a terminal outside CI, it asks for anything you leave out ([below](#geirs-init)) |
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

On a terminal with no CI variable set (such as `CI` or `GITHUB_ACTIONS`),
`geirs init` asks these questions one by one:

1. the spec: a file named `openapi.*` or `swagger.*` found here or one
   directory down, or another path. If the path does not exist yet, you can
   confirm it anyway. geirs then takes a default name for the required
   options from the path (`specs/billing/openapi.yaml` → `billing`). geirs
   generates nothing until the file exists;
2. the languages, any number of them: one `[[targets]]` entry each;
3. for each language: the model backend (when it has several), the HTTP
   client (or `none` for models only), the extensions that support it
   (TypeScript: `tanstack-query`, `pinia-colada`), its required options
   (checked as you type) and the output directory;
4. whether to keep only some of the spec's tags (`[filter] include_tags`);
5. a summary, then whether to write the file and to run `geirs generate`.

A flag answers its question. `-l` skips the languages question, `-o` skips
the output directory question, and `--option key=value` skips the question
for that option. `--models`, `--transport`, `--out` and `--option` work only
with a single language. The output directory is `clients` for one language
and `clients/<language>` for several. Two targets can't share a directory or
nest one in the other. Ctrl-C or Esc stops without writing anything.

`geirs init` writes `geirs.toml` in the current directory. `-c <file>` writes
it elsewhere. If the file already exists, `geirs init` fails unless you pass
`--force`, which overwrites it.

With `-y`, in CI, or without a terminal, `geirs init` asks nothing. You must
pass `-l`. Each language gets its first backends and default options, and
geirs generates nothing.

```bash
geirs init openapi.yaml -y -l typescript,python
```

## Select targets with -t

The `-t` flag of `generate` and `check` accepts a language (`rust`),
`language/models[/transport]`, an `out` directory as written in `geirs.toml`,
or a 0-based index (the first target is 0). Repeat `-t` to select several
targets. Without `-c`, geirs uses the nearest `geirs.toml` or `.geirs.toml` in the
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
