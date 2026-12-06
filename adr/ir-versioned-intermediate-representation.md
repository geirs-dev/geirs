# Plugins consume a versioned intermediate representation

- **Status:** Accepted.

The normalizer resolves references, names inline types and classifies unions once
for every language. Plugins receive the same intermediate representation (IR),
including after target-specific filtering and renaming. This lets a fix to OpenAPI
interpretation reach every backend through one change.

Changing the serialized shape, even by adding an optional field, requires an IR
version bump and coordinated plugin updates.
[IR contract](../docs/ir.md)

## Rejected

- **Plugins read the OpenAPI document directly.** Each plugin repeats the resolution rules, and the copies drift apart. Anonymous schemas have no name for nominal targets.
