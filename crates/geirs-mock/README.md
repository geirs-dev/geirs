# geirs-mock

The mock HTTP server behind the conformance tests of
[geirs](https://github.com/geirs-dev/geirs). It serves the scenarios in
`conformance/scenarios/`, checks each request that a generated client sends
and records mismatches. It is not published. It is a development tool of this
repository.

```sh
cargo run -p geirs-mock -- --exit-on-stdin-close   # also --scenarios DIR, --host, --port
```

Protocol, per scenario:

1. Send `POST /__geirs/arm` with `{"scenario": "<spec>/<name>"}`. The mock
   answers `204`, or `404` for an unknown id. Arming resets the report.
2. Call the generated client with the mock's root as base URL. The mock
   compares the request with the scenario's `request` and answers with its
   `response`.
3. Send `GET /__geirs/report`. It returns
   `{"scenario", "requests", "mismatches": [..]}`. The scenario passes when
   `requests == 1`, `mismatches` is empty and the client returned what
   `expect` says.

`GET /__geirs/scenarios` lists every loaded id. A request while nothing is
armed gets a `500` and counts as a mismatch.

Comparison rules and how to add a scenario:
[`docs/conformance.md`](https://github.com/geirs-dev/geirs/blob/main/docs/conformance.md).
