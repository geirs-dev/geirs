# geirs-plugin

The plugin contracts and the generation pipeline of
[geirs](https://github.com/geirs-dev/geirs).

A *target* is one `[[targets]]` entry in `geirs.toml`. It combines one
language plugin, one of its model backends and one of its transport backends
(or `transport = "none"`).

| Role | Trait | Owns |
|---|---|---|
| language | `LanguagePlugin` | naming (`Naming`), type mapping (`TypeMapper`), project files, file headers, the formatter hook |
| model backend | `ModelBackend` | type declarations and their (de)serialization; exposes a `CodecContract` |
| transport backend | `TransportBackend` | the client: requests, auth, errors; sees the models only through `CodecContract` |
| extension | `Extension` | optional add-ons at named hook points |

`generate` runs the pipeline and returns a virtual file tree (`Output`).
`write_output` writes the tree with a manifest. The manifest lets it remove
stale generated files and leave your own files alone.

Plugins receive an `EmitCtx`. It holds:

- the target's copy of the intermediate representation (IR)
- validated options
- type overrides
- the minijinja template environment
- a diagnostics sink

Guide:
[`docs/writing-a-plugin.md`](https://github.com/geirs-dev/geirs/blob/main/docs/writing-a-plugin.md).
`geirs-lang-rust` is the worked example. Design:
[plugin-language-model-transport](https://github.com/geirs-dev/geirs/blob/main/adr/plugin-language-model-transport.md),
[plugin-minijinja-templates](https://github.com/geirs-dev/geirs/blob/main/adr/plugin-minijinja-templates.md).

This is an internal crate of geirs. Its API can change between versions.
