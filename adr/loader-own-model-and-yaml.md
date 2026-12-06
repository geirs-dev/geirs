# The loader preserves the input needed for diagnostics

- **Status:** Accepted.

geirs owns its OpenAPI model because a general-purpose parser can discard a
keyword before the normalizer sees it. The loader keeps the ordered input
alongside typed nodes with JSON pointers. This lets one normalizer handle both
OpenAPI 3.0 and 3.1 and report unsupported constructs at their source. Supporting
a new construct can require changes to both the loader and the normalizer.

YAML decoding must preserve unquoted enum values such as `yes` and `off` as
strings. This requirement drove the choice of `serde_yaml_ng`.
[Loader](../crates/geirs-openapi/README.md)

## Rejected

- **The `oas3` crate.** It models 3.1 only, loses `nullable` and `propertyNames`, keeps no source location and drops keywords it does not model.
- **`serde-saphyr` for YAML.** It follows YAML 1.1 and reads `yes` as `true`, which corrupts enum values. `serde_yaml` is archived.
- **`miette` and line/column positions.** Diagnostics point at JSON pointers, which stay stable when a file is reformatted. Neither parser exposes positions.
