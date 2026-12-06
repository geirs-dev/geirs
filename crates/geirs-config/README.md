# geirs-config

The `geirs.toml` configuration schema of
[geirs](https://github.com/geirs-dev/geirs).

This crate parses and validates the whole file:

- `input`
- `[filter]`: tags, operations, deprecated operations and standalone schemas
- the top-level `[names]` overrides
- each `[[targets]]` entry: `language`, `models`, `transport`, `out`,
  `templates`, `[targets.types]` and `[targets.names]`

Rules:

- Every table rejects unknown fields, except `[targets.options]`. This crate
  keeps that table opaque. The plugin's own options schema checks it later.
- `Config::load` resolves relative paths against the directory of the config
  file.
- `config_json_schema()` returns the schema that `geirs config schema`
  prints.

```rust
let config = geirs_config::Config::load(std::path::Path::new("geirs.toml"))?;
for target in &config.targets {
    println!("{} -> {}", target.language, target.out.display());
}
```

This is an internal crate of geirs. Its API follows the generator's needs and
can change between versions. To get the tool, install the CLI from the
repository: `cargo install --locked --path crates/geirs`.
