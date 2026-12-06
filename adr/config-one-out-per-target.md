# Each target owns an output directory

- **Status:** Accepted.

Two targets can use the same language with different backends or options. Their
output directories distinguish them for selection and regeneration. Each directory
has one manifest that identifies the files geirs may remove on the next run.
Sharing a directory would let one target delete the other’s files, and so would nesting one inside the other.
`Config::load` rejects an `out` that equals or contains another target’s `out`. It compares the resolved paths, following symlinks in the part that exists.
[Target configuration](../docs/config.md)

## Rejected

- **One target per language.** Projects need two clients in one language.
- **A `name` key per target.** It adds a config key for what a unique `out` already identifies.
