# An integer with `minimum: 0` is unsigned, unless the config turns that off

- **Status:** Accepted.

An integer is unsigned for the `uint*` formats and for any `minimum` of 0 or more.
Integer enums follow the same rule. This keeps the output users already have, such
as `u32` in Rust. A spec whose `minimum: 0` means a signed count sets
`[normalize] unsigned_from_minimum = false`. Apart from this rule, constraints never
change the type a value maps to.
[Integer mapping](../docs/ir.md#5b-constraints)

## Rejected

- **`minimum >= 0` always unsigned, with no opt-out.** A spec could not keep a
  signed type.
- **Only `uint*` formats, with a key that opts in to the `minimum` rule.** Every
  existing user's Rust output would change from `u32` to `i32`.
