package dev.bintier.control.data

import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.Executors
import kotlin.concurrent.thread

internal data class TestRequest(
    val method: String,
    val path: String,
    val query: String,
    val headers: Map<String, String>,
    val body: String,
)

internal data class TestResponse(
    val status: Int,
    val body: String,
    val contentType: String = "application/json; charset=utf-8",
)

internal class HttpTestServer(private val handler: (TestRequest) -> TestResponse) : Closeable {
    private val serverSocket = ServerSocket(0, 20, InetAddress.getByName("127.0.0.1"))
    private val pool = Executors.newCachedThreadPool()
    val baseUrl: String = "http://127.0.0.1:${serverSocket.localPort}"

    init {
        thread(name = "bintier-test-http", isDaemon = true) {
            acceptLoop()
        }
    }

    private fun acceptLoop() {
        while (!serverSocket.isClosed) {
            val socket = try {
                serverSocket.accept()
            } catch (_: Exception) {
                return
            }
            pool.execute {
                runCatching { serve(socket) }
            }
        }
    }

    private fun serve(socket: Socket) {
        socket.use { client ->
            client.soTimeout = 5_000
            val input = BufferedInputStream(client.getInputStream())
            val requestLine = readLine(input) ?: return
            val parts = requestLine.split(' ')
            if (parts.size < 2) return
            val headers = mutableMapOf<String, String>()
            while (true) {
                val line = readLine(input) ?: break
                if (line.isEmpty()) break
                val colon = line.indexOf(':')
                if (colon > 0) {
                    headers[line.substring(0, colon).trim().lowercase()] = line.substring(colon + 1).trim()
                }
            }
            val length = headers["content-length"]?.toIntOrNull()?.coerceIn(0, 1_048_576) ?: 0
            val bodyBytes = ByteArray(length)
            var offset = 0
            while (offset < length) {
                val read = input.read(bodyBytes, offset, length - offset)
                if (read < 0) break
                offset += read
            }
            val response = handler(
                TestRequest(
                    method = parts[0].uppercase(),
                    path = parts[1].substringBefore('?'),
                    query = parts[1].substringAfter('?', ""),
                    headers = headers,
                    body = bodyBytes.copyOf(offset).toString(Charsets.UTF_8),
                ),
            )
            val responseBody = response.body.toByteArray(Charsets.UTF_8)
            val head = buildString {
                append("HTTP/1.1 ${response.status} ${reason(response.status)}\r\n")
                append("Content-Type: ${response.contentType}\r\n")
                append("Content-Length: ${responseBody.size}\r\n")
                append("Connection: close\r\n")
                append("\r\n")
            }
            val output = client.getOutputStream()
            output.write(head.toByteArray(Charsets.US_ASCII))
            if (response.body.isNotEmpty()) output.write(responseBody)
            output.flush()
        }
    }

    private fun readLine(input: BufferedInputStream): String? {
        val buffer = ByteArrayOutputStream()
        while (true) {
            val next = input.read()
            if (next < 0) return if (buffer.size() == 0) null else buffer.toString(Charsets.UTF_8.name())
            if (next == '\n'.code) {
                val line = buffer.toString(Charsets.UTF_8.name())
                return line.removeSuffix("\r")
            }
            if (buffer.size() < 32_768) buffer.write(next)
        }
    }

    private fun reason(status: Int): String = when (status) {
        200 -> "OK"
        204 -> "No Content"
        400 -> "Bad Request"
        401 -> "Unauthorized"
        403 -> "Forbidden"
        404 -> "Not Found"
        409 -> "Conflict"
        429 -> "Too Many Requests"
        in 500..599 -> "Server Error"
        else -> "Response"
    }

    override fun close() {
        runCatching { serverSocket.close() }
        pool.shutdownNow()
    }
}

