---
title: "Kotlin client from OpenAPI"
description: "Generate a typed Kotlin client from an OpenAPI 3.0 or 3.1 spec with geirs: OkHttp and kotlinx.serialization, for Android or JVM."
---

# Kotlin client from OpenAPI

geirs generates a Gradle module with `kotlinx.serialization` models and a
client of suspend functions on OkHttp, for Android and the JVM. It targets
JVM 11 by default, and its standalone build uses Kotlin 2.4.21.

<div class="page-note">

Every example on this page comes from the small starbase spec of the
[playground](/playground?lang=kotlin). To follow along,
[install geirs](./getting-started#install-geirs) and save
[the spec](https://github.com/geirs-dev/geirs/blob/main/fixtures/specs/playground/openapi.yaml)
as `openapi.yaml`.

</div>

## Generate the client

To include the client in your own Gradle build, set `gradle=module`:

```bash
geirs generate openapi.yaml -l kotlin -o clients/starbase --option gradle=module
```

The default, `standalone`, also writes a `settings.gradle.kts` and plugin
versions, so the output builds on its own. The playground shows that form.

To regenerate it when the spec changes, describe the target in `geirs.toml`
and run `geirs generate`:

```toml
input = "openapi.yaml"

[[targets]]
language  = "kotlin"
models    = "kotlinx-serialization"
transport = "okhttp"
out       = "clients/starbase"

[targets.options]
package = "starbase.client"   # the default, from the spec title
gradle  = "module"            # "standalone" or "none"
```

`access`, `datetime`, `uuid`, `jvm_target`, `okhttp` and more are also options.
See [Kotlin options](/docs/config#kotlin-options).

## What you get

```text
clients/starbase/
├── build.gradle.kts
└── src/main/kotlin/starbase/client/
    ├── Client.kt          # Client, errors and operations
    ├── Starship.kt        # one file per schema
    ├── ModelRuntime.kt
    └── TransportRuntime.kt
```

geirs owns these files. Do not edit them: the next run overwrites them.

## Add it to your project

Include the directory as a module in `settings.gradle.kts`:

```kotlin
include(":starbase")
project(":starbase").projectDir = file("clients/starbase")
```

A module build file has no versions, so your root `build.gradle.kts` declares
the Kotlin plugins. Your build also needs `mavenCentral()` as a repository:

```kotlin
plugins {
    kotlin("jvm") version "2.4.21" apply false
    kotlin("plugin.serialization") version "2.4.21" apply false
}
```

Then depend on it from your module:

```kotlin
dependencies {
    implementation(project(":starbase"))
}
```

OkHttp, `kotlinx-serialization-json` and `kotlinx-coroutines-core` come with it.

## Make a call

Create a `Client` with the server URL. Every operation is a `suspend` function.
Optional query parameters are arguments with defaults:

```kotlin
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.runBlocking
import starbase.client.Client
import starbase.client.NewStarship
import starbase.client.StarshipStatus

fun main(): Unit = runBlocking {
    val client = Client(
        "https://api.example.com",
        defaultHeaders = mapOf("Authorization" to "Bearer my-token"),
        timeout = 10.seconds,
    )

    val ships = client.listStarships(status = StarshipStatus.Docked)
    println("${ships.size} starships")

    val ship = client.dockStarship(NewStarship(name = "Aurora", bay = "B4"))
    println("docked starship ${ship.id}")
}
```

Pass `httpClient` to share an `OkHttpClient` with proxies, TLS certificates or
interceptors. Every method ends with `options`, for the headers and timeout of
one call. Canceling the coroutine cancels the call.

### Authentication

The starbase spec declares no security scheme, so the example sends a header.
When a spec declares schemes, the client takes `credentials`. For a bearer
scheme `bearerAuth` and an API key scheme `apiKey`:

```kotlin
val client = Client(
    "https://api.example.com",
    credentials = Credentials(bearerToken = "my-token", apiKeys = mapOf("apiKey" to "my-key")),
)
```

A call to an operation that needs a credential you did not give throws
`MissingCredentialsException`, and sends nothing.

## Handle errors

A documented error status throws `ApiException`, with the decoded body in
`parsed`. Import the spec's `Error` class explicitly: without the import,
`Error` means `kotlin.Error`.

```kotlin
import starbase.client.ApiException
import starbase.client.DecodeException
import starbase.client.Error
import starbase.client.UnexpectedStatusException

try {
    client.getStarship(999)
} catch (e: ApiException) {
    val body = e.parsed
    if (body is Error) println("${e.statusCode}: ${body.message}")
} catch (e: UnexpectedStatusException) {
    println("undocumented status ${e.statusCode}")
} catch (e: DecodeException) {
    println("bad body: ${e.bodyText}")
} catch (e: java.io.IOException) {
    println("transport: ${e.message}")
}
```

The first three extend `ResponseException`, which holds the status, headers and
raw body.

## Types

| In the spec | In Kotlin |
|---|---|
| required | `val name: String` |
| optional (`bay`) | `val bay: String? = null`, left out when `null` |
| required and nullable (`captain`) | `val captain: String?`, sent as `null` |
| optional and nullable (`note`) | `val note: Nullable<String> = Nullable.Absent` |

`Nullable` is `Absent`, `Null` or `Value`.

`StarshipStatus` is an `enum class`, and `Owner` is a `sealed interface` whose
variants hold their payload in `value`:

```kotlin
fun describe(ship: Starship) {
    when (val note = ship.note) {
        Nullable.Absent -> println("note absent")
        Nullable.Null -> println("note is null")
        is Nullable.Value -> println(note.value)
    }
    when (val owner = ship.owner) {
        is Owner.Pilot -> println("owned by ${owner.value.name}")
        is Owner.Fleet -> println("in ${owner.value.sector}")
        null -> println("no owner")
    }
}
```

Decoding fails when the API sends an enum value or a union member that the
spec does not list. To keep unknown values instead, add `x-geirs-open: true`
to the enum or the `oneOf` in the spec. An open enum is then a `sealed interface` with an `Unknown` case, and
an open union gets `Owner.Unknown(tag, raw)`.

The starbase spec has no dates. A `date-time` is a `java.time.OffsetDateTime`, which
needs Android API 26 or core library desugaring. Set `datetime = "string"` to
keep strings. A `date` is always a `String`.

## Generate models only

Kotlin has one model backend, `kotlinx-serialization`, and one transport,
`okhttp`. For the types without a client, set `transport = "none"`:

```bash
geirs generate openapi.yaml -l kotlin --transport none -o clients/starbase-models
```

## Next steps

- [Read the generated code in the playground](/playground?lang=kotlin)
- [What Kotlin supports](/docs/languages)
- [All Kotlin options](/docs/config#kotlin-options)
- [Streaming responses](./streaming)
