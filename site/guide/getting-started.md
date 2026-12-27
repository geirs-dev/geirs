---
description: "Install geirs and generate a typed API client from an OpenAPI 3.0 or 3.1 spec, from a single command or a geirs.toml file."
---

# Getting started

geirs turns an OpenAPI 3.0 or 3.1 spec into typed models and API clients.
Each client you generate is a *target*, made of three choices:

- a **language**, such as Python
- a **model backend**: the library for the types, such as pydantic
- a **transport**: the HTTP library, such as httpx2, or `none` for types only.

## Install geirs

geirs is a single binary. Each release ships prebuilt binaries, and the crate is on crates.io:

<GLangTabs kind="install">
<template #cargo>

```bash
cargo install --locked geirs
```

Any platform, with Rust 1.97 or later.

</template>
<template #powershell>

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/geirs-dev/geirs/releases/latest/download/geirs-installer.ps1 | iex"
```

Windows, prebuilt binary.

</template>
<template #binary>

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/geirs-dev/geirs/releases/latest/download/geirs-installer.sh | sh
```

macOS and Linux.

</template>
</GLangTabs>

## Generate a client

### Quick start

To generate one client, pass the spec, a language and an output directory.
geirs picks the default model backend and transport:

```bash
geirs generate openapi.json -l rust -o clients/rust
```

### From configuration

To generate several clients, or to regenerate them when the spec changes,
describe them in a `geirs.toml` file. `geirs init` asks a few questions and
writes it:

```bash
geirs init
```

After that, `geirs generate` needs no arguments:

```bash
geirs generate
```

<p class="license-note"><svg class="license-icon" aria-hidden="true" width="16" height="16" viewBox="0 0 16 16"><path fill="currentColor" d="M8.75.75V2h.985c.304 0 .603.08.867.231l1.29.736c.038.022.08.033.124.033h2.234a.75.75 0 0 1 0 1.5h-.427l2.111 4.692a.75.75 0 0 1-.154.838l-.53-.53.529.531-.001.002-.002.002-.006.006-.006.005-.01.01-.045.04c-.21.176-.441.327-.686.45C14.556 10.78 13.88 11 13 11a4.498 4.498 0 0 1-2.023-.454 3.544 3.544 0 0 1-.686-.45l-.045-.04-.016-.015-.006-.006-.004-.004v-.001a.75.75 0 0 1-.154-.838L12.178 4.5h-.162c-.305 0-.604-.079-.868-.231l-1.29-.736a.245.245 0 0 0-.124-.033H8.75V13h2.5a.75.75 0 0 1 0 1.5h-6.5a.75.75 0 0 1 0-1.5h2.5V3.5h-.984a.245.245 0 0 0-.124.033l-1.289.737c-.265.15-.564.23-.869.23h-.162l2.112 4.692a.75.75 0 0 1-.154.838l-.53-.53.529.531-.001.002-.002.002-.006.006-.016.015-.045.04c-.21.176-.441.327-.686.45C4.556 10.78 3.88 11 3 11a4.498 4.498 0 0 1-2.023-.454 3.544 3.544 0 0 1-.686-.45l-.045-.04-.016-.015-.006-.006-.004-.004v-.001a.75.75 0 0 1-.154-.838L2.178 4.5H1.75a.75.75 0 0 1 0-1.5h2.234a.249.249 0 0 0 .125-.033l1.288-.737c.265-.15.564-.23.869-.23h.984V.75a.75.75 0 0 1 1.5 0Zm2.945 8.477c.285.135.718.273 1.305.273s1.02-.138 1.305-.273L13 6.327Zm-10 0c.285.135.718.273 1.305.273s1.02-.138 1.305-.273L3 6.327Z"/></svg><span>The generated code is yours: you owe geirs no license, notice or credit for
it, so you can ship it under any terms
(<a href="https://github.com/geirs-dev/geirs#generated-code" target="_blank" rel="noreferrer">details</a>).</span></p>

### Use the client

To add the generated package to a project and make a first call, follow the
guide for your language: [TypeScript](./typescript), [Python](./python),
[Go](./go), [Swift](./swift), [Kotlin](./kotlin), [Java](./java)
or [Rust](./rust).

## Edit `geirs.toml`

You can also write the file by hand. Put it next to your spec, with one
`[[targets]]` entry for each client:

```toml
input = "openapi.json"

[[targets]]
language  = "rust"
models    = "serde"
transport = "reqwest"
out       = "clients/rust"
[targets.options]
crate = "acme-client"

[[targets]]
language  = "python"
models    = "pydantic2"
transport = "httpx2"
out       = "clients/python"
[targets.options]
package = "acme_client"
```

Paths are relative to `geirs.toml`.

Each output directory gets a `.geirs-manifest.json` file, which lists the files
geirs wrote. On the next run, geirs deletes the listed files it no longer
writes, and keeps the files you added. The same inputs always give the same
output, byte for byte.

To set up filters, renames, type overrides and language options, see
[Configuration](./configuration). For every language and backend, see
[Languages](/docs/languages).

## Check clients in CI (continuous integration)

Commit the generated clients, and run `geirs check` in CI to fail the build
when they no longer match the spec:

```bash
geirs check
```

`geirs check` writes nothing. It exits with status 1 when a target's
committed output is out of date.

Keep the spec in the repository, as `openapi.json` next to `geirs.toml`. Then
a spec change and its regenerated clients go in one commit, and CI needs only
the checkout.

If only the API serves the spec, fetch it with `--url` instead of reading
`input`:

```bash
geirs check --url https://api.example.com/openapi.json
```

With `--url`, the check fails whenever the served spec changes, and CI must
be able to reach that server. `geirs generate` also accepts `--url`.

### Collapse generated code in reviews

To keep reviews on the spec change and hide the code it produced, mark the
output directories as generated in `.gitattributes`:

```text
clients/** linguist-generated=true gitlab-generated
```

GitHub collapses `linguist-generated` files in pull request diffs and leaves
them out of the repository's language statistics. GitLab collapses
`gitlab-generated` files in merge request diffs. You can still expand
them.
