// Multipart and urlencoded bodies with files, on the `multipart` client.

package multipart

import geirs.bt.Stub
import geirs.bt.parts
import geirs.bt.sharedHttp
import geirs.bt.text
import kotlinx.coroutines.runBlocking
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class MultipartTest {
    private val stub = Stub()
    private val client = Client(stub.base, sharedHttp)

    @AfterTest
    fun stop() {
        stub.close()
    }

    @Test
    fun aFormModelWithAFile(): Unit = runBlocking {
        stub.answer(204)
        client.upload(UploadForm(FileUpload(byteArrayOf(0, 1, 2), "a \"q\".zip"), name = Nullable.Value("n"), dryRun = true))
        val r = stub.take()
        assertTrue(r.headers["Content-Type"]!!.startsWith("multipart/form-data; boundary="))
        val parts = r.parts()
        assertEquals(listOf("file", "name", "dry_run"), parts.map { it.name })
        // The encoding's content type, when the file has none.
        assertEquals("application/zip", parts[0].contentType)
        assertEquals("a %22q%22.zip", parts[0].fileName)
        assertContentEquals(byteArrayOf(0, 1, 2), parts[0].bytes)
        assertEquals("n", parts[1].text)
        assertNull(parts[1].fileName)
        assertEquals("true", parts[2].text)

        // `Nullable.Absent` and `null` send no part.
        stub.answer(204)
        client.upload(UploadForm(FileUpload(ByteArray(0), contentType = "application/x-zip")))
        val only = stub.take().parts()
        assertEquals(listOf("file"), only.map { it.name })
        assertEquals("application/x-zip", only[0].contentType)
    }

    @Test
    fun anInlineSchemaWithRepeatedFilesAndAJsonPart(): Unit = runBlocking {
        stub.answer(204)
        client.inlineUpload(
            InlineUploadBody(
                files = listOf(FileUpload("a".encodeToByteArray(), "a.txt", "text/plain"), FileUpload("b".encodeToByteArray(), "b.bin")),
                meta = InlineUploadRequestMeta(tag = "t"),
            ),
        )
        val parts = stub.take().parts()
        assertEquals(listOf("files", "files", "meta"), parts.map { it.name })
        assertEquals(listOf("text/plain", "application/octet-stream", "application/json"), parts.map { it.contentType })
        assertEquals(listOf("a.txt", "b.bin", null), parts.map { it.fileName })
        assertEquals("""{"tag":"t"}""", parts[2].text)

        // An optional body left out: no body at all.
        stub.answer(204)
        client.inlineUpload()
        assertEquals("", stub.take().text())
    }

    @Test
    fun oneMethodPerRequestContent(): Unit = runBlocking {
        stub.answer(204)
        client.login(LoginBody("ann", "p w", remember = true))
        val form = stub.take()
        assertEquals("application/x-www-form-urlencoded", form.headers["Content-Type"])
        assertEquals("username=ann&password=p+w&remember=true", form.text())

        stub.answer(204)
        client.loginJson(Credentials("ann"))
        val json = stub.take()
        assertEquals("application/json", json.headers["Content-Type"])
        assertEquals("""{"username":"ann"}""", json.text())
    }

    @Test
    fun bytesInsideJsonAreBase64(): Unit = runBlocking {
        stub.answer(200, """{"name":"n","content":"AAEC"}""", mapOf("Content-Type" to "application/json"))
        val a = client.getAttachment("a 1/2")
        assertContentEquals(byteArrayOf(0, 1, 2), a.content)
        assertEquals("/attachments/a%201%2F2", stub.take().url.encodedPath)
    }
}
