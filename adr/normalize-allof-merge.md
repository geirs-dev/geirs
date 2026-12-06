# An `allOf` merge keeps `required`, annotations and `false`

- **Status:** Accepted.

Flattening `allOf` must not lose information the spec states. A `$ref` with
`required` beside it (OpenAPI 3.1) counts as structure, so it flattens like
`allOf: [$ref, {required}]` and the listed properties become required. When
members define the same property, annotations merge: `readOnly`, `writeOnly`
and `deprecated` are OR-ed, the later `description`, `title` and `default`
win, `examples` concatenate, and `x-*` keys merge with the later value
winning. A property that is `readOnly` in one member and `writeOnly` in
another is `E-ALLOF-CONFLICT`. A `false` member matches no value, so it is
`E-SCHEMA-FALSE` and the schema lowers to a JSON value.
[`allOf`](../docs/ir.md#10-allof)

## Rejected

- **The first definition wins.** A member that marks an inherited property `readOnly` leaves it writable in the client.
- **The later definition replaces the earlier one.** A plain redeclaration drops a `readOnly` flag that the base set.
- **Ignoring `false` members.** The struct accepts values the spec rejects, with no diagnostic.
- **Treating `$ref` plus `required` as a plain alias.** The `required` list is dropped without a diagnostic.
