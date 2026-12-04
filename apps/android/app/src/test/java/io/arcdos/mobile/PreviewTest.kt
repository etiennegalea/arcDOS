package io.arcdos.mobile

import io.arcdos.files.v1.Entry
import io.arcdos.files.v1.EntryKind
import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.util.Locale
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class PreviewTest {
    @Test
    fun validRangeAndEmptyFile() {
        val text = "Ġurnata 🦀"
        val bytes = text.encodeToByteArray()
        serve(bytes, bytes.size.toLong()) { api ->
            assertEquals(TextPreview(text, false), runBlocking { api.previewText(entry(bytes.size.toLong())) })
        }
        serve(byteArrayOf(), 0) { api ->
            assertEquals(TextPreview("", false), runBlocking { api.previewText(entry(0)) })
        }
    }

    @Test
    fun prefixDropsOnlyIncompleteTrailingRune() {
        val prefix = "x".repeat(32_767)
        val full = (prefix + "🦀tail").encodeToByteArray()
        serve(full.copyOf(32_768), full.size.toLong()) { api ->
            assertEquals(TextPreview(prefix, true), runBlocking { api.previewText(entry(full.size.toLong())) })
        }
    }

    @Test
    fun rejectsMalformedUtf8AndBinaryNul() {
        for (invalid in listOf(byteArrayOf(0xC3.toByte()), byteArrayOf(0))) {
            serve(invalid, invalid.size.toLong()) { api ->
                assertThrows(TextPreviewUnavailable::class.java) {
                    runBlocking { api.previewText(entry(invalid.size.toLong())) }
                }
            }
        }
    }

    @Test
    fun rejectsChangedMetadataAndMissingAuthorization() {
        val bytes = "abc".encodeToByteArray()
        serve(bytes, 3, tag = "\"wrong\"") { api ->
            assertThrows(IOException::class.java) { runBlocking { api.previewText(entry(3)) } }
        }
        serve(bytes, 3, range = "bytes 0-1/3") { api ->
            assertThrows(IOException::class.java) { runBlocking { api.previewText(entry(3)) } }
        }
        serve(bytes, 4, range = "bytes 0-3/4") { api ->
            assertThrows(IOException::class.java) { runBlocking { api.previewText(entry(4)) } }
        }
        serve(bytes, 3, status = 401) { api ->
            assertThrows(SignInRequired::class.java) { runBlocking { api.previewText(entry(3)) } }
        }
    }

    private fun entry(size: Long) = Entry.newBuilder()
        .setEntryId("entry")
        .setName("README.md")
        .setKind(EntryKind.ENTRY_KIND_FILE)
        .setSizeBytes(size)
        .setRevision("fixture")
        .build()

    private fun serve(
        bytes: ByteArray,
        length: Long,
        status: Int = if (bytes.isEmpty()) 200 else 206,
        tag: String = "\"66697874757265\"",
        range: String? = if (bytes.isEmpty()) null else "bytes 0-${bytes.lastIndex}/$length",
        check: (DriveApi) -> Unit,
    ) {
        // Android's test compile classpath excludes the desktop jdk.httpserver module.
        val server = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))
        server.soTimeout = 5_000
        val request = FutureTask<Triple<String, String?, String?>> {
            server.accept().use { socket ->
                socket.soTimeout = 5_000
                val reader = socket.getInputStream().bufferedReader(Charsets.US_ASCII)
                val path = reader.readLine()?.split(' ')?.getOrNull(1)
                    ?: throw IOException("Missing fixture request")
                val headers = mutableMapOf<String, String>()
                while (true) {
                    val line = reader.readLine() ?: throw IOException("Incomplete fixture request")
                    if (line.isEmpty()) break
                    require(line.length <= 8_192 && headers.size < 64) { "Fixture headers too large" }
                    headers[line.substringBefore(':').lowercase(Locale.ROOT)] = line.substringAfter(':').trim()
                }
                val response = buildString {
                    append("HTTP/1.1 $status Fixture\r\n")
                    append("ETag: $tag\r\n")
                    if (range != null) append("Content-Range: $range\r\n")
                    append("Content-Length: ${bytes.size}\r\nConnection: close\r\n\r\n")
                }.toByteArray(Charsets.US_ASCII) + bytes
                socket.getOutputStream().write(response)
                Triple(path, headers["authorization"], headers["range"])
            }
        }
        val responder = Thread(request, "preview-fixture").apply { isDaemon = true; start() }
        try {
            check(DriveApi("http://127.0.0.1:${server.localPort}") { "fixture-token" })
            assertEquals(
                Triple(
                    "/api/files/v1/entry/content",
                    "Bearer fixture-token",
                    if (length == 0L) null else "bytes=0-${minOf(length, 32_768) - 1}",
                ),
                request.get(5, TimeUnit.SECONDS),
            )
        } finally {
            server.close()
            responder.join(6_000)
        }
    }
}
