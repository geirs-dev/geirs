# Generated Go clients use a single JSON dialect

- **Status:** Accepted.

The Go backend uses `encoding/json/v2` throughout and requires Go 1.27 or later.
Its exact name matching and rejection of duplicate keys keep malformed input
visible. Supporting two JSON implementations would give the same generated type
different wire behavior depending on who encoded it. Generated requests explicitly
select deterministic encoding for maps.
[Go backend](../crates/geirs-lang-go/README.md)

## Rejected

- **Keep v1.** Its lenient decoding accepts malformed responses, and a required `nil` slice encodes as `null`.
- **An option that picks v1 or v2.** Every template, snapshot and toolchain check would need both forms.
- **Structs that accept missing required keys.** A missing key becomes a zero value the server never sent.
