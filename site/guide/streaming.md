---
description: "How geirs clients read streaming responses, such as Server-Sent Events and JSON lines, item by item as they arrive."
---

# Streaming responses

Some APIs answer with a stream instead of a single body: LLM (large language
model) completions, change feeds, log tails. For these responses, geirs generates a client method
that hands you each item as it arrives, instead of returning the whole body
when the connection closes.

## Supported stream types

geirs reads these content types as streams when they appear on a **2xx**
response:

| Content type | Read as |
|---|---|
| `text/event-stream` | Server-Sent Events (SSE) |
| `application/x-ndjson`, `application/ndjson`, `application/jsonl`, `application/x-jsonlines`, `application/json-seq`, `*/*+json-seq` | JSON lines: one JSON value per line |

On other statuses and in request bodies, geirs treats these types like any
other content type.

## Describing stream items

geirs takes the item type from `itemSchema` on the media type. Only
OpenAPI 3.2 defines `itemSchema`, but geirs accepts it in 3.0 and 3.1 specs
too. geirs does not accept 3.2 specs.

Most specs describe items with `schema` alone. geirs then reads `schema` as
follows, and reports each case with `I-STREAM-ITEM-SCHEMA`:

- **JSON lines:** for an `array` schema, its `items` describe one item. Any
  other schema describes one item. Without a schema, an item is any JSON
  value.
- **SSE:** an object with only `event`, `data`, `id` and `retry` properties
  describes an event. A `oneOf` or `anyOf` of such objects, each with a
  constant `event`, describes a set of **named events**. geirs generates a
  union for it that also accepts unknown events, as `Unknown`. Any
  other schema describes the `data` field. Without a schema, `data` is text.

geirs decodes an event's `data` as JSON when its schema is an object, an
array or a `$ref`, or has `contentSchema` or a JSON `contentMediaType`. A
`string` schema, or no schema, keeps the raw text.

## Getting JSON or a stream from one operation

Some operations offer JSON **and** a stream in their single 2xx response.
LLM APIs often do this: they return `application/json` or
`text/event-stream` depending on a `stream: true` field in the request body.
For these operations, geirs generates two methods that take the same
arguments:

- `<op>` returns the JSON.
- `<op>_stream` returns the stream and sends `Accept` with the streaming
  type. Each language cases the name in its own way: `completeStream`,
  `CompleteStream`.

geirs does **not** set `stream: true`. If the API needs it, put it in the
request body of the `_stream` call.

With several request content types, the `_stream` suffix comes last
(`login_json_stream`). If the name clashes with another operation, that
operation keeps its name and geirs numbers the stream method.
`I-STREAM-ALTERNATIVE` reports each of these responses.

## Reading a stream in each language

Each client sends `Accept` with the streaming type. An error status raises
an error before the method returns the stream. After that, the stream raises
an error when an item doesn't decode or a read fails.

SSE items are `SseEvent<T>`, with `event`, `data`, `id` and `retry` (in
milliseconds). `T` is a string for text data, the model for JSON data, and
the generated union for named events. JSON lines yield `T` directly.

Every stream exposes the response `status` and its raw headers. Header names
are case-insensitive. geirs does not generate types for the headers your
spec declares. The method's documentation lists their names. SSE streams also expose:

- `last_event_id`: the last event ID seen, or none until one arrives. It
  updates at each event boundary, even for an event without data.
- `retry`: the latest valid `retry:` value.

| Language | Return type | Status / headers | Last event ID / retry |
|---|---|---|---|
| Rust | `EventStream<T>` / `JsonLines<T>`: a `futures` `Stream` of `Result<_, StreamError>`; dropping it closes the connection | `status()`, `headers()` | `last_event_id() -> Option<&str>`, `retry() -> Option<Duration>` |
| Python | `EventStream[T]` / `JsonLines[T]` (sync) and `AsyncEventStream[T]` / `AsyncJsonLines[T]` (async); `for` / `async for`, `with` or `close()` / `aclose()` to stop early; decode errors raise `StreamDecodeError` | `status_code`, `headers` | `last_event_id: str \| None`, `retry: int \| None` (ms) |
| Go | `*EventStream[T]` / `*JsonLines[T]` with `Next() bool`, `Current()`, `Err() error`, `Close() error` | `StatusCode()`, `Header()` | `LastEventID()` (`""` for none), `Retry()` (`0` for none) |
| TypeScript | `EventStream<T>` / `JsonLines<T>`: async iterables with `close()`; decode errors throw `StreamDecodeError` | `status`, `headers` (`Headers`) | `lastEventId`, `retry` |
| Kotlin | `EventStream<T>` (a `Flow<SseEvent<T>>`) / `JsonLines<T>` (a `Flow<T>`); cold, collect it once on the IO dispatcher | `status`, `headers` (`okhttp3.Headers`) | `lastEventId: String?`, `retry: Long?` |
| Java | `EventStream<T>` / `JsonLines<T>`: `Iterable` and `AutoCloseable` (use try-with-resources); the async methods return a `CompletableFuture` of it | `statusCode()`, `headers()` | `lastEventId() -> Optional<String>`, `retry() -> OptionalLong` |
| Swift | `EventStream<T>` / `JsonLines<T>`: an `AsyncSequence` to iterate once with `for try await`; canceling the `Task` or dropping the stream cancels the request; decode errors throw `DecodeError` | `statusCode`, `headers` (`HTTPHeaders`) | `lastEventID: String?`, `retry: Int?` (ms) |

On Linux, a Swift stream runs on a `URLSession` made from your session's
configuration, because `FoundationNetworking` has no per-task delegates.
Your session's own delegate, such as one that answers authentication
challenges, does not see that request.

## Set `streaming` for transports that can't stream

A transport is the HTTP library a client uses. Every built-in transport
streams. For a transport that can't, geirs doesn't generate the operations
whose only response is a stream, and logs `W-STREAM-UNSUPPORTED` for each
one.

The `streaming` target option controls this for any transport that can't
stream:

```toml
[[targets]]
language = "python"
models = "pydantic2"
out = "gen/python"
streaming = "skip"   # "warn" (default) | "skip" | "error"
```

- `warn` (default): skip those operations and log a warning for each one.
- `skip`: skip them without a warning.
- `error`: fail with `E-CAPABILITY-MISSING`.

In every mode, an operation that offers both JSON and a stream keeps its JSON
method.

## Resuming a dropped stream

The clients do **not** reconnect. When the server closes a stream cleanly,
the iteration ends. When the connection drops, the stream raises the
transport's error.

Your application decides whether a retry is safe (many streams are POSTs),
whether it can send the body again, and how long to wait. To resume an SSE
stream, wait for the `retry` time. Then send the last event ID in the
`Last-Event-ID` request header, using the per-request header option. The
server must support resuming.

The loops below keep the last ID across attempts. You supply `dispatch`,
`body`, a retry limit and a backoff.

<GLangTabs>
<template #rust>

```rust
let mut last: Option<String> = None;
loop {
    let mut opts = RequestOptions::new();
    if let Some(id) = &last {
        opts = opts.header("Last-Event-ID", id);
    }
    let mut stream = client.with_options(opts).complete_stream(Some(&body)).await?;
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => dispatch(event),
            Err(StreamError::Transport(_)) => break, // dropped: resume
            Err(e) => return Err(e.into()),
        }
    }
    if let Some(id) = stream.last_event_id() { last = Some(id.to_owned()); }
    // a clean end after the final event: stop when your protocol says so
    tokio::time::sleep(stream.retry().unwrap_or(Duration::from_secs(1))).await;
}
```

</template>
<template #python>

```python
last = None
while True:
    headers = {"Last-Event-ID": last} if last else {}
    stream = client.complete_stream(body=body, request_options={"headers": headers})
    try:
        with stream:
            for event in stream:
                dispatch(event)
        break  # ended cleanly
    except StreamDecodeError:
        raise  # a decode error is not a drop
    except Exception:  # the transport's own error (httpx2, aiohttp): resume
        last = stream.last_event_id or last
        time.sleep((stream.retry or 1000) / 1000)
```

</template>
<template #go>

```go
last := ""
for {
	var opts []RequestOption
	if last != "" {
		opts = append(opts, WithHeader("Last-Event-ID", last))
	}
	stream, err := client.CompleteStream(ctx, body, opts...)
	if err != nil {
		return err
	}
	for stream.Next() {
		dispatch(stream.Current())
	}
	err = stream.Err()
	if id := stream.LastEventID(); id != "" {
		last = id
	}
	delay := stream.Retry()
	stream.Close()
	if err == nil {
		break // ended cleanly
	}
	time.Sleep(max(delay, time.Second)) // dropped: resume
}
```

</template>
<template #typescript>

```ts
let last: string | undefined;
for (;;) {
  const stream = await client.completeStream(
    { body },
    last ? { headers: { "Last-Event-ID": last } } : undefined,
  );
  try {
    for await (const event of stream) dispatch(event);
    break; // ended cleanly
  } catch (e) {
    if (e instanceof StreamDecodeError) throw e; // a decode error is not a drop
    last = stream.lastEventId ?? last; // dropped: resume
    await new Promise((r) => setTimeout(r, stream.retry ?? 1000));
  }
}
```

</template>
<template #kotlin>

```kotlin
var last: String? = null
while (true) {
    val options = RequestOptions(headers = last?.let { mapOf("Last-Event-ID" to it) } ?: emptyMap())
    val stream = client.completeStream(body, options)
    try {
        stream.collect { dispatch(it) }
        break // ended cleanly
    } catch (e: java.io.IOException) { // dropped: resume
        last = stream.lastEventId ?: last
        delay(stream.retry ?: 1000)
    }
}
```

</template>
<template #java>

```java
String last = null;
while (true) {
    RequestOptions options = last == null ? RequestOptions.none()
            : RequestOptions.none().header("Last-Event-ID", last);
    try (EventStream<Delta> stream = client.completeStream(body, options)) {
        try {
            for (SseEvent<Delta> event : stream) dispatch(event);
            break; // ended cleanly
        } catch (ApiTransportException e) { // dropped: resume
            last = stream.lastEventId().orElse(last);
            Thread.sleep(stream.retry().orElse(1000));
        }
    }
}
```

</template>
<template #swift>

```swift
var last: String?
while true {
    let headers = last.map { ["Last-Event-ID": $0] } ?? [:]
    let stream = try await client.completeStream(body: body, options: RequestOptions(headers: headers))
    do {
        for try await event in stream {
            dispatch(event)
        }
        break // ended cleanly
    } catch let error as DecodeError {
        throw error // a decode error is not a drop
    } catch { // the URLError of a dropped connection: resume
        last = stream.lastEventID ?? last
        try await Task.sleep(for: .milliseconds(stream.retry ?? 1000))
    }
}
```

</template>
</GLangTabs>

## Diagnostics

| Code | Meaning |
|---|---|
| `E-STREAM-INVALID` | A streaming 2xx sits beside another 2xx response, or a non-string `data` schema has a non-JSON `contentMediaType`. geirs generates nothing. |
| `I-STREAM-ALTERNATIVE` | A response offers JSON and a stream: `<op>` returns the JSON, and `<op>_stream` returns the stream. |
| `I-STREAM-ITEM-SCHEMA` | How geirs read a plain `schema` as an item or event schema. |

To see these diagnostics without generating anything, run `geirs lint`.

## Limits

- A streaming 2xx must be the operation's only 2xx response. A JSON
  alternative inside the same response is fine.
- The clients don't reconnect. See [Resuming a dropped
  stream](#resuming-a-dropped-stream).
- geirs doesn't support multi-line `application/json-seq` records: each
  record must fit on one line.
- geirs doesn't support streaming request bodies.
- TypeScript decodes 64-bit integers into `number`, so values beyond 2^53
  lose precision.
- On Apple platforms, `URLSession` ends a Swift stream without an error when
  the server closes the connection in the middle of a chunked body.
- A named event declared without `data` must still send a `data:` line,
  even an empty one, because SSE never dispatches a block without one.
