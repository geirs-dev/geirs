# The loader bundles local references before normalization

- **Status:** Accepted.

Specs split across files should produce the same kinds of models as single-file
specs. The loader bundles referenced schemas once, preserving shared identity and
recursion, and maps diagnostics back to the source files. This keeps filesystem
access in one place. File loading is confined to the root spec’s directory. Byte
input has no base directory and cannot resolve file references.
[Supported references](../docs/ir.md#15-supported-ignored-and-unsupported-input)

## Rejected

- **Requiring users to bundle first, or a `geirs.toml` switch.** Every split spec would need an extra tool or setting.
- **Resolving external references in the normalizer.** Every pass would need multi-document pointers.
- **Fetching URLs or reading anywhere on disk.** Output would depend on the network, and a spec could read files outside its project.
- **Inlining each referenced schema.** Cycles never end, and a schema used twice becomes two types.
