# geirs-core

The core types of [geirs](https://github.com/geirs-dev/geirs), shared by
every other crate. Its main part is the intermediate representation (IR): a
language-neutral description of an API. The IR sits between the OpenAPI
loader and the language plugins.

The IR is fully resolved and deterministic:

- Every `$ref` is resolved, and every type has a name.
- Nullability is folded into explicit flags.
- Unions are classified by tag style.
- Maps are `IndexMap`s in spec order, so output never depends on hashing.

Plugins never see raw OpenAPI. They see only the IR. The type docs mark the
rules plugins can rely on as **Invariant**. The normalizer guarantees them.

The crate also holds these modules:

- `diag`: diagnostics types
- `name`: names
- `features`: feature flags
- `visit`: a visitor

Every type derives `Serialize`, `Deserialize` and `JsonSchema`.
`ir_json_schema()` returns the schema that `geirs ir schema` prints.

Reference: [`docs/ir.md`](https://github.com/geirs-dev/geirs/blob/main/docs/ir.md).

This is an internal crate of geirs. Its API can change between versions.
