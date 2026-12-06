# The normalizer chooses the wire representation of a union

- **Status:** Accepted.

Many specs encode a tag in the variants without declaring a discriminator. The
normalizer gives an explicit discriminator precedence, then looks for an
unambiguous tag in the wire shape. Every language receives that classification.

For overlapping untagged object variants, generated decoders prefer a match that
preserves more top-level keys. Ties and differences visible only in nested data
can still yield different interpretations. The contract specifies the rules and
backend exceptions.

A base schema with a `discriminator` and no `oneOf` is a union of the schemas
that extend it through `allOf`. It lowers to the same internally tagged union, so
plugins need no notion of inheritance. Subtypes stay ordinary structs that
callers can build directly. `x-geirs-inherit: false` turns this off.
[Union classification and decoding](../docs/ir.md#7-unions)

## Rejected

- **A `oneOf` without a `discriminator` is always untagged.** Decoding is slow and ambiguous, and Swift and Go cannot express it idiomatically.
- **Reading every `{tag, content}` pair as adjacent, or every one as internal.** Adjacent breaks object payloads that are internal on the wire. Internal wraps scalar payloads in a struct nobody asked for.
- **The first variant that decodes wins.** Object decoders ignore unknown keys, so a variant with fewer required keys takes the value and drops fields.
- **Rejecting unknown keys while trying variants.** A value that decodes today fails when the server adds a field.
- **Sorting variants in the IR, most specific first.** Go does not check required keys, and optional properties leave cases no fixed order solves.
- **Choosing between array variants by their items.** Only Go does it today. A guard that reads every item costs a pass per encode, and the first array variant already decodes what its items allow.
- **Decoding every variant and comparing the results.** A recursive union decodes the same value at every level, which takes exponential time.
- **pydantic's smart mode alone, or its lax mode on ties.** Smart mode counts nested fields and is exponential on recursion. Lax mode reads `"1"` as an integer.
- **Generating a plain struct for an `allOf` base with a `discriminator`, or rejecting it.** The first cannot decode or send a subtype. The second leaves a common idiom unusable.
- **A new IR construct for inheritance.** Every plugin would need a new arm for what a tagged union already expresses.
- **Accepting a nested union that reuses a tag an enclosing union already reads, and guarding it in each decoder.** Such a value can never decode past the first level, and each language would fail it differently. The normalizer rejects it with `E-UNION-NESTED-INVALID`.
