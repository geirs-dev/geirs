# Generated expressions retain model references until rendering

- **Status:** Accepted.

A type expression can be rendered inside the model package or from a transport
that must qualify or import its names. Scanning rendered text cannot reliably
distinguish a model from a library type or user-supplied override with the same
spelling. The codec returns structured code that carries model identities. Plugins
must preserve those references when composing expressions.
[Codec contract](../docs/writing-a-plugin.md#7-codeccontract)

## Rejected

- **Scanning text in each transport.** Each scan is a parser of generated code, wrong whenever a name looks like a model.
- **A list of model ids next to the string.** The transport still has to find each name in the text to qualify it.
- **A full type tree that each language renders.** Type overrides are free text, and codec snippets are arbitrary expressions that would need a second structure.
