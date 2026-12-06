# Generated Python passes ty with its strict rules and `mypy --strict`

- **Status:** Accepted.

Every unit of the Python toolchain session passes `ruff check`, `ty check` with its
strict rules as errors, and `mypy --strict`, once per supported Python version. The
generated `pyproject.toml` configures the same rules, so users who run either
checker get the same result. Pyright does not gate the output. Files that use a
deprecated type keep a pyright pragma for editors, and no check verifies it.
[Toolchain versions](../CONTRIBUTING.md)

## Rejected

- **pyright, ty and `mypy --strict` together.** pyright needs a Node runtime,
  batching and heap limits that no other tool needs.
- **ty alone.** It misses implicit re-exports and returned `Any`, which users who
  run `mypy --strict` then find.
- **pyright and `mypy --strict`.** It keeps the Node dependency and loses ty's
  soundness rules.
