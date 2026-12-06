// Behavior tests of the `httpclient` client against an in-process JDK HTTP
// server: what the conformance corpus does not pin. Prints `FAIL <name>: …`
// per failure and exits 1 on any.
package fx.behaviour;

public final class Behaviour {
    private Behaviour() {}

    private static int failures = 0;

    @FunctionalInterface
    interface Check {
        void run() throws Exception;
    }

    static void check(String name, Check c) {
        try {
            c.run();
            System.out.println("ok " + name);
        } catch (Throwable e) {
            failures++;
            System.out.println("FAIL " + name + ": " + e);
        }
    }

    static void expect(boolean ok, String what) {
        if (!ok) {
            throw new AssertionError(what);
        }
    }

    static final java.util.concurrent.atomic.AtomicInteger REQUESTS = new java.util.concurrent.atomic.AtomicInteger();
    static final java.util.concurrent.atomic.AtomicInteger ABORTED = new java.util.concurrent.atomic.AtomicInteger();
    static final java.util.concurrent.atomic.AtomicInteger STREAMED = new java.util.concurrent.atomic.AtomicInteger();

    /** The cause of a future's failure, or {@code null} when it succeeds. */
    static Throwable failure(java.util.concurrent.CompletableFuture<?> f) throws InterruptedException {
        try {
            f.get(10, java.util.concurrent.TimeUnit.SECONDS);
            return null;
        } catch (java.util.concurrent.ExecutionException e) {
            return e.getCause();
        } catch (java.util.concurrent.TimeoutException e) {
            throw new AssertionError("the future did not complete");
        }
    }

    /** The server: `/echo` and `/open` answer the request headers (lower-cased names), `mode` picks another answer. */
    static com.sun.net.httpserver.HttpServer server() throws java.io.IOException {
        com.sun.net.httpserver.HttpServer s = com.sun.net.httpserver.HttpServer.create(new java.net.InetSocketAddress("127.0.0.1", 0), 0);
        com.sun.net.httpserver.HttpHandler echo = ex -> {
            REQUESTS.incrementAndGet();
            String query = ex.getRequestURI().getRawQuery() == null ? "" : ex.getRequestURI().getRawQuery();
            int status = 200;
            String body;
            if (query.contains("mode=404")) {
                status = 404;
                body = "{\"title\":\"gone\"}";
            } else if (query.contains("mode=418")) {
                status = 418;
                body = "teapot";
            } else if (query.contains("mode=slow") && sleep(200)) {
                body = "{}";
            } else if (query.contains("mode=bad")) {
                body = "{\"headers\": 3}";
            } else {
                StringBuilder b = new StringBuilder("{\"headers\":{");
                boolean first = true;
                for (java.util.Map.Entry<String, java.util.List<String>> e : new java.util.TreeMap<>(ex.getRequestHeaders()).entrySet()) {
                    if (!first) {
                        b.append(',');
                    }
                    first = false;
                    b.append('"').append(e.getKey().toLowerCase(java.util.Locale.ROOT)).append("\":\"")
                            .append(String.join("|", e.getValue()).replace("\"", "\\\"")).append('"');
                }
                body = b.append("}}").toString();
            }
            byte[] bytes = body.getBytes(java.nio.charset.StandardCharsets.UTF_8);
            ex.getResponseHeaders().set("Content-Type", status == 418 ? "text/plain" : "application/json");
            ex.sendResponseHeaders(status, bytes.length);
            ex.getResponseBody().write(bytes);
            ex.close();
        };
        s.createContext("/echo", echo);
        s.createContext("/open", echo);
        s.createContext("/slow", ex -> {
            REQUESTS.incrementAndGet();
            String q = ex.getRequestURI().getQuery();
            long ms = Long.parseLong(q.substring(q.indexOf('=') + 1));
            try {
                Thread.sleep(ms);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            ex.sendResponseHeaders(204, -1);
            ex.close();
        });
        s.createContext("/stream", ex -> {
            REQUESTS.incrementAndGet();
            String q = ex.getRequestURI().getQuery();
            long ms = Long.parseLong(q.substring(q.indexOf('=') + 1));
            try {
                Thread.sleep(ms);
                ex.sendResponseHeaders(200, 0);
                byte[] chunk = new byte[64 * 1024];
                for (int i = 0; i < 1024; i++) {
                    ex.getResponseBody().write(chunk);
                    ex.getResponseBody().flush();
                }
                STREAMED.incrementAndGet();
            } catch (java.io.IOException e) {
                ABORTED.incrementAndGet();
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            ex.close();
        });
        s.createContext("/events", ex -> {
            REQUESTS.incrementAndGet();
            ex.getResponseHeaders().set("Content-Type", "text/event-stream");
            ex.sendResponseHeaders(200, 0);
            try {
                for (int i = 0; i < 100000; i++) {
                    ex.getResponseBody().write(("data: " + i + "\n\n").getBytes(java.nio.charset.StandardCharsets.UTF_8));
                    ex.getResponseBody().flush();
                    Thread.sleep(10);
                }
            } catch (java.io.IOException e) {
                ABORTED.incrementAndGet();
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            ex.close();
        });
        s.createContext("/lines", ex -> {
            REQUESTS.incrementAndGet();
            byte[] bytes = "1\n\n2\r\n\u001e3\n".getBytes(java.nio.charset.StandardCharsets.UTF_8);
            ex.getResponseHeaders().set("Content-Type", "application/x-ndjson");
            ex.sendResponseHeaders(200, bytes.length);
            ex.getResponseBody().write(bytes);
            ex.close();
        });
        s.setExecutor(java.util.concurrent.Executors.newFixedThreadPool(16));
        s.start();
        return s;
    }

    /** Sleeps; {@code false}, so a condition can use it and go on. */
    static boolean sleep(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        return false;
    }

    /**
     * Answers every connection with each item as a chunk, all in one write,
     * then closes it before the final chunk.
     */
    static java.net.ServerSocket dropping(String type, java.util.List<String> items) throws java.io.IOException {
        java.net.ServerSocket server = new java.net.ServerSocket(0, 50, java.net.InetAddress.getByName("127.0.0.1"));
        StringBuilder response = new StringBuilder("HTTP/1.1 200 OK\r\nContent-Type: " + type + "\r\nTransfer-Encoding: chunked\r\n\r\n");
        for (String item : items) {
            response.append(Integer.toHexString(item.length())).append("\r\n").append(item).append("\r\n");
        }
        byte[] bytes = response.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8);
        Thread t = new Thread(() -> {
            while (!server.isClosed()) {
                try (java.net.Socket c = server.accept()) {
                    java.io.BufferedReader in = new java.io.BufferedReader(new java.io.InputStreamReader(c.getInputStream()));
                    for (String line = in.readLine(); line != null && !line.isEmpty(); line = in.readLine()) {
                        continue;
                    }
                    c.getOutputStream().write(bytes);
                    c.getOutputStream().flush();
                } catch (java.io.IOException e) {
                    // the test closed the server, or a client went away
                    continue;
                }
            }
        });
        t.setDaemon(true);
        t.start();
        return server;
    }

    /**
     * Twelve items, then an incomplete one. They are larger together than the
     * 8192 characters a reader buffers, so that some are still unread when the
     * caller pauses, and small enough for the client to receive them at once.
     */
    static java.util.List<String> padded(java.util.function.IntFunction<String> item, String end, String last) {
        java.util.List<String> all = new java.util.ArrayList<>();
        for (int i = 1; i <= 12; i++) {
            all.add(item.apply(i) + " ".repeat(1000) + end);
        }
        all.add(last);
        return all;
    }

    /** Adds the items to {@code seen}, with a pause after the first, until the stream fails. */
    static <E> void readSlowly(Iterable<E> stream, java.util.function.Consumer<E> seen) {
        boolean first = true;
        try {
            for (E e : stream) {
                seen.accept(e);
                if (first) {
                    sleep(200);
                    first = false;
                }
            }
        } catch (ApiTransportException expected) {
            return;
        }
        throw new AssertionError("the stream did not fail");
    }

    /** The body under a stream, whose own reader locks while it waits. */
    static java.io.InputStream rawBody(JsonLines<?> lines) throws ReflectiveOperationException {
        java.lang.reflect.Field f = JsonLines.class.getDeclaredField("response");
        f.setAccessible(true);
        return (java.io.InputStream) ((java.net.http.HttpResponse<?>) f.get(lines)).body();
    }

    /** Another body of the class the client reads streams with. */
    @SuppressWarnings("unchecked")
    static java.net.http.HttpResponse.BodySubscriber<java.io.InputStream> newBody(Class<?> type) throws ReflectiveOperationException {
        java.lang.reflect.Constructor<?> c = type.getDeclaredConstructor();
        c.setAccessible(true);
        return (java.net.http.HttpResponse.BodySubscriber<java.io.InputStream>) c.newInstance();
    }

    static int readByte(java.io.InputStream in) {
        try {
            return in.read();
        } catch (java.io.IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    static String header(Echo e, String name) {
        return e.headers().get(name);
    }

    public static void main(String[] args) throws Exception {
        com.sun.net.httpserver.HttpServer s = server();
        String base = "http://127.0.0.1:" + s.getAddress().getPort() + "/";
        ApiClient client = ApiClient.builder(base)
                .header("X-Default", "d")
                .header("X-Op", "default")
                .cookie("k", "v")
                .bearerToken("t1")
                .build();

        check("a nested union only counts the keys of variants that can match", () -> {
            Outer pair = Outer.fromJson(GeirsJson.parse("{\"t\":1,\"x\":2,\"y\":3}"));
            expect(pair instanceof Outer.Pair, "decoded as " + pair);
            expect("{\"t\":1,\"x\":2}".equals(pair.toJson().toString()), "lost x: " + pair.toJson());
            Outer inner = Outer.fromJson(GeirsJson.parse("{\"t\":1,\"z\":2,\"y\":3}"));
            expect(inner instanceof Outer.Inner, "decoded as " + inner);
            expect("{\"t\":1,\"z\":2,\"y\":3}".equals(inner.toJson().toString()), "lost y: " + inner.toJson());
        });
        check("a deep recursive union decodes each level once", () -> {
            String tree = "{\"v\":1,\"w\":2}";
            for (int i = 0; i < 23; i++) {
                tree = "{\"v\":1,\"w\":2,\"next\":" + tree + "}";
            }
            long start = System.nanoTime();
            Tree decoded = Tree.fromJson(GeirsJson.parse(tree));
            expect(tree.equals(decoded.toJson().toString()), "changed on the way");
            expect(System.nanoTime() - start < 5_000_000_000L, "decoding took exponential time");
        });
        check("base URL trailing slashes are trimmed", () -> {
            expect(client.echo().headers() != null, "no echo");
        });
        check("defaults, operation and credentials are sent", () -> {
            Echo e = client.echo(new EchoParams().xOp("op").c("cv"));
            expect("d".equals(header(e, "x-default")), "default header: " + e);
            expect("op".equals(header(e, "x-op")), "the operation replaces the default: " + e);
            expect("Bearer t1".equals(header(e, "authorization")), "bearer: " + e);
            expect("k=v; c=cv".equals(header(e, "cookie")), "cookies: " + e);
        });
        check("per-call headers replace every other, whatever the case", () -> {
            RequestOptions o = RequestOptions.none()
                    .header("x-op", "call")
                    .header("AUTHORIZATION", "Bearer other")
                    .header("cookie", "only=1")
                    .header("X-Default", "call-default");
            Echo e = client.echo(new EchoParams().xOp("op").c("cv"), o);
            expect("call".equals(header(e, "x-op")), "x-op: " + e);
            expect("Bearer other".equals(header(e, "authorization")), "authorization: " + e);
            expect("only=1".equals(header(e, "cookie")), "cookie: " + e);
            expect("call-default".equals(header(e, "x-default")), "default: " + e);
        });
        check("request options are immutable", () -> {
            RequestOptions a = RequestOptions.none();
            RequestOptions b = a.header("A", "1");
            expect(a.headers().isEmpty() && b.headers().size() == 1, "mutated");
            RequestOptions c = b.header("a", "2");
            expect(c.headers().size() == 1 && "2".equals(c.headers().get("a")), "case-insensitive replace: " + c.headers());
        });
        check("missing credentials: nothing is sent", () -> {
            ApiClient anonymous = ApiClient.builder(base).build();
            int before = REQUESTS.get();
            try {
                anonymous.echo();
                throw new AssertionError("no exception");
            } catch (MissingCredentialsException e) {
                expect(e.operation().equals("echo"), e.getMessage());
                expect(e.alternatives().equals(java.util.List.of(java.util.List.of("bearer"))), e.getMessage());
                expect(e instanceof ApiException, "base class");
            }
            expect(REQUESTS.get() == before, "a request was sent");
        });
        check("an anonymous alternative is the fallback", () -> {
            ApiClient anonymous = ApiClient.builder(base).build();
            Echo e = anonymous.open();
            expect(header(e, "authorization") == null, "sent credentials: " + e);
            expect("Bearer t1".equals(header(client.open(), "authorization")), "with credentials");
        });
        check("documented error status", () -> {
            try {
                client.echo(new EchoParams().mode("404"));
                throw new AssertionError("no exception");
            } catch (ApiStatusException e) {
                expect(e.statusCode() == 404, "status " + e.statusCode());
                expect(e.parsed() instanceof Problem p && "gone".equals(p.title()), "parsed " + e.parsed());
                expect(new String(e.body(), java.nio.charset.StandardCharsets.UTF_8).contains("gone"), "body");
                expect(e.headers().firstValue("content-type").orElse("").startsWith("application/json"), "headers");
            }
        });
        check("undocumented status", () -> {
            try {
                client.echo(new EchoParams().mode("418"));
                throw new AssertionError("no exception");
            } catch (UnexpectedStatusException e) {
                expect(e.statusCode() == 418, "status " + e.statusCode());
                expect("teapot".equals(new String(e.body(), java.nio.charset.StandardCharsets.UTF_8)), "body");
            }
        });
        check("a success body that does not decode", () -> {
            try {
                client.echo(new EchoParams().mode("bad"));
                throw new AssertionError("no exception");
            } catch (ResponseDecodeException e) {
                expect(e.statusCode() == 200, "status");
                expect(e.getCause() instanceof JsonDecodeException d && d.path().equals("$.headers"), "cause " + e.getCause());
            }
        });
        check("a per-call timeout fails the call", () -> {
            try {
                client.slow(1500, RequestOptions.none().timeout(java.time.Duration.ofMillis(200)));
                throw new AssertionError("no exception");
            } catch (ApiTransportException e) {
                expect(e.getCause() instanceof java.net.http.HttpTimeoutException, "cause " + e.getCause());
            }
        });
        check("the client's timeout applies and a call can turn it off", () -> {
            ApiClient quick = ApiClient.builder(base).timeout(java.time.Duration.ofMillis(200)).build();
            try {
                quick.slow(1500);
                throw new AssertionError("no exception");
            } catch (ApiTransportException e) {
                expect(e.getCause() instanceof java.net.http.HttpTimeoutException, "cause " + e.getCause());
            }
            quick.slow(400, RequestOptions.none().noTimeout());
            quick.slow(400, RequestOptions.none().timeout(java.time.Duration.ZERO));
            quick.slow(400, RequestOptions.none().timeout(java.time.Duration.ofSeconds(5)));
        });
        check("an interrupted thread keeps its interrupt flag", () -> {
            Thread.currentThread().interrupt();
            try {
                client.slow(300);
                throw new AssertionError("no exception");
            } catch (ApiTransportException e) {
                expect(Thread.interrupted(), "the interrupt flag was cleared");
                expect(e.getCause() instanceof InterruptedException, "cause " + e.getCause());
            }
        });
        check("an injected HttpClient is used", () -> {
            java.net.http.HttpClient http = java.net.http.HttpClient.newBuilder().version(java.net.http.HttpClient.Version.HTTP_1_1).build();
            ApiClient c = ApiClient.builder(java.net.URI.create(base)).httpClient(http).bearerToken("t").build();
            expect(c.httpClient() == http, "not the injected client");
            expect("Bearer t".equals(header(c.echo(), "authorization")), "call");
        });
        check("one client is safe to share between threads", () -> {
            java.util.concurrent.ExecutorService pool = java.util.concurrent.Executors.newFixedThreadPool(8);
            java.util.List<java.util.concurrent.Future<String>> results = new java.util.ArrayList<>();
            for (int i = 0; i < 40; i++) {
                String v = "v" + i;
                results.add(pool.submit(() -> header(client.echo(new EchoParams().xOp(v)), "x-op")));
            }
            for (int i = 0; i < 40; i++) {
                expect(("v" + i).equals(results.get(i).get()), "result " + i);
            }
            pool.shutdown();
        });
        check("a null credential is refused", () -> {
            try {
                ApiClient.builder(base).bearerToken(null);
                throw new AssertionError("no exception");
            } catch (NullPointerException expected) {
                // as documented
            }
        });
        check("async: success, with the same options", () -> {
            Echo e = client.echoAsync(new EchoParams().xOp("op"), RequestOptions.none().header("X-Default", "call")).get();
            expect("op".equals(header(e, "x-op")) && "call".equals(header(e, "x-default")), "echo " + e);
            expect("Bearer t1".equals(header(e, "authorization")), "credentials " + e);
            expect(client.slowAsync(10).get() == null, "a void operation completes with null");
        });
        check("async: error statuses complete exceptionally with the client's exceptions", () -> {
            Throwable e = failure(client.echoAsync(new EchoParams().mode("404")));
            expect(e instanceof ApiStatusException s404 && s404.statusCode() == 404 && s404.parsed() instanceof Problem, "404: " + e);
            expect(failure(client.echoAsync(new EchoParams().mode("418"))) instanceof UnexpectedStatusException, "418");
            expect(failure(client.echoAsync(new EchoParams().mode("bad"))) instanceof ResponseDecodeException, "bad body");
            java.util.concurrent.CompletableFuture<Echo> f = client.echoAsync(new EchoParams().mode("404"));
            Throwable seen = f.handle((v, err) -> err).get();
            expect(seen instanceof ApiStatusException, "a stage sees the exception itself, not a wrapper: " + seen);
        });
        check("async: missing credentials fail the future and send nothing", () -> {
            int before = REQUESTS.get();
            java.util.concurrent.CompletableFuture<Echo> f = ApiClient.builder(base).build().echoAsync();
            expect(f.isCompletedExceptionally(), "not failed at once");
            expect(failure(f) instanceof MissingCredentialsException, "cause");
            expect(REQUESTS.get() == before, "a request was sent");
        });
        check("async: timeouts", () -> {
            Throwable e = failure(client.slowAsync(1500, RequestOptions.none().timeout(java.time.Duration.ofMillis(200))));
            expect(e instanceof ApiTransportException t && t.getCause() instanceof java.net.http.HttpTimeoutException, "cause " + e);
            ApiClient quick = ApiClient.builder(base).timeout(java.time.Duration.ofMillis(200)).build();
            expect(failure(quick.slowAsync(1500)) instanceof ApiTransportException, "client timeout");
            expect(failure(quick.slowAsync(400, RequestOptions.none().noTimeout())) == null, "noTimeout");
        });
        check("async: cancelling the future cancels the request", () -> {
            int aborted = ABORTED.get();
            int streamed = STREAMED.get();
            java.util.concurrent.CompletableFuture<byte[]> f = client.streamAsync(300);
            Thread.sleep(100);
            expect(f.cancel(true), "cancel refused");
            expect(f.isCancelled(), "not cancelled");
            try {
                f.join();
                throw new AssertionError("joined a cancelled future");
            } catch (java.util.concurrent.CancellationException expected) {
                // as documented
            }
            long until = System.nanoTime() + 10_000_000_000L;
            while (ABORTED.get() == aborted && STREAMED.get() == streamed && System.nanoTime() < until) {
                Thread.sleep(50);
            }
            expect(ABORTED.get() > aborted, "the server finished sending: the exchange was not cancelled");
            expect(client.streamAsync(0).get().length == 64 * 1024 * 1024, "the client still works");
        });
        check("streams: closing the stream drops the connection", () -> {
            int aborted = ABORTED.get();
            try (EventStream<String> events = client.events()) {
                int n = 0;
                for (SseEvent<String> e : events) {
                    expect(("" + n).equals(e.data()) && "message".equals(e.event()), "event " + n + " " + e);
                    if (++n == 3) {
                        break;
                    }
                }
                expect(n == 3, "three events");
            }
            long until = System.nanoTime() + 10_000_000_000L;
            while (ABORTED.get() == aborted && System.nanoTime() < until) {
                Thread.sleep(20);
            }
            expect(ABORTED.get() > aborted, "the server kept sending");
        });
        check("streams: a stream is iterated once, and is a java.util.stream.Stream too", () -> {
            try (EventStream<String> events = client.events()) {
                events.iterator();
                try {
                    events.iterator();
                    throw new AssertionError("a second iterator");
                } catch (IllegalStateException expected) {
                    // as documented
                }
            }
            try (java.util.stream.Stream<SseEvent<String>> events = client.events().stream()) {
                expect(events.limit(2).map(SseEvent::data).toList().equals(java.util.List.of("0", "1")), "stream()");
            }
            try (JsonLines<Integer> lines = client.lines()) {
                java.util.List<Integer> all = new java.util.ArrayList<>();
                lines.forEach(all::add);
                expect(all.equals(java.util.List.of(1, 2, 3)), "lines " + all);
            }
        });
        java.util.List<Integer> twelve = java.util.List.of(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12);
        check("streams: events that arrived are read before the failure", () -> {
            java.util.List<String> items = padded(i -> "id: " + i + "\ndata: " + i, "\n\n", "id: 13\ndata: x");
            try (java.net.ServerSocket server = dropping("text/event-stream", items)) {
                ApiClient c = ApiClient.builder("http://127.0.0.1:" + server.getLocalPort()).build();
                for (int run = 0; run < 3; run++) {
                    java.util.List<Integer> seen = new java.util.ArrayList<>();
                    try (EventStream<String> events = c.events()) {
                        readSlowly(events, e -> seen.add(Integer.valueOf(e.data().strip())));
                        expect(seen.equals(twelve), "run " + run + ": events " + seen);
                        expect("12".equals(events.lastEventId().orElse(null)), "run " + run + ": last event ID " + events.lastEventId());
                    }
                }
            }
        });
        check("streams: JSON lines that arrived are read before the failure", () -> {
            try (java.net.ServerSocket server = dropping("application/x-ndjson", padded(Integer::toString, "\n", "1"))) {
                ApiClient c = ApiClient.builder("http://127.0.0.1:" + server.getLocalPort()).build();
                for (int run = 0; run < 3; run++) {
                    java.util.List<Integer> seen = new java.util.ArrayList<>();
                    try (JsonLines<Integer> lines = c.linesAsync().get(10, java.util.concurrent.TimeUnit.SECONDS)) {
                        readSlowly(lines, seen::add);
                        expect(seen.equals(twelve), "run " + run + ": lines " + seen);
                    }
                }
            }
        });
        check("streams: the body is not requested before it is read", () -> {
            // A body that fails before the call returns its stream would fail the call.
            for (boolean readFirst : new boolean[] {false, true}) {
                java.net.http.HttpResponse.BodySubscriber<java.io.InputStream> body;
                try (JsonLines<Integer> lines = client.lines()) {
                    body = newBody(rawBody(lines).getClass());
                }
                java.util.concurrent.atomic.AtomicLong requested = new java.util.concurrent.atomic.AtomicLong();
                java.util.concurrent.Flow.Subscription subscription = new java.util.concurrent.Flow.Subscription() {
                    @Override
                    public void request(long n) {
                        requested.addAndGet(n);
                    }

                    @Override
                    public void cancel() {}
                };
                java.io.InputStream in = body.getBody().toCompletableFuture().get();
                java.util.concurrent.CompletableFuture<Integer> read = null;
                if (readFirst) {
                    read = java.util.concurrent.CompletableFuture.supplyAsync(() -> readByte(in));
                    sleep(100);
                    body.onSubscribe(subscription);
                } else {
                    body.onSubscribe(subscription);
                    sleep(100);
                    expect(requested.get() == 0, "requested " + requested + " before a read");
                    read = java.util.concurrent.CompletableFuture.supplyAsync(() -> readByte(in));
                }
                long until = System.nanoTime() + 10_000_000_000L;
                while (requested.get() == 0 && System.nanoTime() < until) {
                    sleep(10);
                }
                expect(requested.get() > 0, "nothing requested by a read, read first: " + readFirst);
                body.onNext(java.util.List.of(java.nio.ByteBuffer.wrap(new byte[] {7})));
                expect(read.get(10, java.util.concurrent.TimeUnit.SECONDS) == 7, "the byte");
                in.close();
            }
        });
        check("streams: closing a stream ends a read that waits", () -> {
            try (java.net.ServerSocket server = new java.net.ServerSocket(0, 1, java.net.InetAddress.getByName("127.0.0.1"))) {
                ApiClient c = ApiClient.builder("http://127.0.0.1:" + server.getLocalPort()).build();
                java.util.concurrent.CompletableFuture<JsonLines<Integer>> pending = c.linesAsync();
                try (java.net.Socket socket = server.accept()) {
                    socket.getOutputStream()
                            .write("HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n1\n\r\n"
                                    .getBytes(java.nio.charset.StandardCharsets.UTF_8));
                    socket.getOutputStream().flush();
                    JsonLines<Integer> lines = pending.get(10, java.util.concurrent.TimeUnit.SECONDS);
                    java.io.InputStream body = rawBody(lines);
                    expect(body.read() == '1' && body.read() == '\n', "the first line");
                    java.util.concurrent.CompletableFuture<Throwable> read = java.util.concurrent.CompletableFuture.supplyAsync(() -> {
                        try {
                            return new AssertionError("read " + body.read());
                        } catch (java.io.IOException e) {
                            return e;
                        }
                    });
                    sleep(100);
                    expect(!read.isDone(), "the read did not wait");
                    body.close();
                    expect(read.get(10, java.util.concurrent.TimeUnit.SECONDS) instanceof java.io.IOException, "read " + read.get());
                }
            }
        });
        check("async streams: the future completes with the stream", () -> {
            try (EventStream<String> events = client.eventsAsync().get(10, java.util.concurrent.TimeUnit.SECONDS)) {
                java.util.Iterator<SseEvent<String>> it = events.iterator();
                expect("0".equals(it.next().data()) && "1".equals(it.next().data()), "events");
            }
            try (JsonLines<Integer> lines = client.linesAsync().get(10, java.util.concurrent.TimeUnit.SECONDS)) {
                expect(lines.stream().mapToInt(Integer::intValue).sum() == 6, "lines");
            }
        });
        check("async: 40 concurrent calls on one client", () -> {
            java.util.List<java.util.concurrent.CompletableFuture<Echo>> all = new java.util.ArrayList<>();
            for (int i = 0; i < 40; i++) {
                all.add(client.echoAsync(new EchoParams().xOp("v" + i)));
            }
            java.util.concurrent.CompletableFuture.allOf(all.toArray(new java.util.concurrent.CompletableFuture<?>[0])).get();
            for (int i = 0; i < 40; i++) {
                expect(("v" + i).equals(header(all.get(i).get(), "x-op")), "result " + i);
            }
        });
        check("async: a per-call executor runs the completion", () -> {
            java.util.concurrent.atomic.AtomicInteger tasks = new java.util.concurrent.atomic.AtomicInteger();
            java.util.concurrent.ExecutorService pool = java.util.concurrent.Executors.newSingleThreadExecutor(r -> {
                Thread t = new Thread(r, "geirs-callback");
                t.setDaemon(true);
                return t;
            });
            java.util.concurrent.Executor counting = task -> {
                tasks.incrementAndGet();
                pool.execute(task);
            };
            RequestOptions o = RequestOptions.none().executor(counting).header("X-Op", "exec");
            expect(o.executor().isPresent() && RequestOptions.none().executor().isEmpty(), "executor()");
            java.util.concurrent.CompletableFuture<Echo> f = client.echoAsync(new EchoParams().xOp("ignored").mode("slow"), o);
            java.util.concurrent.CompletableFuture<String> thread = f.thenApply(e -> Thread.currentThread().getName());
            expect("exec".equals(header(f.get(), "x-op")), "options still apply");
            expect(tasks.get() >= 1, "the executor was not used");
            expect("geirs-callback".equals(thread.get()), "dependent stage ran on " + thread.get());
            // Without one, the HttpClient's executor completes the future.
            String other = client.slowAsync(100).thenApply(v -> Thread.currentThread().getName()).get();
            expect(!"geirs-callback".equals(other), "default executor " + other);
            // Failures go through the executor too.
            int before = tasks.get();
            Throwable e = failure(client.echoAsync(new EchoParams().mode("404"), RequestOptions.none().executor(counting)));
            expect(e instanceof ApiStatusException && tasks.get() > before, "failure " + e);
            pool.shutdown();
        });
        s.stop(0);
        System.out.println(failures == 0 ? "all passed" : failures + " failed");
        System.exit(failures == 0 ? 0 : 1);
    }
}
