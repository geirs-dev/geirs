// Escaped and renamed names, taken type names, GET with a body, inline
// multipart with a file, raw bytes in a form, declared success headers, on
// the `edges` client (tests/okhttp_specs/edges.yaml).

package edges

import geirs.bt.Stub
import geirs.bt.parts
import geirs.bt.queryPairs
import geirs.bt.sharedHttp
import geirs.bt.text
import kotlinx.coroutines.runBlocking
import java.time.OffsetDateTime
import java.util.UUID
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertIs
import kotlin.test.assertNull
import kotlin.test.assertTrue

class EdgesTest {
    private val stub = Stub()

    // A model is named `Client`: the client is `Client2`.
    private val client = Client2(stub.base, sharedHttp, credentials = Credentials(apiKeys = mapOf("key_query" to "k")))

    @AfterTest
    fun stop() {
        stub.close()
    }

    @Test
    fun renamedArgumentsKeepTheirWireNames(): Unit = runBlocking {
        stub.answer(200, """{"a":"x"}""")
        val got = client.getThing(
            type = GetThingType.B,
            id = 7,
            id2 = 8,
            url = "https://x.example/a?b",
            ctx = OffsetDateTime.parse("2024-05-06T07:08:09Z"),
            options_ = "o",
            body_ = "b",
            form_ = "f",
            encodeText_ = "e",
            defaultJson_ = "d",
            kotlin_ = "k",
            default = "df",
            `in` = "i",
            ids = listOf(1, null, 3),
            maybe = UUID.fromString("123E4567-E89B-12D3-A456-426614174000"),
            `when` = "2024-01-01",
            shape = Shape.Integer(5),
        )
        assertEquals(GetThing2xxResponse(a = "x"), got)
        val r = stub.take()
        assertEquals("/things/b/7", r.url.encodedPath)
        assertEquals(
            listOf(
                "key" to "k",
                "id" to "8",
                "url" to "https://x.example/a?b",
                "options" to "o",
                "body" to "b",
                "form" to "f",
                "encodeText" to "e",
                "defaultJson" to "d",
                "kotlin" to "k",
                "default" to "df",
                "in" to "i",
                "ids" to "1,3",
                "maybe" to "123e4567-e89b-12d3-a456-426614174000",
                "shape" to "5",
            ),
            r.queryPairs(),
        )
        assertEquals("2024-05-06T07:08:09Z", r.headers["ctx"])
        assertEquals("when=2024-01-01", r.headers["Cookie"])
    }

    @Test
    fun aNullableJsonSuccessAndATakenErrorName(): Unit = runBlocking {
        stub.answer(299, "null")
        assertNull(client.getThing(GetThingType.A, 1, 2, "u", OffsetDateTime.parse("2024-01-01T00:00:00Z"), ids = null))
        // A model is named `ApiException`: the client's is `ApiException2`.
        stub.answer(418, """{"title":"teapot"}""")
        val e = assertFailsWith<ApiException2> {
            client.getThing(GetThingType.of("new"), 1, 2, "u", OffsetDateTime.parse("2024-01-01T00:00:00Z"), ids = emptyList())
        }
        assertEquals(Problem("teapot"), e.parsed)
        stub.answer(409, """{"code":3}""")
        assertEquals(ApiException(code = 3), assertFailsWith<ApiException2> { client.getClient() }.parsed)
        stub.answer(200, """{"name":"c"}""")
        assertEquals(Client(name = "c"), client.getClient())
    }

    @Test
    fun okhttpRefusesABodyOnGet(): Unit = runBlocking {
        val e = assertFailsWith<IllegalArgumentException> { client.searchWithBody(SearchWithBodyRequest(q = "x")) }
        assertTrue(e.message!!.contains("GET"), "${e.message}")
        assertEquals(0, stub.requests)
        // Without a body the call goes out.
        stub.answer(204)
        client.searchWithBody()
        assertEquals("", stub.take().text())
    }

    @Test
    fun formBodies(): Unit = runBlocking {
        stub.answer(204)
        client.upload(UploadBody(file = FileUpload("x".encodeToByteArray(), "x.txt"), note = "n", tags = listOf("a", "b")))
        val parts = stub.take().parts()
        assertEquals(listOf("file", "note", "tags", "tags"), parts.map { it.name })
        assertEquals("x.txt", parts[0].fileName)

        stub.answer(200, "ok", mapOf("Content-Type" to "text/plain"))
        assertEquals("ok", client.putSettings(Settings(name = Nullable.Null, level = 2, flags = listOf(true, false))))
        // An explicit `null` sends nothing in a form.
        assertEquals("level=2&flags=true&flags=false", stub.take().text())

        stub.answer(200, "ok")
        client.putSettingsMultipart(Blob(data = byteArrayOf(9, 8), label = "l"))
        val blob = stub.take().parts()
        assertEquals(listOf("data", "label"), blob.map { it.name })
        assertContentEquals(byteArrayOf(9, 8), blob[0].bytes)
        assertEquals("application/octet-stream", blob[0].contentType)
    }

    @Test
    fun aDeclaredSuccessHeaderGivesTheResponseType(): Unit = runBlocking {
        stub.answer(201, headers = mapOf("Location" to "/blobs/1"))
        val created = client.postBlob(Blob(label = "l"))
        assertEquals(201, created.statusCode)
        assertEquals("/blobs/1", created.headers["Location"])
        assertIs<PostBlobResponseBody.Status201>(created.body)
        assertEquals("""{"label":"l"}""", stub.take().text())
    }

    @Test
    fun aNestedUnionOnlyCountsTheKeysOfVariantsThatCanMatch() {
        val pair = defaultJson.decodeFromString(Outer.Serializer, """{"t":1,"x":2,"y":3}""")
        assertIs<Outer.Pair_>(pair)
        assertEquals("""{"t":1,"x":2}""", defaultJson.encodeToString(Outer.Serializer, pair))
        val inner = defaultJson.decodeFromString(Outer.Serializer, """{"t":1,"z":2,"y":3}""")
        assertIs<Outer.Inner>(inner)
        assertEquals("""{"t":1,"z":2,"y":3}""", defaultJson.encodeToString(Outer.Serializer, inner))
    }

    @Test
    fun aDeepRecursiveUnionDecodesEachLevelOnce() {
        var tree = """{"v":1,"w":2}"""
        repeat(23) { tree = """{"v":1,"w":2,"next":$tree}""" }
        val start = System.nanoTime()
        val decoded = defaultJson.decodeFromString(Tree.Serializer, tree)
        assertEquals(tree, defaultJson.encodeToString(Tree.Serializer, decoded))
        assertTrue(System.nanoTime() - start < 5_000_000_000L, "decoding took exponential time")
    }
}
