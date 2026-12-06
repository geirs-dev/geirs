# Fixtures pin untagged decoding with authored round-trip cases

- **Status:** Accepted.

Untagged unions decode by best fit, and each language implements it on its
own. The round-trip generator builds one value per variant, so it never tests
a value that two variants fit, a missing or unknown key, or a tie. A fixture
can add such values in a `cases.json` beside its spec, in the round-trip case
format. `geirs-testkit` checks the file and appends its cases to the generated
ones, so every language's round-trip runner checks them with no change. Each
case states the expected result once, for every language.
[Round-trip runner](../docs/writing-a-plugin.md#11-tests-all-required)

## Rejected

- **Generating overlap values from the variant shapes.** The generator would repeat the decode rule it tests, and the useful values depend on intent.
- **A separate decode-only format.** Every language would need a second runner, while the round-trip runner already checks decode and re-encode.
- **A `variant` field naming the expected variant.** The re-encoded keys already show which variant won wherever the choice is visible on the wire. Reading the variant back needs one bespoke check per language.
- **Hand-written decode tests in each language.** They drift apart, and a new language has nothing to check against.
