# geirs

The command-line interface of [geirs](https://github.com/geirs-dev/geirs), an
OpenAPI 3.0/3.1 client generator. It reads a spec and a `geirs.toml`. It
writes typed models and API clients for Rust, Python, Go, TypeScript, Swift,
Kotlin and Java.

## Install

```sh
# Prebuilt binary, macOS and Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/geirs-dev/geirs/releases/latest/download/geirs-installer.sh | sh
# Prebuilt binary, Windows (PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://github.com/geirs-dev/geirs/releases/latest/download/geirs-installer.ps1 | iex"
# From crates.io, with Rust 1.97 or later
cargo install --locked geirs
```

The documentation is at [geirshq.dev](https://geirshq.dev).

## Quick start

```sh
geirs init                 # asks for the spec, language, backends and output; writes geirs.toml
geirs generate             # from the nearest geirs.toml (this or any parent directory)
geirs check                # in CI: exit 1 when committed clients are stale
```

To generate one client without a config file:

```sh
geirs generate openapi.yaml --language rust --out client
geirs generate openapi.yaml -l go -o client --transport none
```

`--models` and `--transport` default to the language's first backend. The
package name defaults to the spec title plus `client` (`pet-store-client`). Set
it with `--option package=…` (`module` for Go, `crate` for Rust).

## Configure

Add one `[[targets]]` entry per generated client:

```toml
input = "openapi.json"

[filter]
include_tags = ["public"]

[[targets]]
language  = "rust"
models    = "serde"
transport = "reqwest"
out       = "clients/rust"
[targets.options]
crate = "acme-client"

[[targets]]
language  = "python"
models    = "pydantic2"
transport = "httpx2"
out       = "clients/python"
[targets.options]
package = "acme_client"
```

`geirs config schema` prints the JSON Schema of the file. `geirs plugins`
lists every language, model backend, transport and option.

## Commands

| Command | What it does |
|---|---|
| `geirs init [<spec>] [-l <lang>] [--models] [--transport] [-o <dir>] [--option k=v]… [-c <path>] [--force] [-y]` | Write a `geirs.toml` with one target. Interactive on a terminal; otherwise (or with `-y`) it uses flags and defaults only. It validates options before writing |
| `geirs generate [-c geirs.toml] [-t <target>]… [--deny-warnings]` | Generate every target, or some (alias `gen`). Re-running gives byte-identical output. It removes stale generated files and keeps your own |
| `geirs generate <spec> -l <lang> -o <dir> [--models] [--transport] [--option k=v]…` | Generate one client without a config file |
| `geirs check [-c geirs.toml] [-t <target>]…` (or `check <spec> -l … -o …`) | Exit 1 when a target's committed output is out of date, and quote the first changed line of each file. It writes nothing. Use it in CI |
| `geirs plugins [<lang>] [--json]` | List the compiled-in languages and backends. With a language, list its backends and every option (type, default, description) |
| `geirs templates eject <lang> [--models] [--transport] [--force] <dir>` | Copy the default templates so you can customize them |
| `geirs lint [<spec>] [-c geirs.toml] [--deny-warnings] [-v] [--format text\|json]` | Load and normalize a spec, and print diagnostics only (no spec: the config's `input`) |
| `geirs ir dump [<spec>] [-c geirs.toml] [--pretty\|--compact]` / `geirs ir schema` | Print the intermediate representation (IR), or its JSON Schema |
| `geirs config schema` | Print the JSON Schema of `geirs.toml` |

`-t`/`--target` takes one of:

- a 0-based index
- an `out` directory as written in the config
- a language id (`-t python` selects every Python target)
- `language/models[/transport]`

Repeat it to select several targets. geirs checks every selected target's
plugin ids and options before it reads the spec, and reports all problems at
once.

Without `-c`, `generate`, `check`, `lint` and `ir dump` use the nearest
`geirs.toml` in the current directory or a parent. `lint` and `ir dump` do
so only when you give no spec.

Global flags:

- `-q`/`--quiet`: print errors and warnings only
- `--color auto|always|never`: `auto` colors output on a terminal only and
  honors `NO_COLOR` and `CLICOLOR_FORCE`

Exit codes:

- `0`: success
- `1`: diagnostics with errors (or warnings under `--deny-warnings`), a stale
  target or a fatal error
- `2`: command-line usage error

## License

Apache-2.0
