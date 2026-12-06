# Enums and tagged unions are closed by default

- **Status:** Accepted.

A closed type gives callers exhaustive cases and rejects an unexpected wire value.
Authors who need clients to tolerate new server values can set `x-geirs-open:
true`. An open enum preserves an unknown value, and an open tagged union preserves
the JSON for an unknown tag. A malformed payload for a known tag still fails
decoding.
[IR contract](../docs/ir.md#7-unions)

## Rejected

- **Open by default.** Every `match` must handle a case the description never mentions, and a stale description goes unnoticed. Open stays available per type.
- **A catch-all unit variant such as `#[serde(other)]`.** It drops the unknown value, so re-encoding loses data.
