# geirs-lang-python

The Python language plugin of [geirs](https://github.com/geirs-dev/geirs)
(`language = "python"`). It generates a Python 3.11+ package: `pyproject.toml`
with hatchling, src layout and `py.typed`. It formats the code with ruff.

| Selection | Generates |
|---|---|
| `models = "pydantic2"` | pydantic v2 models: `StrEnum` enums, discriminated unions, open enums and unions |
| `models = "dataclasses"` | standard-library dataclasses with generated JSON codecs and no runtime dependency |
| `transport = "httpx2"` | sync and async clients on httpx2 (`client.py`): per-operation auth, typed errors, multipart |
| `transport = "aiohttp"` | an async client on aiohttp (`client.py`, Python 3.11+): per-operation auth, typed errors, multipart |
| `transport = "none"` | models only |

Generated layout:

- `pyproject.toml`
- `src/<package>/__init__.py`
- `py.typed`
- `models/`: one module per unit of the split plan, and a lazy
  `__init__.py` that makes every name reachable as `<package>.models.X`
- `_model_runtime.py`: only the helpers the models use

```toml
[[targets]]
language  = "python"
models    = "pydantic2"
transport = "httpx2"
out       = "clients/python"
[targets.options]
package  = "acme_client"   # the importable name; default: the spec title plus `_client`
version  = "0.1.0"
python   = "3.11"          # minimum version: 3.11 to 3.13
datetime = "datetime"      # or "string"
uuid     = "uuid"          # or "string"
```

This plugin is compiled into the `geirs` command-line tool. Use it through `geirs.toml`, not as a library. Its API can change between versions.
