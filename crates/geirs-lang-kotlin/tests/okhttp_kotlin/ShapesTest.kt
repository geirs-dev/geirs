// Parameters, response values and statuses, typed errors and bodies, on the
// `client-shapes` client.

package shapes

import geirs.bt.Stub
import geirs.bt.queryPairs
import geirs.bt.sharedHttp
import geirs.bt.text
import kotlinx.coroutines.runBlocking
import java.time.OffsetDateTime
import java.util.Base64
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertIs
import kotlin.test.assertNull
import kotlin.test.assertTrue

class ShapesTest {
    private val stub = Stub()
    private val client = Client(stub.base + "/", sharedHttp, credentials = Credentials(basicAuth = Credentials.BasicAuth("ü", "p:w")))

    @AfterTest
    fun stop() {
        stub.close()
    }

    @Test
    fun pathQueryHeaderAndAJsonValue(): Unit = runBlocking {
        stub.answer(body = """{"name":"n","unknown":1}""", headers = mapOf("Content-Type" to "application/json"))
        val small = client.manyInputs("a b/c", 7, "x&y", "1+1", "é", "", "trace", opt = "o")
        assertEquals(Small(name = "n"), small)
        val r = stub.take()
        // A trailing `/` of the base URL is dropped; `/` in a path value is escaped.
        assertEquals("/many/a%20b%2Fc/7", r.url.encodedPath)
        assertEquals(
            listOf("q1" to "x&y", "q2" to "1+1", "q3" to "é", "q4" to "", "opt" to "o"),
            r.queryPairs(),
        )
        assertEquals("trace", r.headers["X-Trace"])
        assertEquals("application/json", r.headers["Accept"])
        val basic = Base64.getEncoder().encodeToString("ü:p:w".encodeToByteArray())
        assertEquals("Basic $basic", r.headers["Authorization"])
    }

    @Test
    fun arraysAndObjectsInEveryPlace(): Unit = runBlocking {
        stub.answer(204)
        client.pathStyles(listOf(1, 2), listOf("a", "b"), PathStylesMatrix(x = 1, y = 2))
        assertEquals("/styles/1,2/.a,b/;x=1;y=2", stub.take().url.encodedPath)

        stub.answer(204)
        client.queryStyles(
            words = listOf("a", "b c"),
            pt = QueryStylesPt(x = 1, y = 2),
            maybe = null,
            `when` = OffsetDateTime.parse("2024-01-02T03:04:05+02:00"),
            flat = QueryStylesFlat(m = 3, n = "z y"),
            extra = mapOf("k1" to "a"),
        )
        assertEquals(
            listOf("words" to "a b c", "pt" to "x,1,y,2", "when" to "2024-01-02T03:04:05+02:00", "m" to "3", "n" to "z y", "k1" to "a"),
            stub.take().queryPairs(),
        )

        stub.answer(204)
        client.headerAndCookieShapes(xIds = listOf(1, 2), xObj = HeaderAndCookieShapesXObj(a = 1, b = 2), ids = listOf(3, 4), flag = true)
        val r = stub.take()
        assertEquals("1,2", r.headers["X-Ids"])
        assertEquals("a=1,b=2", r.headers["X-Obj"])
        assertEquals("ids=3,4; flag=true", r.headers["Cookie"])
    }

    @Test
    fun severalSuccessStatusesKeepTheStatusAndTheHeaders(): Unit = runBlocking {
        stub.answer(200, """{"name":"done"}""", mapOf("Content-Type" to "application/json", "X-Mode" to "fast"))
        val first = client.multiSuccess(Small(name = "n"))
        assertEquals(200, first.statusCode)
        assertEquals("fast", first.headers["x-mode"])
        assertEquals(MultiSuccessResponseBody.Status200(Small("done")), first.body)
        assertEquals("""{"name":"n"}""", stub.take().text())

        stub.answer(202, """{"id":"j1"}""")
        assertEquals(MultiSuccessResponseBody.Status202(Job("j1")), client.multiSuccess().body)
        assertEquals("", stub.take().text())

        stub.answer(204)
        assertIs<MultiSuccessResponseBody.Status204>(client.multiSuccess().body)
    }

    @Test
    fun documentedErrorsAreApiExceptionsWithTheParsedBody(): Unit = runBlocking {
        stub.answer(404, """{"f1":"missing"}""", mapOf("X-Why" to "gone"))
        val e = assertFailsWith<ApiException> { client.multiSuccess() }
        assertEquals(404, e.statusCode)
        assertEquals("gone", e.headers["X-Why"])
        assertEquals(Big(f1 = "missing"), e.parsed)
        assertEquals("""{"f1":"missing"}""", e.bodyText)

        stub.answer(503, "busy")
        assertEquals("busy", assertFailsWith<ApiException> { client.multiSuccess() }.parsed)

        stub.answer(500, "oops")
        val other = assertFailsWith<ApiException> { client.multiSuccess() }
        assertNull(other.parsed)
        assertEquals("oops", other.bodyText)

        // A documented error body that does not decode is still an ApiException.
        stub.answer(400, "not json")
        val bad = assertFailsWith<ApiException> { client.multiSuccess() }
        assertNull(bad.parsed)
        assertContentEquals("not json".encodeToByteArray(), bad.body)
        assertIs<ResponseException>(bad)
    }

    @Test
    fun undocumentedStatusesAndUndecodableBodies(): Unit = runBlocking {
        stub.answer(201, "{}")
        val e = assertFailsWith<UnexpectedStatusException> { client.multiSuccess() }
        assertEquals(201, e.statusCode)
        assertTrue(e.message!!.contains("201"))

        stub.answer(200, "{not json")
        val d = assertFailsWith<DecodeException> { client.multiSuccess() }
        assertEquals(200, d.statusCode)
        assertEquals("{not json", d.bodyText)
        assertTrue(d.cause is IllegalArgumentException, "${d.cause}")

        stub.answer(418)
        assertEquals(418, assertFailsWith<UnexpectedStatusException> { client.submitForm(SubmitFormBody("n")) }.statusCode)
    }

    @Test
    fun formBodiesAndOptionalBodies(): Unit = runBlocking {
        stub.answer(204)
        client.submitForm(SubmitFormBody(name = "a b&c", tags = listOf("x", "y"), count = 3, active = false))
        val r = stub.take()
        assertEquals("application/x-www-form-urlencoded", r.headers["Content-Type"])
        assertEquals("name=a+b%26c&tags=x&tags=y&count=3&active=false", r.text())

        stub.answer(204)
        client.putOptional(1)
        val empty = stub.take()
        assertEquals("PUT", empty.method)
        assertEquals("0", empty.headers["Content-Length"])
        assertNull(empty.headers["Content-Type"])

        stub.answer(204)
        client.putOptional(2, Small("n"), RequestOptions(headers = mapOf("content-type" to "application/vnd.small+json")))
        val typed = stub.take()
        assertEquals(listOf("application/vnd.small+json"), typed.headers.values("Content-Type"))
        assertEquals("""{"name":"n"}""", typed.text())
    }
}
