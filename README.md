<p align="center"><img src="site/public/logo.svg" alt="geirs logo" width="96"></p>

# geirs

[![ci](https://github.com/geirs-dev/geirs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/geirs-dev/geirs/actions/workflows/ci.yml)
[![license: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Generate typed API clients from an OpenAPI 3.0 or 3.1 spec.

geirs writes models and a client for Rust, Python, Go, TypeScript, Swift,
Kotlin and Java. The output is plain source code:

- **No runtime dependency.** The few helpers a client needs are written
  into the generated code, so there is no geirs library to install.
- **Lint-clean.** The language's own formatter formats the code, and its
  strictest linters report nothing.
- **Deterministic.** geirs uses templates, not AI, so the same spec and
  config always give the same files.
- **No silent gaps.** When geirs cannot generate part of a spec, it stops
  with an error instead of leaving that part out.

> geirs is pre-1.0: expect the generated API to change between minor
> versions (see the [changelog](CHANGELOG.md)).

## Install

```bash
# Prebuilt binary, macOS and Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/geirs-dev/geirs/releases/latest/download/geirs-installer.sh | sh
# Prebuilt binary, Windows (PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://github.com/geirs-dev/geirs/releases/latest/download/geirs-installer.ps1 | iex"
# From crates.io, with Rust 1.97 or later
cargo install --locked geirs
```

From a checkout, use `cargo install --locked --path crates/geirs`. The
documentation is at [geirshq.dev](https://geirshq.dev).

## Quickstart

Generate one client, no config needed:

```bash
geirs generate openapi.yaml -l python -o client
```

To keep clients in step with the spec, describe them in a `geirs.toml` next
to the spec (`geirs init` writes one for you):

```toml
input = "openapi.yaml"

[[targets]]
language = "python"
models = "pydantic2"
transport = "httpx2"
out = "clients/python"
options = { package = "starbase_client" } # default: the spec title plus `client`
```

```bash
geirs generate   # writes clients/python, a pyproject.toml package
geirs check      # in CI: exits 1 when clients/python is out of date
```

Then use the client:

```python
from starbase_client.client import Client

with Client("https://api.example.com") as client:
    ships = client.list_starships(limit=10)  # list[starbase_client.models.Starship]
```

Add one `[[targets]]` entry per client.

## Commands

| Command | What it does |
|---|---|
| `geirs init` | Asks for the spec, the languages and their backends and output, then writes `geirs.toml` |
| `geirs generate` | Writes every target in `geirs.toml` (or one client from flags) |
| `geirs check` | Exits 1 when the committed output is out of date |
| `geirs lint openapi.yaml` | Lists what the spec uses that geirs cannot generate |
| `geirs plugins` | Lists every language and its model and transport backends |

## Support matrix

Each target is a language plus a model backend and a transport backend.

| Language | Models | Transports |
|---|---|---|
| Rust | `serde` | `reqwest` (async) |
| Python | `pydantic2`, `dataclasses` | `httpx2` (sync and async), `aiohttp` |
| Go | `encoding-json-v2` | `nethttp` |
| TypeScript | `plain`, `zod`, `valibot` | `fetch` (tree-shakeable, one module per operation) |
| Swift | `codable` | `urlsession`, or none (models only) |
| Kotlin (Android, JVM) | `kotlinx-serialization` | `okhttp` (suspend functions, OkHttp 4.12 or 5.x) |
| Java | `jackson` (Jackson 3 or 2) | `httpclient` (`java.net.http`, sync and `CompletableFuture`) |

Every target supports:

- tagged and untagged unions, recursive types and open enums
- fields that tell "absent" apart from `null` (in Go, set
  `nullable = "generic"`)
- multipart and binary bodies, and every parameter style
- API key, HTTP bearer and basic, OAuth 2.0 and OpenID Connect security

Per-feature details are in [`docs/support-matrix.md`](docs/support-matrix.md).

## Using geirs with agents

Coding agents can generate and regenerate clients with geirs instead of
writing them by hand.

The geirs skill gives an agent the quickstart and the common
pitfalls. Install it in Claude Code:

```bash
claude plugin install geirs --marketplace geirs-dev/geirs
```

In Codex:

```bash
codex plugin marketplace add geirs-dev/geirs
codex plugin add geirs@geirs
```

In any other agent that reads [Agent Skills](https://agentskills.io):

```bash
npx skills add geirs-dev/geirs
```

[Coding agents](https://geirshq.dev/guide/agents) covers older versions and
updates. [`llms.txt`](site/public/llms.txt) is a short summary any agent can
read: when to suggest geirs, install, commands, targets.

## Docs

- Guides, from spec to first call:
  [TypeScript](https://geirshq.dev/guide/typescript), [Python](https://geirshq.dev/guide/python),
  [Go](https://geirshq.dev/guide/go), [Swift](https://geirshq.dev/guide/swift),
  [Kotlin](https://geirshq.dev/guide/kotlin), [Java](https://geirshq.dev/guide/java) and
  [Rust](https://geirshq.dev/guide/rust).
- [`docs/config.md`](docs/config.md): every `geirs.toml` key and plugin
  option.
- [`docs/templates.md`](docs/templates.md): template overrides and custom
  plugins.
- [`docs/support-matrix.md`](docs/support-matrix.md): plugins and the
  constructs each supports.
- [`docs/writing-a-plugin.md`](docs/writing-a-plugin.md),
  [`docs/ir.md`](docs/ir.md), [`docs/conformance.md`](docs/conformance.md):
  for plugin authors.

## How geirs is built

Every test spec (a fixture) goes through four kinds of tests:

- snapshot tests, which compare the generated code with a reviewed copy;
- a compile and a strict lint run in each language, with no warnings
  turned off;
- round-trip tests, which decode and re-encode JSON with every model and
  check that nothing changes;
- conformance tests, which call a mock server with every client and check
  each request and response.

The code is written with coding agents, mainly Claude Code and Codex. The
maintainer owns the design: the intermediate representation (IR) that
every plugin reads, the plugin contract and the
[decision records](adr/). The maintainer also reviews every
change before it merges.

## Contributing

Bug reports, specs that break the generator, docs fixes and new plugins are
welcome. [`CONTRIBUTING.md`](CONTRIBUTING.md) covers the setup, the
definition of done and how a change gets merged. Changes made with agents
are welcome on the same terms
([AI-assisted contributions](CONTRIBUTING.md#ai-assisted-contributions)).

- Agents working on this repository start from [`AGENTS.md`](AGENTS.md).
- The design decisions are in [`adr/`](adr/README.md); open work is in the
  [issues](https://github.com/geirs-dev/geirs/issues).
- Questions go to [`SUPPORT.md`](SUPPORT.md). Report security problems
  privately, as [`SECURITY.md`](SECURITY.md) explains.
- Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

Licensed under either of [Apache-2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT), at your option. Unless you state otherwise, any
contribution you submit is dual licensed as above, with no additional terms
or conditions.

### Generated code

The code geirs generates belongs to you. Where it contains material from
geirs (its templates and runtime helpers), you may use, modify and
distribute that material under any terms you choose, with no attribution
and no license notice required. This exception covers only the generated
output, not geirs itself.
