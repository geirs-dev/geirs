# Changelog

Changes to the `geirs` generator, newest first. Each line is the title of
the pull request that made the change. Versions follow
[SemVer](https://semver.org/): before 1.0, a minor version may change the
generated API. Generated code records the generator version in its header,
and `IR_VERSION` ([`docs/ir.md`](https://github.com/geirs-dev/geirs/blob/main/docs/ir.md)) versions the plugin contract.
Every version is also a [GitHub release](https://github.com/geirs-dev/geirs/releases).

## [0.2.1](https://github.com/geirs-dev/geirs/compare/v0.2.0...v0.2.1) - 2026-12-28

### Bug fixes

- **deps**: Update `serde_json` to 1.0.157, which fixes RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659, by @manawasp in [#22](https://github.com/geirs-dev/geirs/pull/22)
- **deps**: Update `serde` to 1.0.230. `cargo install geirs` no longer warns about yanked packages, by @manawasp in [#22](https://github.com/geirs-dev/geirs/pull/22)

Generated code is the same as in 0.2.0.

[View changes on GitHub](https://github.com/geirs-dev/geirs/compare/v0.2.0...v0.2.1)

## [0.2.0](https://github.com/geirs-dev/geirs/compare/v0.1.0...v0.2.0) - 2026-12-27

### Breaking changes

- Name packages after the spec title, add a plugin and guides - by @manawasp in [#10](https://github.com/geirs-dev/geirs/pull/10) in [#10](https://github.com/geirs-dev/geirs/pull/10)
Command-line users without an explicit name get a new
package name in TypeScript, Python and Go (pet-store becomes
pet-store-client).

### Features

- **python**: Keep id, type and other safe builtins as field names - by @manawasp in [#19](https://github.com/geirs-dev/geirs/pull/19) in [#19](https://github.com/geirs-dev/geirs/pull/19)

### Bug fixes

- **plugin**: Keep the base letter of accents in default package names - by @manawasp in [#16](https://github.com/geirs-dev/geirs/pull/16) in [#16](https://github.com/geirs-dev/geirs/pull/16)
- **site**: Take the playground's geirs version from the changelog - by @manawasp in [#18](https://github.com/geirs-dev/geirs/pull/18) in [#18](https://github.com/geirs-dev/geirs/pull/18)

[View changes on GitHub](https://github.com/geirs-dev/geirs/compare/v0.1.0...v0.2.0)

## [0.1.0](https://github.com/geirs-dev/geirs/releases/tag/v0.1.0) - 2026-12-07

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
