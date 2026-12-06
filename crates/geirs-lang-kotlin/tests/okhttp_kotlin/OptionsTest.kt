// Per-call and default options, credentials, timeouts, cancellation and
// concurrency, on the `security-schemes` client.

package security

import geirs.bt.Stub
import geirs.bt.sharedHttp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import mockwebserver3.SocketEffect
import okhttp3.Call
import okhttp3.EventListener
import okhttp3.OkHttpClient
import java.io.IOException
import java.io.InterruptedIOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeSource

class OptionsTest {
    private val stub = Stub()

    @AfterTest
    fun stop() {
        stub.close()
    }

    private fun client(
        credentials: Credentials = Credentials(),
        defaultHeaders: Map<String, String> = emptyMap(),
        cookies: Map<String, String> = emptyMap(),
        timeout: Duration? = null,
        http: OkHttpClient = sharedHttp,
    ) = Client(stub.base, http, defaultHeaders, timeout, cookies, credentials)

    @Test
    fun defaultHeadersThenOperationThenCallWhateverTheCase(): Unit = runBlocking {
        val c = client(
            Credentials(apiKeys = mapOf("api_key_header" to "k1", "api_key_query" to "q1")),
            defaultHeaders = mapOf("User-Agent" to "app/1.0", "x-api-key" to "default", "X-Extra" to "1"),
        )
        stub.answer()
        c.bearerOrKey()
        val r = stub.take()
        assertEquals("app/1.0", r.headers["User-Agent"])
        assertEquals("1", r.headers["X-Extra"])
        // The operation's credential replaces the default of that name.
        assertEquals(listOf("k1"), r.headers.values("X-API-Key"))
        assertEquals("q1", r.url.queryParameter("api_key"))

        stub.answer()
        c.bearerOrKey(options = RequestOptions(headers = mapOf("x-API-key" to "call", "authorization" to "Bearer call")))
        val r2 = stub.take()
        assertEquals(listOf("call"), r2.headers.values("X-API-Key"))
        assertEquals(listOf("Bearer call"), r2.headers.values("Authorization"))
    }

    @Test
    fun theFirstAlternativeWithCredentialsWins(): Unit = runBlocking {
        val c = client(Credentials(bearerToken = "t", apiKeys = mapOf("api_key_header" to "k", "api_key_query" to "q")))
        stub.answer()
        c.bearerOrKey()
        val r = stub.take()
        assertEquals("Bearer t", r.headers["Authorization"])
        assertNull(r.headers["X-API-Key"])
        assertNull(r.url.queryParameter("api_key"))
        // OAuth 2.0 takes the same token.
        stub.answer()
        c.scoped()
        assertEquals("Bearer t", stub.take().headers["Authorization"])
    }

    @Test
    fun cookiesOfTheClientAndTheCredentialsMergeAndACallReplacesThem(): Unit = runBlocking {
        val c = client(Credentials(apiKeys = mapOf("session_cookie" to "s 1")), cookies = mapOf("b" to "2", "a" to "1"))
        stub.answer()
        c.usesDefault()
        assertEquals("a=1; b=2; session_token=s 1", stub.take().headers["Cookie"])
        stub.answer()
        c.usesDefault(RequestOptions(headers = mapOf("cookie" to "only=me")))
        assertEquals(listOf("only=me"), stub.take().headers.values("Cookie"))
    }

    @Test
    fun missingCredentialsSendNothing(): Unit = runBlocking {
        val c = client()
        val e = assertFailsWith<MissingCredentialsException> { c.usesDefault() }
        assertEquals("uses_default", e.operation)
        assertEquals(listOf(listOf("session_cookie")), e.alternatives)
        val both = assertFailsWith<MissingCredentialsException> {
            client(Credentials(apiKeys = mapOf("api_key_header" to "only one of two"))).bearerOrKey()
        }
        assertEquals(listOf(listOf("bearer"), listOf("api_key_header", "api_key_query")), both.alternatives)
        assertEquals(0, stub.requests)
    }

    @Test
    fun anAnonymousAlternativeIsTheFallback(): Unit = runBlocking {
        stub.answer()
        client().optionalAuth()
        assertNull(stub.take().headers["Authorization"])
        stub.answer()
        client(Credentials(bearerToken = "t")).optionalAuth()
        assertEquals("Bearer t", stub.take().headers["Authorization"])
        stub.answer()
        client(Credentials(bearerToken = "t")).noAuth()
        assertNull(stub.take().headers["Authorization"])
    }

    @Test
    fun noAcceptWithoutDocumentedContent(): Unit = runBlocking {
        stub.answer()
        client().noAuth()
        val r = stub.take()
        assertEquals("GET", r.method)
        assertEquals("/public", r.url.encodedPath)
        assertNull(r.headers["Accept"])
    }

    @Test
    fun theClientTimeoutIsTheCallTimeout(): Unit = runBlocking {
        stub.answer { headersDelay(3, TimeUnit.SECONDS) }
        val started = TimeSource.Monotonic.markNow()
        assertFailsWith<InterruptedIOException> { client(timeout = 200.milliseconds).noAuth() }
        assertTrue(started.elapsedNow() < 2.seconds, "took ${started.elapsedNow()}")
    }

    @Test
    fun aCallTimeoutReplacesTheClientsAndCanTurnItOff(): Unit = runBlocking {
        stub.answer { headersDelay(600, TimeUnit.MILLISECONDS) }
        client(timeout = 100.milliseconds).noAuth(RequestOptions(timeout = Duration.INFINITE))
        stub.answer { headersDelay(600, TimeUnit.MILLISECONDS) }
        client(timeout = 100.milliseconds).noAuth(RequestOptions(timeout = Duration.ZERO))
        stub.answer { headersDelay(3, TimeUnit.SECONDS) }
        assertFailsWith<InterruptedIOException> { client().noAuth(RequestOptions(timeout = 150.milliseconds)) }
    }

    @Test
    fun cancellingTheCoroutineCancelsTheCall(): Unit = runBlocking {
        val canceled = CountDownLatch(1)
        val http = sharedHttp.newBuilder()
            .eventListener(
                object : EventListener() {
                    override fun canceled(call: Call) {
                        canceled.countDown()
                    }
                },
            )
            .build()
        val c = client(http = http)
        stub.answer { onResponseStart(SocketEffect.Stall) }
        val job = async(Dispatchers.Default) { c.noAuth() }
        stub.take()
        job.cancel()
        assertFailsWith<CancellationException> { job.await() }
        assertTrue(canceled.await(5, TimeUnit.SECONDS), "OkHttp did not see the cancellation")
        withTimeout(5.seconds) {
            while (http.dispatcher.runningCallsCount() > 0) {
                kotlinx.coroutines.delay(10)
            }
        }
        // The client stays usable.
        stub.answer()
        c.noAuth()
        assertEquals(2, stub.requests)
    }

    @Test
    fun oneClientServesManyCoroutines(): Unit = runBlocking {
        val c = client()
        repeat(20) { stub.answer() }
        (1..20).map { async(Dispatchers.Default) { c.noAuth() } }.awaitAll()
        assertEquals(20, stub.requests)
    }

    @Test
    fun transportErrorsPassThrough(): Unit = runBlocking {
        val gone = Stub()
        val base = gone.base
        gone.close()
        assertFailsWith<IOException> { Client(base, sharedHttp).noAuth() }
        assertFailsWith<IllegalArgumentException> { Client("not a url") }
    }
}
