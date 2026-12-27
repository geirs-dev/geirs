---
title: "Java client from OpenAPI"
description: "Generate a typed Java client from an OpenAPI 3.0 or 3.1 spec with geirs: records, sealed interfaces, Jackson and the JDK HttpClient."
---

# Java client from OpenAPI

geirs generates a Maven project with records, sealed interfaces and a client on
the JDK's `java.net.http.HttpClient`. The only dependency is Jackson, version 3
by default. The code needs Java 17 or later.

<div class="page-note">

Every example on this page comes from the small starbase spec of the
[playground](/playground?lang=java). To follow along,
[install geirs](./getting-started#install-geirs) and save
[the spec](https://github.com/geirs-dev/geirs/blob/main/fixtures/specs/playground/openapi.yaml)
as `openapi.yaml`.

</div>

## Generate the client

```bash
geirs generate openapi.yaml -l java -o clients/java
```

To regenerate it when the spec changes, describe the target in `geirs.toml`
and run `geirs generate`:

```toml
input = "openapi.yaml"

[[targets]]
language  = "java"
models    = "jackson"
transport = "httpclient"
out       = "clients/java"

[targets.options]
package = "starbase.client"    # the default, from the spec title
jackson = "3"                  # or "2"
build   = "maven"              # or "none": sources only
```

`java`, `group`, `artifact`, `version`, `datetime`, `uuid`, `async` and
`builders` are also options. See [Java options](/docs/config#java-options).

## What you get

```text
clients/java/
├── pom.xml
└── src/main/java/starbase/client/
    ├── ApiClient.java     # one method per operation
    ├── ApiException.java  # and its subclasses
    ├── RequestOptions.java
    ├── Starship.java      # one file per type
    └── GeirsJson.java     # codecs
```

geirs owns these files. Do not edit them: the next run overwrites them.

## Add it to your project

Install the artifact into your local Maven repository:

```bash
mvn -f clients/java/pom.xml install
```

Then depend on it. The `groupId` is the package, and the `artifactId` is the
spec title plus `-client`:

```xml
<dependency>
  <groupId>starbase.client</groupId>
  <artifactId>starbase-client</artifactId>
  <version>0.1.0</version>
</dependency>
```

In a multi-module build, you can list `clients/java` as a module of your
aggregator instead. With Gradle or another build, set `build = "none"`, add the
sources to it and add `tools.jackson.core:jackson-databind`.

## Make a call

Build an `ApiClient` with the server URL. Optional query parameters go in a
params object, and records with optional properties have a builder:

```java
import java.time.Duration;
import java.util.List;

import starbase.client.ApiClient;
import starbase.client.ListStarshipsParams;
import starbase.client.NewStarship;
import starbase.client.Starship;
import starbase.client.StarshipStatus;

public class Main {
    public static void main(String[] args) {
        ApiClient client = ApiClient.builder("https://api.example.com")
                .header("Authorization", "Bearer my-token")
                .timeout(Duration.ofSeconds(10))
                .build();

        List<Starship> ships =
                client.listStarships(new ListStarshipsParams().status(StarshipStatus.DOCKED));
        System.out.println(ships.size() + " starships");

        Starship ship = client.dockStarship(NewStarship.builder().name("Aurora").bay("B4").build());
        System.out.println("docked starship " + ship.id());
    }
}
```

Each operation also has an `Async` method that returns a `CompletableFuture`,
such as `getStarshipAsync`. Set `async = "sync"` or `"async"` to keep one of the two.
Pass your own `HttpClient` to `httpClient(...)` on the builder. To set headers
or the timeout of one call, pass
`RequestOptions.none().timeout(Duration.ofSeconds(1))` as the last argument.

### Authentication

The starbase spec declares no security scheme, so the example sends a header.
When a spec declares schemes, the builder takes their credentials. For a bearer
scheme `bearerAuth` and an API key scheme `apiKey`:

```java
ApiClient client = ApiClient.builder("https://api.example.com")
        .bearerToken("my-token")
        .apiKey("apiKey", "my-key")
        .build();
```

A call to an operation that needs a credential you did not give throws
`MissingCredentialsException`, and sends nothing.

## Handle errors

Every error of the client is an unchecked `ApiException`. A documented error
status throws `ApiStatusException`, with the decoded body in `parsed()`. The
spec's `Error` schema is `Error_`, because `Error` is taken by Java:

```java
try {
    client.getStarship(999);
} catch (ApiStatusException e) {
    if (e.parsed() instanceof Error_ body) {
        System.out.println(e.statusCode() + ": " + body.message());
    }
} catch (UnexpectedStatusException e) {
    System.out.println("undocumented status " + e.statusCode());
} catch (ResponseDecodeException e) {
    System.out.println("bad body: " + e.getMessage());
} catch (ApiTransportException e) {
    System.out.println("transport: " + e.getCause());
}
```

## Types

| In the spec | In Java |
|---|---|
| required | `String name` (never `null`) |
| optional (`bay`) | `String bay`, `null` when absent |
| required and nullable (`captain`) | `String captain`, may be `null` |
| optional and nullable (`note`) | `Nullable<String> note` |

`Nullable` is absent, `null` or a value: check `isAbsent()`, `isNull()` or
`isPresent()`, and read it with `get()` or `orElse(...)`.

`StarshipStatus` is an `enum`, and `Owner` is a sealed interface of records:

```java
static void describe(Starship ship) {
    if (ship.owner() instanceof Owner.Pilot pilot) {
        System.out.println("owned by " + pilot.value().name());
    } else if (ship.owner() instanceof Owner.Fleet fleet) {
        System.out.println("in " + fleet.value().sector());
    } else {
        System.out.println("no owner");
    }
}
```

On Java 21, you can use a `switch` with patterns instead.

Decoding fails when the API sends an enum value or a union member that the
spec does not list. To keep unknown values instead, add `x-geirs-open: true`
to the enum or the `oneOf` in the spec. An open enum is then a sealed interface with an `Unknown` record, and
an open union gets `Owner.Unknown`, with the tag and the raw JSON.

The starbase spec has no dates. A `date-time` is a `java.time.OffsetDateTime` and a
`date` is a `java.time.LocalDate`. Set `datetime = "string"` to keep strings.

## Generate models only

Java has one model backend, `jackson`, and one transport, `httpclient`. For the
types without a client, set `transport = "none"`:

```bash
geirs generate openapi.yaml -l java --transport none -o clients/java-models
```

## Next steps

- [Read the generated code in the playground](/playground?lang=java)
- [What Java supports](/docs/languages)
- [All Java options](/docs/config#java-options)
- [Streaming responses](./streaming)
