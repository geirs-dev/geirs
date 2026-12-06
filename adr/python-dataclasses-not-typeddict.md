# Python models without pydantic are dataclasses, not `TypedDict`s

- **Status:** Accepted.

`models = "dataclasses"` is the Python model backend with no runtime dependency.
Each model is a slotted, keyword-only `@dataclass` with a generated codec. Decoding
is strict and names the failing path. Fields can be renamed (`from_`) while the
codec keeps the wire names. Values become `datetime`, `UUID`, `bytes` and enums,
and `UNSET` keeps an absent field apart from `null`. The cost is one object and
one generated decoder per value. `TypedDict` stays where it fits: transport
keyword arguments and parameter groups.
[Python backend](../crates/geirs-lang-python/README.md)

## Rejected

- **A `TypedDict` model backend.** It does no validation, keeps wire names as keys
  (`d["from"]`), leaves dates, UUIDs and enums as `str`, and cannot pick a union
  variant. Passing the round-trip fixtures would need the codec it leaves out.
