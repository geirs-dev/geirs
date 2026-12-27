---
title: "Swift client from OpenAPI"
description: "Generate a typed Swift package from an OpenAPI 3.0 or 3.1 spec with geirs: Codable models and an async URLSession client."
---

# Swift client from OpenAPI

geirs generates a SwiftPM package with `Codable` models and an async client on
`URLSession`. It uses only Foundation. You need Swift 6.0 or later. The package
supports macOS 12, iOS 15, tvOS 15 and watchOS 8.

<div class="page-note">

Every example on this page comes from the small starbase spec of the
[playground](/playground?lang=swift). To follow along,
[install geirs](./getting-started#install-geirs) and save
[the spec](https://github.com/geirs-dev/geirs/blob/main/fixtures/specs/playground/openapi.yaml)
as `openapi.yaml`.

</div>

## Generate the client

```bash
geirs generate openapi.yaml -l swift -o clients/StarbaseClient
```

To regenerate it when the spec changes, describe the target in `geirs.toml`
and run `geirs generate`:

```toml
input = "openapi.yaml"

[[targets]]
language  = "swift"
models    = "codable"
transport = "urlsession"
out       = "clients/StarbaseClient"

[targets.options]
package = "StarbaseClient"   # the default: the spec title plus `Client`
access  = "public"           # or "internal"
```

`swift`, `datetime` and `uuid` are also options. See
[Swift options](/docs/config#swift-options).

## What you get

```text
clients/StarbaseClient/
├── Package.swift
└── Sources/StarbaseClient/
    ├── Client.swift       # Client, errors and operations
    ├── Models/            # one file per schema
    ├── ModelRuntime.swift
    └── TransportRuntime.swift
```

geirs owns these files. Do not edit them: the next run overwrites them.

## Add it to your project

Add it as a local package. SwiftPM names a local package after its directory,
so `package:` below is the last part of `out`:

```swift
// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "app",
    platforms: [.macOS(.v12)],
    dependencies: [
        .package(path: "clients/StarbaseClient"),
    ],
    targets: [
        .executableTarget(
            name: "app",
            dependencies: [
                .product(name: "StarbaseClient", package: "StarbaseClient"),
            ]
        ),
    ]
)
```

In an Xcode app, add the directory as a local package dependency and link the
`StarbaseClient` library to your target.

## Make a call

Create a `Client` with the server URL. Each operation is an `async throws`
method. Optional query parameters are arguments with defaults, and a request
body is the `body:` argument:

```swift
import Foundation
import StarbaseClient

@main
struct App {
    static func main() async throws {
        let client = Client(
            baseURL: URL(string: "https://api.example.com")!,
            defaultHeaders: ["Authorization": "Bearer my-token"],
            timeout: .seconds(10)
        )

        let ships = try await client.listStarships(status: .docked)
        print("\(ships.count) starships")

        let ship = try await client.dockStarship(body: NewStarship(name: "Aurora", bay: "B4"))
        print("docked starship \(ship.id)")
    }
}
```

`Client` is a `Sendable` value. Pass `session:` to use your own `URLSession`.
Every method ends with `options:`, for the headers and timeout of one call.
Canceling the `Task` cancels the request.

### Authentication

The starbase spec declares no security scheme, so the example sends a header.
When a spec declares schemes, the client takes `credentials:`. For a bearer
scheme `bearerAuth` and an API key scheme `apiKey`:

```swift
let client = Client(
    baseURL: URL(string: "https://api.example.com")!,
    credentials: Credentials(bearerToken: "my-token", apiKeys: ["apiKey": "my-key"])
)
```

A call to an operation that needs a credential you did not give throws
`MissingCredentialsError`, and sends nothing.

## Handle errors

A documented error status throws `APIError`, with the decoded body in `parsed`.
An undocumented one throws `UnexpectedStatusError`. The spec's `Error` schema is
`Error_`, because `Error` is taken by Swift:

```swift
do {
    _ = try await client.getStarship(starshipId: 999)
} catch let error as APIError {
    if let body = error.parsed as? Error_ {
        print("\(error.statusCode): \(body.message)")
    }
} catch let error as UnexpectedStatusError {
    print("undocumented status \(error.statusCode)")
} catch let error as DecodeError {
    print("bad body: \(error.underlying)")
}
```

A network failure throws the `URLError` of `URLSession`.

## Types

| In the spec | In Swift |
|---|---|
| required | `var name: String` |
| optional (`bay`) | `var bay: String?`, left out when `nil` |
| required and nullable (`captain`) | `var captain: String?`, sent as `null` when `nil` |
| optional and nullable (`note`) | `var note: Nullable<String>` |

`Nullable` has the cases `.absent` (the default), `.null` and `.value`.

`StarshipStatus` is an `enum`, and `Owner` is an `enum` with a payload for each
`kind`:

```swift
func describe(_ ship: Starship) {
    switch ship.note {
    case .absent: print("note absent")
    case .null: print("note is null")
    case .value(let text): print(text)
    }
    switch ship.owner {
    case .pilot(let pilot): print("owned by \(pilot.name)")
    case .fleet(let fleet): print("in \(fleet.sector)")
    case nil: print("no owner")
    }
}
```

Decoding fails when the API sends an enum value or a union member that the
spec does not list. To keep unknown values instead, add `x-geirs-open: true`
to the enum or the `oneOf` in the spec. The enum then has `.unknown(String)`, and the union has
`.unknown(tag:raw:)`.

The starbase spec has no dates. A `date-time` is the generated `DateTime`, which
keeps the UTC offset and has a `date` property for Foundation's `Date`. A
`date` is a `String`.

## Generate models only

Swift has one model backend, `codable`, and one transport, `urlsession`. For
the types without a client, set `transport = "none"`:

```bash
geirs generate openapi.yaml -l swift --transport none -o clients/StarbaseModels
```

## Next steps

- [Read the generated code in the playground](/playground?lang=swift)
- [What Swift supports](/docs/languages)
- [All Swift options](/docs/config#swift-options)
- [Streaming responses](./streaming)
