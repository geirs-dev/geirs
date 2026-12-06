# Union membership can fix a model’s tag value

- **Status:** Accepted.

When all applicable union mappings agree on a component’s plain string tag, the
normalizer records the value on the field. A model backend can then supply the tag
during encoding and spare callers a constructor argument whose only valid value is
already known. Conflicting mappings leave the field under caller control. The
plugin contract describes wire behavior and backend exceptions.
[Fixed fields](../docs/writing-a-plugin.md#611-fixed-fields)

## Rejected

- **Reusing `Field.default` for the tag.** Backends treat `default` as documentation. Honoring it would change every default in every spec.
- **Inferring the value in each backend.** Each would re-implement the effective mapping the normalizer already computes.
