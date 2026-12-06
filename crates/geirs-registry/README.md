# geirs-registry

The static registry of [geirs](https://github.com/geirs-dev/geirs). It lists
every language plugin and extension compiled into the `geirs` binary.

| Language | Models | Transports |
|---|---|---|
| `go` | `encoding-json-v2` | `nethttp`, `none` |
| `java` | `jackson` | `httpclient`, `none` |
| `kotlin` | `kotlinx-serialization` | `okhttp`, `none` |
| `python` | `pydantic2`, `dataclasses` | `httpx2`, `aiohttp`, `none` |
| `rust` | `serde` | `reqwest`, `none` |
| `swift` | `codable` | `urlsession`, `none` |
| `typescript` | `plain`, `zod`, `valibot` | `fetch`, `none` |

Functions:

- `languages()`, `extensions()` and `registry()` return the registered
  plugins.
- `report()` builds the output of `geirs plugins`.
- `all_selections()` lists every valid language, model and transport
  combination. The crate's tests check each one.

**Add a language:** depend on its crate in `Cargo.toml`, then add its static
to `languages()`. The language lists its own model and transport backends.
Do not list them here.

This is an internal crate of geirs. Its API can change between versions.
