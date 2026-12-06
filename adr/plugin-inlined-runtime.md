# Generated packages carry their own runtime helpers

- **Status:** Accepted.

Each generated package includes the helpers it uses and declares its ecosystem
dependencies in its manifest. This lets users build the package independently of
geirs and avoids coordinating a runtime release for every target language. Each
client carries a copy, so users receive helper fixes when they regenerate.
[Plugin guide](../docs/writing-a-plugin.md)

## Rejected

- **A published runtime library per language.** It must be released and versioned against each geirs release and each user's lockfile.
- **A helper dependency such as `serde_with`.** The helpers are a few lines each, which does not justify a dependency.
