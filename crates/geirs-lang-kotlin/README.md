# geirs-lang-kotlin

The Kotlin language plugin of [geirs](https://github.com/geirs-dev/geirs)
(`language = "kotlin"`). It generates a Gradle module of Kotlin/JVM sources
that an Android app or any JVM project depends on. The module has
`kotlinx.serialization` models and an OkHttp client.

| Selection | Generates |
|---|---|
| `models = "kotlinx-serialization"` | `@Serializable` data classes, enums and sealed interfaces, with hand-written serializers for unions, open enums, extra properties and read-only fields |
| `transport = "okhttp"` | `Client.kt`: one `suspend fun` per operation on OkHttp (canceled with its coroutine), typed errors (`ApiException`, `UnexpectedStatusException`, `DecodeException`, `MissingCredentialsException`), per-call `RequestOptions(headers, timeout)` and credentials per security scheme kind |
| `transport = "none"` | models only |

Generated layout:

- `build.gradle.kts`, and `settings.gradle.kts` with `gradle = "standalone"`
- `src/main/kotlin/<package path>/<Type>.kt`: one per unit of the split
  plan, named after its root type
- `src/main/kotlin/<package path>/ModelRuntime.kt`: only the helpers the models
  use (`Nullable`, the date-time, UUID and base64 serializers, `FileUpload`,
  `defaultJson`, and others)
- `src/main/kotlin/<package path>/Client.kt`: with a transport

The templates produce formatted code, so there is no formatter step.

```toml
[[targets]]
language  = "kotlin"
models    = "kotlinx-serialization"
transport = "okhttp"
out       = "android/api"
options   = { package = "com.example.pets", gradle = "module" }
```

All options are optional:

- `package`: the Kotlin package
- `project`: the Gradle project name
- `access`: `public` or `internal`
- `datetime`: `offset` or `string`
- `uuid`: `java` or `string`
- `gradle`: `standalone`, `module` or `none`
- `kotlin`, `serialization` and `jvm_target`: versions written into the build
  files
- `okhttp` and `coroutines`: with `transport = "okhttp"`, the versions of its
  two `api` dependencies

See `docs/config.md`.

This plugin is compiled into the `geirs` command-line tool. It is not published. Use it through `geirs.toml`, not as a library. Its API can change between versions.
