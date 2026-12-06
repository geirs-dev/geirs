# Generated helpers live in a model runtime and a transport runtime file

- **Status:** Proposed.

A transport writes two files: the client, with one method per operation, and a
transport runtime with the helpers every client shares. The helpers build
requests, apply credentials, read responses and decode streams. Python writes
`_transport_runtime.py`, Go `transport_runtime.go`, Kotlin
`TransportRuntime.kt` and Swift `TransportRuntime.swift`. Rust writes
`src/client/rt.rs`, a hidden module that every operation calls as `rt::`. Java
(`GeirsHttp.java`) and TypeScript (the `runtime` templates) already split them
this way.

The name says which backend writes the file. The model backend writes the
model runtime (`_model_runtime.py`, `model_runtime.go`, `ModelRuntime.kt`,
`ModelRuntime.swift`, `src/model_runtime.rs`). It holds the codec helpers and
exists without a client. The transport runtime holds the HTTP helpers and
exists only with a client. Model unit files never take either name.

Each file has its own template. A user who overrides the client template no
longer copies about 600 lines of helpers, and a helper fix no longer requires
re-ejecting the client. The client template names the runtime's helpers, so a
change to a name a client imports raises the client template's `min` version.
The runtime stays in the generated package, as
[plugin-inlined-runtime](plugin-inlined-runtime.md) requires.
[Templates guide](../docs/templates.md)

## Rejected

- **One client file holding the helpers.** Every override of the client template
  carries the helpers too, and goes stale whenever one changes.
- **`runtime` and `client_runtime` as the file names.** Side by side, they do
  not say which backend writes which file.
- **The plugin writing the client's imports of the runtime.** Those lines must
  match the runtime template, which a user can override. The client template
  writes them instead, from the same view flags as the runtime template.
