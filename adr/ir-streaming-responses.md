# Streaming is part of the response type

- **Status:** Accepted.

The intermediate representation distinguishes server-sent events and JSON Lines
from buffered responses. A transport exposes a language-native stream so callers
can consume items as they arrive. The transport handles framing and the model
backend decodes the payload. Named events reuse tagged unions. This keeps stream
lifetime, cancellation and reconnection policy visible to callers while sharing
payload types with ordinary responses.
[Streaming guide](../site/guide/streaming.md)

## Rejected

- **A streaming flag on the `text` and `bytes` kinds.** A plugin can ignore a flag and buffer the body. New kinds force an exhaustive match.
- **Framing rules per transport.** SSE and JSON Lines would behave differently across languages.
- **A stream beside other 2xx responses.** The return type would depend on a runtime header.
- **Reconnecting inside the client.** Non-idempotent requests cannot be retried safely, and backoff is application policy.
