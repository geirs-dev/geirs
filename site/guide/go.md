---
title: "Go client from OpenAPI"
description: "Generate a typed Go client from an OpenAPI 3.0 or 3.1 spec with geirs, on net/http and encoding/json/v2 with no dependencies."
---

# Go client from OpenAPI

geirs generates a Go module with typed models and a client on `net/http`. It
uses only the standard library. The code uses `encoding/json/v2`, so you need
Go 1.27 or later.

<div class="page-note">

Every example on this page comes from the small pet store spec of the
[playground](/playground?lang=go). To follow along,
[install geirs](./getting-started#install-geirs) and save
[the spec](https://github.com/geirs-dev/geirs/blob/main/fixtures/specs/playground/openapi.yaml)
as `openapi.yaml`.

</div>

## Generate the client

```bash
geirs generate openapi.yaml -l go -o clients/go
```

The module is named after the title of the spec, `Pet Store`, plus `client`: its
path is `pet-store-client`, and its package is `petstoreclient`. To choose
another path, add `--option module=<path>`.

To regenerate it when the spec changes, describe the target in `geirs.toml`
and run `geirs generate`:

```toml
input = "openapi.yaml"

[[targets]]
language  = "go"
models    = "encoding-json-v2"
transport = "nethttp"
out       = "clients/go"

[targets.options]
module   = "pet-store-client"   # the default, from the spec title
nullable = "pointer"            # or "generic"
```

`package`, `go` and `uuid` are also options. See
[Go options](/docs/config#go-options).

## What you get

```text
clients/go/
├── go.mod
├── client.go              # Client, its options, errors and operations
├── models.go              # the package doc
├── models_pet.go          # one file per schema: models_<schema>.go
├── model_runtime.go
└── transport_runtime.go
```

geirs owns these files. Do not edit them: the next run overwrites them.

## Add it to your project

Require the module, and point it at the directory with a `replace` directive:

```bash
go mod edit -require=pet-store-client@v0.0.0 \
  -replace=pet-store-client=./clients/go
```

`go get` needs a real import path. If you push the generated code to its own
repository, set `module` to that path, and `go get` it as usual.

## Make a call

`NewClient` takes the server URL and options. Every method takes a
`context.Context` first. Optional query parameters go in a params struct with
pointer fields, and a request body is a value:

```go
package main

import (
	"context"
	"fmt"
	"log"
	"net/http"
	"time"

	petstore "pet-store-client"
)

func main() {
	ctx := context.Background()
	client, err := petstore.NewClient("https://api.example.com",
		petstore.WithHTTPClient(&http.Client{Timeout: 10 * time.Second}),
		petstore.WithDefaults(petstore.WithHeader("Authorization", "Bearer my-token")),
	)
	if err != nil {
		log.Fatal(err)
	}

	status := petstore.PetStatusAvailable
	pets, err := client.ListPets(ctx, &petstore.ListPetsParams{Status: &status})
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println(len(pets), "pets")

	tag := "dog"
	pet, err := client.CreatePet(ctx, petstore.NewPet{Name: "Rex", Tag: &tag})
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println("created pet", pet.ID)
}
```

A `Client` is safe for concurrent use. Pass `nil` params to send none. Every
method takes call options after its arguments, such as
`petstore.WithTimeout(time.Second)`.

### Authentication

The pet store spec declares no security scheme, so the example sends a header.
When a spec declares schemes, pass the credentials to `NewClient`. For a bearer
scheme `bearerAuth` and an API key scheme `apiKey`:

```go
client, err := petstore.NewClient("https://api.example.com",
	petstore.WithBearerToken("my-token"),
	petstore.WithAPIKey("apiKey", "my-key"),
)
```

A call to an operation that needs a credential you did not give returns an
error that wraps `petstore.ErrMissingCredentials`.

## Handle errors

A status that is not a success returns `*APIError`, whether the spec documents
it or not. `Parsed` holds the decoded body of a documented error. Here `getPet`
documents a 404 with the `Error` schema. This example also imports `errors`:

```go
_, err = client.GetPet(ctx, 999)
var apiErr *petstore.APIError
var decodeErr *petstore.DecodeError
switch {
case errors.As(err, &apiErr):
	if body, ok := apiErr.Parsed.(petstore.Error); ok {
		fmt.Println(apiErr.StatusCode, body.Message)
	}
case errors.As(err, &decodeErr):
	fmt.Println("bad body", decodeErr)
case err != nil:
	log.Fatal(err) // the request failed
}
```

`DecodeError` means a success body did not match the spec.

## Types

| In the spec | In Go |
|---|---|
| required | `Name string` |
| optional (`tag`) | `Tag *string`, left out when `nil` |
| required and nullable (`nickname`) | `Nickname *string`, sent as `null` when `nil` |
| optional and nullable (`note`) | `Note *string` |

With `nullable = "pointer"`, the default, an absent `note` and a `null` one are
both `nil`, and `nil` is not sent. To keep them apart, set
`nullable = "generic"`, which uses `Nullable[T]`.

`PetStatus` is a string type with a constant for each value. `Owner` holds one
of its variants in `Value`. Use a type switch:

```go
func owner(pet petstore.Pet) {
	if pet.Owner == nil {
		return
	}
	switch o := pet.Owner.Value.(type) {
	case petstore.PersonPayload:
		fmt.Println("owned by", o.Name)
	case petstore.ShelterPayload:
		fmt.Println("in", o.City)
	}
}
```

Decoding fails when the API sends an enum value or a union member that the
spec does not list. To keep unknown values instead, add `x-geirs-open: true`
to the enum or the `oneOf` in the spec. `IsKnown()` then reports on an enum value, and an unknown union tag
decodes to `OwnerUnknown`, with `Tag` and the raw JSON.

The pet store has no dates. A `date-time` is a `time.Time`. A `date` is the
generated `Date` type, and its `Time()` method returns a `time.Time`.

## Generate models only

Go has one model backend, `encoding-json-v2`, and one transport, `nethttp`. For
the types without a client, set `transport = "none"`:

```bash
geirs generate openapi.yaml -l go --transport none -o clients/go-models
```

## Next steps

- [Read the generated code in the playground](/playground?lang=go)
- [What Go supports](/docs/languages)
- [All Go options](/docs/config#go-options)
- [Streaming responses](./streaming)
