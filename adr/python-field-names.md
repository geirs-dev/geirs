# Python fields keep a builtin's name unless the class body needs it

- **Status:** Proposed.

A class body resolves its own fields before the builtins. After a field named
`list`, the annotation `tags: list[int]` refers to that field, and the class fails
to load. geirs adds `_` to a field whose name annotations or decorators use, and
to keywords, imported modules and `pydantic.BaseModel` attributes: `list_`,
`from_`, `datetime_`, `copy_`. Every other builtin stays as the spec writes it, so
the common `id` and `type` fields need no alias.

Parameters, functions and modules never shadow a builtin, because ruff reports
them (`A001`, `A002`, `A005`) and generated code has no suppressions. The cost is
that the field `id` and the parameter `id_` differ.
[Python backend](../crates/geirs-lang-python/README.md)

## Rejected

- **`_` after every builtin.** `ship.id_` surprises readers and protects nothing,
  since no annotation uses `id`.
- **`_` after keywords only.** A field named `list` or `str` breaks the fields
  declared after it.
- **Parameters named `id`, with ruff's rule turned off.** Generated code passes the
  strictest linters without suppressions.
