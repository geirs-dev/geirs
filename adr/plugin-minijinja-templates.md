# Users can override versioned templates at generation time

- **Status:** Accepted.

Plugin authors compute names, types and imports in Rust and pass a view to a
MiniJinja template. Loading templates at generation time lets users customize file
layout without rebuilding geirs. The view and the helpers an override calls become
compatibility commitments. Template versions flag stale overrides, and a minimum
version blocks an override that would emit incompatible code.
[Template guide](../docs/templates.md)

## Rejected

- **A compile-time engine such as askama.** Templates are compiled in, so users cannot override them.
- **Only a warning (`W-TEMPLATE-STALE`) for a stale override.** It is easy to miss, and the generated code then calls something the override lacks.
