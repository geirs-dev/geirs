# Java models carry generated Jackson tree codecs, not data-binding annotations

- **Status:** Accepted.

Each Java model builds and reads a `JsonNode` through generated code with explicit
checks. Its wire behavior then follows the IR whatever `ObjectMapper` settings or
modules the application uses. `@JsonValue` and a delegating `@JsonCreator` route an
application's own mapper, Spring's included, through the same codec. Jackson 3 is
the default and `jackson = "2"` selects Jackson 2 from the same templates. Java 17
is the floor, for records and sealed interfaces.
[Java backend](../crates/geirs-lang-java/README.md)

## Rejected

- **Jackson data binding with annotations.** Nullability, unknown tags and
  required keys would depend on the user's mapper settings and modules.
- **Gson, JSON-B or plain annotated objects.** They give up the IR's semantics in
  the same way. A user who wants one needs another model backend.
- **Jackson 2 only.** Users on Jackson 3 would be left out.
- **`BigInteger` for every `uint64`.** It costs a wider type everywhere. A value
  above `Long.MAX_VALUE` is a decode error instead.
