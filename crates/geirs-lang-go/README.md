# geirs-lang-go

The Go language plugin of [geirs](https://github.com/geirs-dev/geirs)
(`language = "go"`). It generates a Go module with the models in the root
package, formatted with gofmt. It uses the standard library only.

| Selection | Generates |
|---|---|
| `models = "encoding-json-v2"` | `encoding/json/v2` structs, with custom `MarshalJSON`/`UnmarshalJSON` for unions, open enums and nullable fields |
| `transport = "nethttp"` | a `net/http` client (`client.go`): typed errors, per-operation auth, multipart |
| `transport = "none"` | models only |

Generated layout:

- `go.mod`
- `models.go`: the package doc
- `models_<stem>.go`: one per unit of the split plan
- `model_runtime.go`: only the helpers the models use (`Nullable[T]`, `Date`, union
  JSON helpers)
- `client.go`: with `nethttp` only

```toml
[[targets]]
language  = "go"
models    = "encoding-json-v2"
transport = "nethttp"
out       = "clients/go"
[targets.options]
module   = "github.com/acme/acme-go"  # default: the spec title, `acme-client`; `go get` needs a real path
package  = "acme"        # default: last element of module
go       = "1.27"        # at least 1.27 (encoding/json/v2)
nullable = "pointer"     # or "generic" (Nullable[T])
uuid     = "string"      # or "google" (github.com/google/uuid)
```

This plugin is compiled into the `geirs` command-line tool. Use it through `geirs.toml`, not as a library. Its API can change between versions.
