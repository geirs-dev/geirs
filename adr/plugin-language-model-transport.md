# Model and transport backends meet through a codec contract

- **Status:** Accepted.

A language owns type spelling and project layout. Its model backend supplies the
types and codecs. Its transport backend asks for encoding and decoding through
`CodecContract`. This lets both Python transports work with either model backend
and lets users generate models alone.

Each backend declares its capabilities so generation can reject an incompatible
combination before emitting files. Adding a codec operation affects every
implementation.
[Plugin contract](../docs/writing-a-plugin.md)

## Rejected

- **One plugin per language, model and transport together.** Each new model or HTTP library would need a plugin for every pairing.
- **A transport that reads the model backend's internals.** A new model backend would break every transport of its language.
- **Checking every IR feature against `transport.supports()`.** A transport would list type features it never touches, and a models-only target would get no check.
