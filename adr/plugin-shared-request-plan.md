# Share request planning where transports make the same choices

- **Status:** Accepted.

Go, Java, Kotlin and Swift use one request plan for operation parameters, bodies
and responses. Language hooks supply type spelling and calling conventions. Rust,
Python and TypeScript keep their own plans where their client APIs differ. All
seven share method naming, and all but TypeScript share each parameter's wire
encoding (`param_encoding`). When wire behavior changes, contributors must check
both the shared planner and transports with their own plans.

A decision moves into `geirs-plugin` when two or more languages make it from the
IR alone. Each language keeps its reserved names, type spellings, argument layout
and rendering. The shared helpers are not contracts: they change with their
callers in one branch and never change a plugin trait, the IR or `CodecContract`.
[Transport guide](../docs/writing-a-plugin.md#81-the-shared-planner-geirs_pluginclient)

Every model backend decodes an untagged union from one plan
(`EmitCtx::untagged_plan`): each variant's JSON kinds and object shapes, and
whether the keys decide the order. Backends spell the plan in their runtime's
words. TypeScript schemas name the keys of decoded values through the same
walk, and pydantic counts members its `|` union merges as one.
[Untagged unions](../docs/writing-a-plugin.md#65-untagged-unions)

Python's model backends use one model plan for tagged union classes, their
members and field names, and shared variants. Each backend supplies its own
reserved names, codecs, validation and rendering.
[Python model plan](../crates/geirs-lang-python/src/model_plan.rs)

## Rejected

- **One copy per language.** A fix to a shared rule lands seven times, and the copies drift.
- **All seven languages on one plan.** Rust, Python and TypeScript would need more hooks than shared logic.
- **Sharing the credential rows.** Go and the other three spell scheme names differently, so they are not one rule.
- **A second Python generator for `aiohttp`.** It is a copy that must follow every `httpx2` change. One generator with a flavor per transport covers both.
