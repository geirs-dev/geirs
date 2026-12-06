# Generated model imports stay stable as files split

- **Status:** Accepted.

Splitting large generated packages makes individual models easier to read. A
shared partition groups mutually dependent types and keeps private hoisted
children with their owner. Each language fits the partition to its module system
and maintains the public import path. Callers can keep importing a model when a
new schema changes its file placement.
[Model layout](../docs/writing-a-plugin.md)

## Rejected

- **One models file per language.** The files are too large to review, and layout differs by language for no visible reason.
- **A `split` option with a size threshold.** It adds a key and a second layout to test in every backend.
- **One file per type.** Types in a cycle would import each other in a cycle, which Go, Swift and Python handle badly.
