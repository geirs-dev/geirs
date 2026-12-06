# Acme OpenAPI fixture

A synthetic warehouse and shipping API, written for geirs: no real API is
behind it. It is the main acceptance spec. It combines in one document the
shapes the feature fixtures test one at a time: every operation shape the
conformance corpus checks (`conformance/scenarios/acme.yaml`), the union
classes, standalone WebSocket types and a form-only multipart model.

When you change it, keep `crates/geirs-normalize/tests/acme.rs` and
`acme.yaml` in step.
