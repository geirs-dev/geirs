// Text and binary bodies and responses, on the `binary-and-text-responses`
// client.

package binary

import geirs.bt.Stub
import geirs.bt.bytes
import geirs.bt.sharedHttp
import kotlinx.coroutines.runBlocking
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertIs

class BinaryTest {
    private val stub = Stub()
    private val client = Client(stub.base, sharedHttp)

    @AfterTest
    fun stop() {
        stub.close()
    }

    @Test
    fun textResponsesUseTheirCharset(): Unit = runBlocking {
        stub.answerBytes(200, "café;1\n".toByteArray(Charsets.ISO_8859_1), "text/csv; charset=ISO-8859-1")
        val csv = client.exportCsv()
        assertEquals(ExportCsvResponseBody.Status200("café;1\n"), csv.body)
        assertEquals("text/csv", stub.take().headers["Accept"])

        stub.answer(200, "é", mapOf("Content-Type" to "text/csv", "X-Rate-Limit" to "10"))
        val utf8 = client.exportCsv()
        assertEquals(ExportCsvResponseBody.Status200("é"), utf8.body)
        assertEquals("10", utf8.headers["X-Rate-Limit"])
    }

    @Test
    fun bytesGoAndComeBackUnchanged(): Unit = runBlocking {
        val data = ByteArray(256) { it.toByte() }
        stub.answerBytes(200, data.reversedArray(), "application/zip")
        assertContentEquals(data.reversedArray(), client.exportZip(data))
        val r = stub.take()
        assertEquals("application/octet-stream", r.headers["Content-Type"])
        assertEquals("application/zip, application/problem+json", r.headers["Accept"])
        assertContentEquals(data, r.bytes())

        stub.answer(422, """{"title":"bad"}""", mapOf("Content-Type" to "application/problem+json"))
        assertEquals(Problem("bad"), assertFailsWith<ApiException> { client.exportZip() }.parsed)
    }

    @Test
    fun textBodiesKeepTheirMediaType(): Unit = runBlocking {
        stub.answer(204)
        assertIs<PutNoteResponseBody.Status204>(client.putNote("# hi é").body)
        val r = stub.take()
        assertEquals("text/markdown", r.headers["Content-Type"])
        assertEquals("# hi é", r.body?.utf8())

        stub.answer(200, "<p/>", mapOf("Content-Type" to "application/xml"))
        val xml = client.putNote().body
        assertIs<PutNoteResponseBody.Status200>(xml)
        assertContentEquals("<p/>".encodeToByteArray(), xml.value)
    }
}
