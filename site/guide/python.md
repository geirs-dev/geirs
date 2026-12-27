---
title: "Python client from OpenAPI"
description: "Generate a typed Python client from an OpenAPI 3.0 or 3.1 spec with geirs: pydantic or dataclass models, sync and async calls."
---

# Python client from OpenAPI

geirs generates a Python package with pydantic v2 models and a blocking and an
async client on httpx2. The package needs Python 3.11 or later, and ships
`py.typed` for type checkers.

<div class="page-note">

Every example on this page comes from the small starbase spec of the
[playground](/playground?lang=python). To follow along,
[install geirs](./getting-started#install-geirs) and save
[the spec](https://github.com/geirs-dev/geirs/blob/main/fixtures/specs/playground/openapi.yaml)
as `openapi.yaml`.

</div>

## Generate the client

```bash
geirs generate openapi.yaml -l python -o clients/python
```

The package is named after the title of the spec, `Starbase`, plus `client`:
you import `starbase_client`. To choose another name, add
`--option package=<name>`.

To regenerate it when the spec changes, describe the target in `geirs.toml`
and run `geirs generate`:

```toml
input = "openapi.yaml"

[[targets]]
language  = "python"
models    = "pydantic2"
transport = "httpx2"
out       = "clients/python"

[targets.options]
package = "starbase_client"   # the default, from the spec title
python  = "3.11"               # the minimum version: 3.11 to 3.13
```

`datetime`, `uuid`, `sync`, `async` and `version` are also options. See
[Python options](/docs/config#python-options).

## What you get

```text
clients/python/
├── pyproject.toml
└── src/starbase_client/
    ├── client.py          # Client, AsyncClient and errors
    ├── models/            # one module per schema, enums in enums.py
    ├── _model_runtime.py
    ├── _transport_runtime.py
    └── py.typed
```

geirs owns these files. Do not edit them: the next run overwrites them.

## Add it to your project

The output is an installable package. With uv:

```bash
uv add --editable ./clients/python
```

With pip:

```bash
pip install -e ./clients/python
```

An editable install picks up the files each time you regenerate.

## Make a call

Construct a `Client` with the server URL, and use it as a context manager. Each
operation is a method. Query parameters are keyword arguments, and a request
body is a model:

```python
from starbase_client import models
from starbase_client.client import Client

with Client(
    "https://api.example.com",
    headers={"Authorization": "Bearer my-token"},
    timeout=10.0,
) as client:
    ships = client.list_starships(status=models.StarshipStatus.DOCKED)
    print(f"{len(ships)} starships")

    ship = client.dock_starship(models.NewStarship(name="Aurora", bay="B4"))
    print(f"docked starship {ship.id}")
```

`AsyncClient` has the same methods:

```python
import asyncio

from starbase_client.client import AsyncClient


async def main() -> None:
    async with AsyncClient("https://api.example.com") as client:
        ship = await client.get_starship(1)
        print(ship.name)


asyncio.run(main())
```

Pass `http_client=` to use your own `httpx2.Client` (proxy, TLS certificates).
Every method takes `request_options={"headers": ..., "timeout": ...}` for one
call.

### Authentication

The starbase spec declares no security scheme, so the example sends a header.
When a spec declares schemes, the clients take one keyword argument per scheme.
For a bearer scheme `bearerAuth` and an API key scheme `apiKey`:

```python
client = Client("https://api.example.com", bearer_auth="my-token", api_key="my-key")
```

A call to an operation that needs a credential you did not give raises
`MissingCredentialsError`.

## Handle errors

A documented error status raises `ApiError`, with the decoded body in `parsed`.
An undocumented status raises `UnexpectedStatusError`, a subclass of
`ApiError`, so catch it first:

```python
import httpx2

from starbase_client import models
from starbase_client.client import ApiError, DecodeError, UnexpectedStatusError

try:
    client.get_starship(999)
except UnexpectedStatusError as e:
    print(f"undocumented status {e.status}")
except ApiError as e:
    if isinstance(e.parsed, models.Error):
        print(f"{e.status}: {e.parsed.message}")
except DecodeError as e:
    print(f"bad body: {e.content!r}")
except httpx2.HTTPError as e:
    print(f"transport: {e}")
```

## Types

| In the spec | In Python |
|---|---|
| required | `name: str` |
| optional (`bay`) | `bay: str \| None = None` |
| required and nullable (`captain`) | `captain: str \| None`, no default |
| optional and nullable (`note`) | `note: str \| None = None` |

A field whose name would break the class gets a trailing `_`, such as `from_` or
`list_`. The JSON keeps the original name.

With pydantic, `model_fields_set` tells an absent `note` from a `null` one. A
field you never set is left out of the request. A field you set to `None` is
sent as `null`, so leave out `bay` instead of passing `bay=None`.

`StarshipStatus` is an `enum.StrEnum`. `Owner` is a union of `OwnerPilot` and
`OwnerFleet`, told apart by `kind`:

```python
def owner(ship: models.Starship) -> None:
    match ship.owner:
        case models.OwnerPilot(name=name):
            print(f"owned by {name}")
        case models.OwnerFleet(sector=sector):
            print(f"in {sector}")
        case None:
            print("no owner")
```

Decoding fails when the API sends an enum value or a union member that the
spec does not list. To keep unknown values instead, add `x-geirs-open: true`
to the enum or the `oneOf` in the spec. An unknown enum value then has the name `UNKNOWN`, and an unknown
union tag decodes to `models.OwnerUnknown`.

The starbase spec has no dates. By default, `date-time` is a timezone-aware
`datetime.datetime` and `date` is a `datetime.date`. Set `datetime = "string"`
to keep strings.

## Choose a backend

| Setting | Gives you |
|---|---|
| `models = "pydantic2"` | pydantic v2 models (the default) |
| `models = "dataclasses"` | standard library dataclasses with generated JSON codecs |
| `transport = "httpx2"` | `Client` and `AsyncClient` |
| `transport = "aiohttp"` | `AsyncClient` only, on aiohttp |
| `transport = "none"` | models only |

```bash
geirs generate openapi.yaml -l python --models dataclasses --transport aiohttp \
  -o clients/python
```

With `dataclasses`, an absent optional and nullable field holds an `UNSET`
marker rather than `None`, so you do not need `model_fields_set`.

## Next steps

- [Read the generated code in the playground](/playground?lang=python)
- [What Python supports](/docs/languages)
- [All Python options](/docs/config#python-options)
- [Streaming responses](./streaming)
