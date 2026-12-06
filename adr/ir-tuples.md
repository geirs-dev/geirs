# A tuple is a fixed-length array type of its own

- **Status:** Accepted.

`prefixItems` lowers to `TypeKind::Tuple`: a JSON array of exactly N typed
positions. A plugin that does not know the kind fails to compile on a
non-exhaustive `match`, so no backend writes the wrong wire form by accident. Most
specs leave the length open, so geirs generates the fixed-length tuple and warns
with `W-TUPLE-LENGTH-FIXED` that arrays of other lengths fail to decode. A
variadic tail is an error, because Go, Kotlin and Java cannot express it.
[Tuple contract](../docs/ir.md#tuple)

## Rejected

- **An array of the union of the position types.** The type no longer says which
  position holds what, and clients can send arrays the server rejects.
- **A struct flagged "encode as an array".** A plugin that ignores the flag
  compiles and writes objects on the wire.
- **An error for every tuple without a pinned length.** Most real specs would
  not generate.
