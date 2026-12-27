---
title: "Rust client from OpenAPI"
description: "Generate a typed Rust client from an OpenAPI 3.0 or 3.1 spec with geirs, using reqwest and serde, then make your first call."
---

# Rust client from OpenAPI

geirs generates a Rust crate with serde models and an async client on
[reqwest](https://docs.rs/reqwest). The crate uses edition 2024 by default, so
you need Rust 1.85 or later.

<div class="page-note">

Every example on this page comes from the small starbase spec of the
[playground](/playground?lang=rust). To follow along,
[install geirs](./getting-started#install-geirs) and save
[the spec](https://github.com/geirs-dev/geirs/blob/main/fixtures/specs/playground/openapi.yaml)
as `openapi.yaml`.

</div>

## Generate the client

```bash
geirs generate openapi.yaml -l rust -o clients/rust
```

To regenerate it when the spec changes, describe the target in `geirs.toml`
and run `geirs generate`:

```toml
input = "openapi.yaml"

[[targets]]
language  = "rust"
models    = "serde"
transport = "reqwest"
out       = "clients/rust"

[targets.options]
crate = "starbase-client"   # the default: the spec title plus `-client`
tls   = "rustls"             # or "native-tls"
```

`datetime`, `uuid`, `map` and `edition` are also options. See
[Rust options](/docs/config#rust-options).

## What you get

```text
clients/rust/
├── Cargo.toml
└── src/
    ├── lib.rs
    ├── client.rs          # Client, Error and one method per operation
    ├── client/            # request helpers
    ├── model_runtime.rs   # serde helpers
    ├── models.rs
    └── models/            # one file per schema
```

geirs owns these files. Do not edit them: the next run overwrites them.

## Add it to your project

Depend on the generated crate by path. The client is async, so you also need a
runtime such as Tokio:

```toml
[dependencies]
starbase-client = { path = "clients/rust" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Make a call

Build a `Client` with the server URL, then call one method per operation. The
optional query parameters of `listStarships` are a `ListStarshipsParams` struct, and a
request body is passed by reference:

```rust
use std::time::Duration;

use starbase_client::client::{Client, ListStarshipsParams};
use starbase_client::models::{NewStarship, StarshipStatus};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::builder("https://api.example.com")
        .default_header("Authorization", "Bearer my-token")
        .timeout(Duration::from_secs(10))
        .build()?;

    let ships = client
        .list_starships(ListStarshipsParams {
            status: Some(StarshipStatus::Docked),
            ..Default::default()
        })
        .await?;
    println!("{} starships", ships.len());

    let ship = client
        .dock_starship(&NewStarship {
            name: "Aurora".to_owned(),
            status: None,
            bay: Some("B4".to_owned()),
        })
        .await?;
    println!("docked starship {}", ship.id);
    Ok(())
}
```

`Client` is cheap to clone, and clones share the connection pool. To use your
own `reqwest::Client` (proxy, TLS certificates), pass it to `http_client` on
the builder. To change headers or the timeout for some calls, use
`client.with_options(RequestOptions::new().timeout(..))`.

### Authentication

The starbase spec declares no security scheme, so the example sends a header.
When a spec declares schemes, the builder gets one method per scheme, named
`auth_` plus the scheme name. For a bearer scheme `bearerAuth` and an API key
scheme `apiKey`:

```rust
let client = Client::builder("https://api.example.com")
    .auth_bearer_auth("my-token")
    .auth_api_key("my-key")
    .build()?;
```

A call to an operation that needs a credential you did not give fails with
`Error::MissingCredentials`.

## Handle errors

Every method returns `ApiResult<T, E>`. `getStarship` documents a 404 with a body,
so its error type is `GetStarshipError`:

```rust
use starbase_client::client::{Error, GetStarshipError};

match client.get_starship(999).await {
    Ok(ship) => println!("{}", ship.name),
    Err(Error::Api(e)) => {
        let GetStarshipError::Status404(body) = e.body;
        println!("{}: {}", e.status, body.message);
    }
    Err(Error::UnexpectedStatus(e)) => println!("undocumented status {}", e.status),
    Err(e) => return Err(e.into()),
}
```

The other variants are `Transport` (connection, TLS, timeout), `Request` (the
request could not be built) and `Decode` (a success body did not match the
spec). The spec's `Error` schema is `models::Error`, not `client::Error`.

## Types

| In the spec | In Rust |
|---|---|
| required | `name: String` |
| optional (`bay`) | `Option<String>`, left out when `None` |
| required and nullable (`captain`) | `Option<String>`, sent as `null` when `None` |
| optional and nullable (`note`) | `Option<Option<String>>` |

For `note`, `None` means absent, `Some(None)` means `null` and
`Some(Some(text))` is a value.

`StarshipStatus` is an `enum`, and `Owner` is an `enum` with one variant for each
`kind`:

```rust
use starbase_client::models::{Owner, Starship};

fn owner(ship: &Starship) {
    match &ship.owner {
        Some(Owner::Pilot(pilot)) => println!("owned by {}", pilot.name),
        Some(Owner::Fleet(fleet)) => println!("in {}", fleet.sector),
        None => println!("no owner"),
    }
}
```

Decoding fails when the API sends an enum value or a union member that the
spec does not list. To keep unknown values instead, add `x-geirs-open: true`
to the enum or the `oneOf` in the spec. The enum then has `Unknown(String)`, and the union has
`Unknown(serde_json::Value)`.

The starbase spec has no dates. By default, `date-time` is
`chrono::DateTime<chrono::FixedOffset>` and `date` is `chrono::NaiveDate`. The
`datetime` option selects `chrono-utc`, `time` or `string`.

## Choose what to generate

Rust has one model backend, `serde`. For the types without a client, set
`transport = "none"`. The crate then depends only on what its models need.

```bash
geirs generate openapi.yaml -l rust --transport none -o clients/rust-models
```

## Next steps

- [Read the generated code in the playground](/playground?lang=rust)
- [What Rust supports](/docs/languages)
- [All Rust options](/docs/config#rust-options)
- [Streaming responses](./streaming)
