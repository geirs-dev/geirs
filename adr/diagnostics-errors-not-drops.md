# Report unsupported wire semantics during generation

- **Status:** Accepted.

A client that silently drops a field or changes a request can compile
successfully. When geirs cannot represent a construct that adds or reshapes data,
it reports an error at the source pointer. For a known constraint that only
narrows accepted values, a warning lets generation proceed and tells users which
validation the client omits. CI can promote warnings to errors.
[Input policy and diagnostics](../docs/ir.md#15-supported-ignored-and-unsupported-input)

## Rejected

- **Skipping unknown constructs quietly.** The client compiles but loses data or sends wrong requests.
- **An error for every unsupported keyword, narrowing ones included.** Specs that use `not` or `if` as validation hints would not generate at all.
