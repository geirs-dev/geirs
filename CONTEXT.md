# Context

This file defines terms the code uses that [`docs/ir.md`](docs/ir.md) does
not define. `docs/ir.md` defines the IR terms.

- **Request plan.** What `geirs_plugin::client::plan_client` returns. It
  lists, for every operation, the methods, arguments, body, response shape
  and stream alternative, with the type names the client claims. The Kotlin,
  Swift, Go and Java plugins render it (ADR `plugin-shared-request-plan`).
- **Client syntax.** What a language supplies to the request plan
  (`ClientSyntax`): its reserved-name tables, its type spellings, and the
  few rules where languages differ. Each rule has a default.
- **Params type.** `<Operation>Params`, the generated type that holds an
  operation's optional parameters. Languages without default arguments (Go,
  Java) use it. `OptionalParams::Grouped` selects it.
- **Method names.** `MethodNames`, the method names of one client. All seven
  languages share it. It names the methods in this order:
  1. One method per request content (`method_words`: `login`, `login json`,
     `login json 3`).
  2. The stream alternatives (`<method> stream`).

  A name already taken gets a number. Rust and Python use `_` before the
  number (`Dedupe`).
- **Companion name.** A name that a method reserves right after its own, for
  a helper generated with it. Java examples are `<name>Async`,
  `geirs<Name>Request` and `geirs<Name>Response`. A taken companion name
  gets a number, like a method name.
- **Credential alternatives.** The sets of security schemes that each
  satisfy an operation, and whether the operation also accepts calls
  without credentials (`client::alternatives`, `OpPlan::auth`). The HTTP
  client carries mutual TLS, so it never appears in a set.
