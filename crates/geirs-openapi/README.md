# geirs-openapi

The OpenAPI 3.0/3.1 loader of [geirs](https://github.com/geirs-dev/geirs).

The loader reads JSON or YAML into a `Document`. A `Document` holds two
things:

- the raw `serde_json::Value`, with spec order preserved
- a typed model of what the intermediate representation (IR) needs

Every model node records its JSON pointer, so diagnostics point at the exact
place in the spec. The loader reports problems as `Diagnostics` and never
panics on bad input.

```rust
let out = geirs_openapi::load_path(std::path::Path::new("openapi.yaml"));
for diag in out.diagnostics.iter() {
    eprintln!("{} {}: {}", diag.code, diag.pointer.as_deref().unwrap_or("-"), diag.message);
}
let document = out.document; // None when the spec could not be loaded
```

The reasons for an in-house model instead of `oas3`, and for `serde_yaml_ng`,
are in
[loader-own-model-and-yaml](https://github.com/geirs-dev/geirs/blob/main/adr/loader-own-model-and-yaml.md).

This is an internal crate of geirs. Its API can change between versions.
