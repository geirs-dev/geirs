# The default package name is the spec title plus `client`

- **Status:** Proposed.

A generated package needs a name before anyone can build or import it. Asking for
one stops the first run, so geirs never does. Every language plugin
derives the name from the spec title and the word `client`, in its own convention:
`pet-store-client`, `pet_store_client`, `PetStoreClient` or `petstore.client`.

A title without a usable word gives `api-client`. A title that already ends in the
word `client` does not get a second one. The default is always a valid name: it
keeps ASCII letters and digits only, after Latin letters lose their accents
(`Café` becomes `cafe`), and a leading digit gets a `v` where the
language refuses one. An explicit option always wins.

The plugin owns the default, so flags and `geirs.toml` give the same name.
`geirs init` still writes the name out for TypeScript, Python and Go, because
changing the title later would otherwise rename the package.
[Shared helpers](../docs/writing-a-plugin.md#82-shared-helpers)

## Rejected

- **A required option.** The first run fails on a question that has a sensible answer.
- **A default in the command line only.** The same target would work with flags and
  fail in `geirs.toml`.
- **The title alone.** `pet-store` reads as the service itself, and can collide with it.
- **`client` as the fallback.** It is too generic, and collides with the generated
  `client` module and `Client` type.
- **`oas-client` as the fallback.** It names the spec format rather than the API.
