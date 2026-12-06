# geirs-normalize

The normalizer of [geirs](https://github.com/geirs-dev/geirs). It turns an
OpenAPI `Document` (from `geirs-openapi`) and the config into the
intermediate representation (IR, from `geirs-core`).

It runs these passes in order:

1. `resolve`: `$ref` resolution and cycle detection
2. `nullable`: nullability folding
3. `allof`: `allOf` unwrapping, flattening and distribution
4. `unions`: union classification
5. `hoist`: hoisting inline schemas under deterministic names
6. `filter`: tag and operation filters, pruning and standalone schemas. Then
   `usage` marks where each type travels (JSON, form, parameter).
7. `overrides`: `[names]` and `x-geirs-name`
8. `validate`: final checks

The normalizer reports every unsupported construct as a diagnostic. It never
drops one silently
([diagnostics-errors-not-drops](https://github.com/geirs-dev/geirs/blob/main/adr/diagnostics-errors-not-drops.md)).

```rust
let options = geirs_normalize::Options::from_config(&config);
let (output, diagnostics) = geirs_normalize::normalize_path(spec_path, &options);
```

This is an internal crate of geirs. Its API can change between versions.
