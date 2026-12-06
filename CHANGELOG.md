# Changelog

Changes to the `geirs` generator, newest first. Each line is the title of
the pull request that made the change. Versions follow
[SemVer](https://semver.org/): before 1.0, a minor version may change the
generated API. Generated code records the generator version in its header,
and `IR_VERSION` ([`docs/ir.md`](https://github.com/geirs-dev/geirs/blob/main/docs/ir.md)) versions the plugin contract.
Every version is also a [GitHub release](https://github.com/geirs-dev/geirs/releases).

## [Unreleased]
# Changelog

Changes to the `geirs` generator, newest first. Each line is the title of
the pull request that made the change. Versions follow
[SemVer](https://semver.org/): before 1.0, a minor version may change the
generated API. Generated code records the generator version in its header,
and `IR_VERSION` ([`docs/ir.md`](https://github.com/geirs-dev/geirs/blob/main/docs/ir.md)) versions the plugin contract.
Every version is also a [GitHub release](https://github.com/geirs-dev/geirs/releases).

First release.

### Features

- **cli**:
  - `generate`, `check`, `init`, `lint`, `plugins`, `templates eject`, `ir dump`, `ir schema` and `config schema`
  - Fetch the spec over HTTP(S) with `--url`
- **config**:
  - Read `geirs.toml` or `.geirs.toml`, with filters, renames, type overrides and per-target options
  - Default `transport` to the language's own
- **openapi**: Load OpenAPI 3.0 and 3.1, with `$ref`s to local files
- **normalize**:
  - Tagged and untagged unions, `allOf` flattening and polymorphism, recursion, nullable fields
  - Tuples from `prefixItems`
- **plugin**:
  - Streaming responses (SSE and JSON lines) with resume support
  - Template overrides, with a minimum version per template
- **rust**: `serde` models and a `reqwest` client
- **python**: `pydantic2` and `dataclasses` models, `httpx2` and `aiohttp` clients
- **go**: `encoding-json` models and a `nethttp` client
- **typescript**: `plain`, `zod` and `valibot` models and a `fetch` client
- **swift**: `codable` models and a `urlsession` client
- **kotlin**: `kotlinx-serialization` models and an `okhttp` client
- **java**: `jackson` models and an `httpclient` client

For the details of each language, see [Languages](https://github.com/geirs-dev/geirs/blob/main/docs/support-matrix.md).
