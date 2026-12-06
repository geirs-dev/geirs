# geirs-lang-java

The Java language plugin of [geirs](https://github.com/geirs-dev/geirs)
(`language = "java"`). It generates a Maven project for Java 17 or later.
The models are immutable (records, enums and sealed interfaces). The client
runs on the JDK's `java.net.http.HttpClient`.

| Selection | Generates |
|---|---|
| `models = "jackson"` | records, enums and sealed interfaces. Records get a builder when they have optional properties (option `builders`). Open enums and unions become sealed interfaces. `Nullable<T>` tells an absent value from `null`. Each model carries a generated Jackson tree codec (`toJson()`, `fromJson(node)`). Any `ObjectMapper` uses it through `@JsonValue` / `@JsonCreator`. |
| `transport = "httpclient"` | `ApiClient`: synchronous methods, `CompletableFuture` variants, per-call `RequestOptions` and unchecked `ApiException` subclasses. It runs on `java.net.http` and adds no dependency. |
| `transport = "none"` | models only |

Generated layout:

- `pom.xml`, unless `build = "none"`
- `src/main/java/<package path>/`:
  - one file per model
  - the models runtime: `GeirsJson.java`, `JsonDecodeException.java` and,
    when used, `Nullable.java` and `FileUpload.java`
  - with the transport: `ApiClient.java`, `RequestOptions.java`, the
    exceptions, `GeirsHttp.java`, and per-operation `<Op>Params`,
    `<Op>Response` and `<Method>Body` classes

The only dependency is `jackson-databind`: Jackson 3 (`tools.jackson`) by
default, Jackson 2 with `jackson = "2"`.

```toml
[[targets]]
language  = "java"
models    = "jackson"
transport = "httpclient"
out       = "clients/java"
[targets.options]
package  = "com.acme.api"   # default: spec title, lower case, + ".client"
group    = "com.acme"       # Maven groupId (default: the package)
artifact = "acme-client"    # Maven artifactId (default: title + "-client")
java     = "17"             # or "21" (maven.compiler.release)
build    = "maven"          # or "none" (sources only)
datetime = "offset"         # or "string"
uuid     = "java"           # or "string"
jackson  = "3"              # or "2" (com.fasterxml.jackson)
jackson_version = "3.2.4"  # overrides the default jackson-databind version (3.2.4 / 2.22.4)
builders = "optional"      # "all", "optional" (records with optional fields) or "none"
async    = "both"           # "sync" or "async": op(...) and/or opAsync(...)
```

```java
ApiClient client = ApiClient.builder("https://api.acme.example")
        .apiKey("session_cookie", token)
        .timeout(Duration.ofSeconds(10))
        .build();
Page page = client.createPage(documentId, CreatePagePayload.builder().title("x").build());
Page other = client.createPage(documentId, payload,
        RequestOptions.none().header("Authorization", "Bearer other").noTimeout());
CompletableFuture<Page> later = client.createPageAsync(documentId, payload);   // HttpClient.sendAsync
```

This plugin is compiled into the `geirs` command-line tool. It is not published. Use it through `geirs.toml`, not as a library. Its API can change between versions.
