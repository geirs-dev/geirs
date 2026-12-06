# Backends publish the names they declare

- **Status:** Accepted.

When models and transports share a namespace, the model backend records its
declared names on the output. The transport can avoid collisions even when a user
overrides a template. The request plan also carries references to generated
runtime types so callers in another package can qualify them. Reading these facts
from emitted source would tie correctness to formatting and could misidentify user
types.
[Plugin contract](../docs/writing-a-plugin.md)

## Rejected

- **Scanning generated text.** It misreads unexpected code, and a capitalized word in a type override gets qualified by mistake.
- **A Go helper that recomputes model names from the IR.** It repeats the model backend's naming, and the two drift apart.
