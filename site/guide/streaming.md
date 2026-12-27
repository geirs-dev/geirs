---
description: "How geirs clients read streaming responses, such as Server-Sent Events and JSON lines, item by item as they arrive."
---

# Streaming responses

Some APIs answer with a stream instead of a single body: LLM (large language
model) completions, change feeds, log tails. For these responses, geirs
generates a method that hands you each item as it arrives.

## Read a stream

Call the method, then loop over the result. Here, `streamMessages` returns
events whose data is a `Message`:

<GLangTabs>
<template #typescript>

```ts
const stream = await api.streamMessages();
for await (const event of stream) {
  console.log(event.data.text);
}
```

`EventStream<T>` is an async iterable, and `close()` stops it early. An item that doesn't decode throws `StreamDecodeError`.

</template>
<template #python>

```python
with client.stream_messages() as stream:
    for event in stream:
        print(event.data.text)
```

With `AsyncClient`, use `async with` and `async for`. To stop early without `with`, call `close()` or `aclose()`. An item that doesn't decode raises `StreamDecodeError`.

</template>
<template #go>

```go
stream, err := client.StreamMessages(ctx, nil)
if err != nil {
	return err
}
defer stream.Close()
for stream.Next() {
	fmt.Println(stream.Current().Data.Text)
}
return stream.Err()
```

`Next()` returns `false` at the end or on an error, and `Err()` tells them apart. `Close()` stops early.

</template>
<template #swift>

```swift
let stream = try await client.streamMessages()
for try await event in stream {
    print(event.data.text)
}
```

`EventStream<T>` is an `AsyncSequence` to iterate only once. Canceling the `Task` or dropping the stream cancels the request. An item that doesn't decode throws `DecodeError`.

</template>
<template #kotlin>

```kotlin
client.streamMessages().collect { event ->
    println(event.data.text)
}
```

`EventStream<T>` is a `Flow<SseEvent<T>>` that runs on the IO dispatcher. Collect it only once.

</template>
<template #java>

```java
try (EventStream<Message> stream = client.streamMessages()) {
    for (SseEvent<Message> event : stream) {
        System.out.println(event.data().text());
    }
}
```

`EventStream<T>` is `Iterable` and `AutoCloseable`. The async methods return a `CompletableFuture` of it.

</template>
<template #rust>

```rust
let mut stream = client.stream_messages(StreamMessagesParams::default()).await?;
while let Some(event) = stream.next().await {
    println!("{}", event?.data.text);
}
```

`EventStream<T>` is a `futures` `Stream`, so import `futures::StreamExt` for `next()`. Each item is a `Result<_, StreamError>`. Dropping the stream closes the connection.

</template>
</GLangTabs>

What an item is depends on the content type of the response:

| Content type | Each item |
|---|---|
| `text/event-stream` (Server-Sent Events, SSE) | An event with `event`, `data`, `id` and `retry` (in milliseconds). `data` is a string, a model, or a union when the events have names |
| `application/x-ndjson`, `application/ndjson`, `application/jsonl`, `application/x-jsonlines`, `application/json-seq`, `*/*+json-seq` (JSON lines) | The decoded JSON value of one line. The type is `JsonLines<T>` instead of `EventStream<T>` |

Errors can come at two moments:

- **Before the stream:** an error status raises an error from the method
  itself, as for any other operation.
- **During the stream:** the loop raises an error when an item doesn't decode
  or a read fails.

geirs reads these content types as streams only on a **2xx** response. On
other statuses and in request bodies, it treats them like any other type.

### Status, headers and last event ID

Every stream gives you the status and the raw headers of the response. An SSE
stream also gives you the last event ID seen and the latest `retry` value:

| Language | Status and headers | Last event ID and retry |
|---|---|---|
| TypeScript | `status`, `headers` | `lastEventId`, `retry` |
| Python | `status_code`, `headers` | `last_event_id`, `retry` (`None` for none) |
| Go | `StatusCode()`, `Header()` | `LastEventID()` (`""` for none), `Retry()` (`0` for none) |
| Swift | `statusCode`, `headers` | `lastEventID`, `retry` (`nil` for none) |
| Kotlin | `status`, `headers` | `lastEventId`, `retry` (`null` for none) |
| Java | `statusCode()`, `headers()` | `lastEventId()`, `retry()` (empty for none) |
| Rust | `status()`, `headers()` | `last_event_id()`, `retry()` (`None` for none) |

geirs does not generate types for the headers your spec declares. The
method's documentation lists their names.

## Get JSON or a stream from one operation

Some operations offer JSON **and** a stream in the same 2xx response. LLM APIs
often do this, with a `stream: true` field in the request body. geirs then
generates two methods that take the same arguments:

- `<op>` returns the JSON.
- `<op>_stream` returns the stream. Each language cases the name in its own
  way: `completeStream`, `CompleteStream`.

geirs does **not** set `stream: true`. If the API needs it, put it in the
request body of the `_stream` call.

With several request content types, the `_stream` suffix comes last
(`login_json_stream`). If another operation already has the name, geirs numbers
the stream method.

## Resume a dropped stream

The clients do **not** reconnect. When the server closes a stream cleanly,
the iteration ends. When the connection drops, the stream raises the
transport's error.

To resume an SSE stream, if the server supports it:

1. Decide whether a retry is safe. Many streams are POST requests.
2. Wait for the `retry` time.
3. Call the method again with the last event ID in the `Last-Event-ID` header.

The loops below keep the last ID across attempts. You supply `dispatch`,
`body`, a retry limit and a backoff.

<GLangTabs>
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
</GLangTabs>

## Describe the items in your spec

Set `itemSchema` on the media type to give the type of one item. OpenAPI 3.2
introduced `itemSchema`, but geirs accepts it in 3.0 and 3.1 specs. geirs does
not accept 3.2 specs.

Without `itemSchema`, geirs reads `schema`, and reports how with
`I-STREAM-ITEM-SCHEMA`:

| Stream | `schema` | geirs reads it as |
|---|---|---|
| JSON lines | an `array` | its `items` describe one item |
| JSON lines | any other schema | one item |
| JSON lines | none | any JSON value |
| SSE | an object with only `event`, `data`, `id` and `retry` | one event |
| SSE | a `oneOf` or `anyOf` of such objects, each with a constant `event` | named events: a union, with `Unknown` for the other names |
| SSE | any other schema | the `data` field |
| SSE | none | text in `data` |

geirs decodes `data` as JSON when its schema:

- is an object, an array or a `$ref`
- or has `contentSchema` or a JSON `contentMediaType`.

A `string` schema, or no schema, keeps the raw text.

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
- The clients don't reconnect. See [Resume a dropped
  stream](#resume-a-dropped-stream).
- geirs doesn't support multi-line `application/json-seq` records: each
  record must fit on one line.
- geirs doesn't support streaming request bodies.
- TypeScript decodes 64-bit integers into `number`, so values beyond 2^53
  lose precision.
- On Apple platforms, `URLSession` ends a Swift stream without an error when
  the server closes the connection in the middle of a chunked body.
- A named event declared without `data` must still send a `data:` line,
  even an empty one, because SSE never dispatches a block without one.
- On Linux, a Swift stream runs on its own `URLSession`, made from your
  session's configuration. Your session's delegate, such as one that answers
  authentication challenges, does not see the request.
- Every built-in transport streams. The [`streaming` target
  option](/docs/config#targets) only matters for a transport that can't.
