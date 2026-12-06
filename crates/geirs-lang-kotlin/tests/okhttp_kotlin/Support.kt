// Helpers for the behavior tests of the generated okhttp clients: a
// MockWebServer per test, canned answers and the recorded requests.

package geirs.bt

import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.Headers.Companion.headersOf
import okhttp3.MultipartReader
import okhttp3.OkHttpClient
import okio.Buffer
import java.util.concurrent.TimeUnit

/** One server per test; `close()` it. */
class Stub : AutoCloseable {
    val server: MockWebServer = MockWebServer().also { it.start() }

    /** The base URL of the API (the server's root, no trailing slash). */
    val base: String = server.url("/").toString().trimEnd('/')

    fun answer(
        code: Int = 200,
        body: String = "",
        headers: Map<String, String> = emptyMap(),
        configure: MockResponse.Builder.() -> Unit = {},
    ) {
        val builder = MockResponse.Builder().code(code).body(body)
        for ((name, value) in headers) {
            builder.addHeader(name, value)
        }
        builder.configure()
        server.enqueue(builder.build())
    }

    fun answerBytes(code: Int, body: ByteArray, contentType: String) {
        server.enqueue(MockResponse.Builder().code(code).addHeader("Content-Type", contentType).body(Buffer().write(body)).build())
    }

    /** The next request the server saw. */
    fun take(): RecordedRequest = server.takeRequest(10, TimeUnit.SECONDS) ?: error("the server saw no request")

    val requests: Int
        get() = server.requestCount

    override fun close() {
        server.close()
    }
}

/** One OkHttpClient for every test, as an app would share it. */
val sharedHttp: OkHttpClient = OkHttpClient()

fun RecordedRequest.text(): String = body?.utf8() ?: ""

fun RecordedRequest.bytes(): ByteArray = body?.toByteArray() ?: ByteArray(0)

/** The decoded query pairs, in order. */
fun RecordedRequest.queryPairs(): List<Pair<String, String?>> {
    val url = url
    return (0 until url.querySize).map { url.queryParameterName(it) to url.queryParameterValue(it) }
}

class ReadPart(val name: String?, val fileName: String?, val contentType: String?, val bytes: ByteArray) {
    val text: String
        get() = bytes.decodeToString()
}

/** The parts of a multipart/form-data request. */
fun RecordedRequest.parts(): List<ReadPart> {
    val type = headers["Content-Type"] ?: error("no Content-Type")
    val boundary = type.substringAfter("boundary=", "").ifEmpty { error("no boundary in $type") }
    val out = mutableListOf<ReadPart>()
    MultipartReader(Buffer().write(bytes()), boundary).use { reader ->
        while (true) {
            val part = reader.nextPart() ?: break
            val disposition = part.headers["Content-Disposition"] ?: ""
            fun param(key: String): String? =
                Regex("$key=\"([^\"]*)\"").find(disposition)?.groupValues?.get(1)
            out += ReadPart(param("name"), param("filename"), part.headers["Content-Type"], part.body.readByteArray())
        }
    }
    return out
}

/** Headers of a canned answer. */
fun jsonHeaders(): okhttp3.Headers = headersOf("Content-Type", "application/json")
