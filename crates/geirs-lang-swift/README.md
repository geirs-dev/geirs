# geirs-lang-swift

The Swift language plugin of [geirs](https://github.com/geirs-dev/geirs)
(`language = "swift"`). It generates a Swift 6 package with Codable models,
built with strict concurrency.

| Selection | Generates |
|---|---|
| `models = "codable"` | Codable structs and enums, with hand-written coding for unions, open enums and tri-state nullability |
| `transport = "urlsession"` | `Client.swift`: a URLSession client that uses only Foundation (async/await, `Sendable`, typed errors, per-call options, per-operation auth) |
| `transport = "none"` | models only |

Generated layout:

- `Package.swift`
- `Sources/<Module>/Models/<Type>.swift`: one per unit of the split plan,
  named after its root type
- `Sources/<Module>/ModelRuntime.swift`: only the helpers the models use
  (`AnyCodable`, `Nullable`, `DateTime`, `Indirect`, `FileUpload`, and others)
- `Sources/<Module>/Client.swift`: with `urlsession` only

The templates produce formatted code, so there is no formatter step.

```toml
[[targets]]
language  = "swift"
models    = "codable"
transport = "none"
out       = "clients/swift"
[targets.options]
package  = "AcmeClient"   # default: spec title in UpperCamelCase + "Client"
swift    = "6.0"          # tools version and language mode
access   = "public"       # or "internal"
datetime = "offset"       # or "string"
uuid     = "foundation"   # or "string"
```

This plugin is compiled into the `geirs` command-line tool. It is not published. Use it through `geirs.toml`, not as a library. Its API can change between versions.
