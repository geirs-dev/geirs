# Each extension owns its configuration namespace

- **Status:** Accepted.

The presence of a `[targets.extensions.<id>]` table enables the extension. The
extension owns the schema for that table and a namespace for its templates. Two
extensions can use the same option name independently, and adding one leaves the
language and backend option schemas intact. An empty table enables an extension
with its defaults.
[Plugin guide](../docs/writing-a-plugin.md)

## Rejected

- **`extensions = ["id"]` plus `[targets.options.<id>]`.** The id is written twice, and the shared options schema depends on the list.
- **Extension keys directly in `[targets.options]`.** Keys such as `framework` can collide with plugin options.
