# geirs-lang-rust

The Rust language plugin of [geirs](https://github.com/geirs-dev/geirs)
(`language = "rust"`). It generates a Rust 2021 or 2024 crate, formatted with
rustfmt.

| Selection | Generates |
|---|---|
| `models = "serde"` | serde derives, plus hand-written impls for unions and open enums (serde_json) |
| `transport = "reqwest"` | an async client on reqwest (`src/client.rs`): typed errors, per-operation auth, multipart |
| `transport = "none"` | models only |

Generated layout:

- `Cargo.toml`
- `src/lib.rs`
- `src/models.rs`: the index that re-exports every model
- `src/models/<stem>.rs`: one per unit of the split plan
- `src/model_runtime.rs`: only the helpers the models use
- `src/client.rs`: with `reqwest` only

```toml
[[targets]]
language  = "rust"
models    = "serde"
transport = "reqwest"
out       = "clients/rust"
[targets.options]
crate    = "acme-client"   # default: spec title in kebab case + "-client"
version  = "0.1.0"
edition  = "2024"          # or "2021"
datetime = "chrono"        # "chrono-utc", "time" or "string"
uuid     = "uuid"          # or "string"
map      = "btreemap"      # or "indexmap"
```

This crate is the reference implementation.
[`docs/writing-a-plugin.md`](https://github.com/geirs-dev/geirs/blob/main/docs/writing-a-plugin.md)
walks through it.

This plugin is compiled into the `geirs` command-line tool. It is not published. Use it through `geirs.toml`, not as a library. Its API can change between versions.
