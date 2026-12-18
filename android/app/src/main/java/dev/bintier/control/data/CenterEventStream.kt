package dev.bintier.control.data

import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import kotlin.coroutines.coroutineContext

data class SseEvent(val name: String, val data: String)

class SseLineParser {
    private var eventName = ""
    private val data = StringBuilder()

    fun feed(line: String): SseEvent? {
        if (line.isEmpty()) return dispatch()
        if (line.startsWith(":")) return null
        val colon = line.indexOf(':')
        val field = if (colon < 0) line else line.substring(0, colon)
        val value = if (colon < 0) "" else line.substring(colon + 1).removePrefix(" ")
        when (field) {
            "event" -> eventName = value
            "data" -> {
                if (data.isNotEmpty()) data.append('\n')
                if (data.length < MAX_EVENT_DATA) {
                    data.append(value.take(MAX_EVENT_DATA - data.length))
                }
            }
        }
        return null
    }

    private fun dispatch(): SseEvent? {
        if (eventName.isEmpty() && data.isEmpty()) return null
        val event = SseEvent(eventName.ifEmpty { "message" }, data.toString())
        eventName = ""
        data.clear()
        return event
    }

    companion object {
        private const val MAX_EVENT_DATA = 8_192
    }
}

enum class EventStreamState {
    CONNECTING,
    CONNECTED,
    RECONNECTING,
    UNSUPPORTED,
    UNAUTHORIZED,
}

class CenterEventStream(
    private val baseUrl: String,
    private val openConnection: (URL) -> HttpURLConnection = { it.openConnection() as HttpURLConnection },
) {
    suspend fun run(
        token: String,
        onState: (EventStreamState) -> Unit,
        onEvent: (SseEvent) -> Unit,
    ) {
        var attempt = 0
        while (coroutineContext.isActive) {
            onState(if (attempt == 0) EventStreamState.CONNECTING else EventStreamState.RECONNECTING)
            when (val outcome = readOnce(token, onState, onEvent)) {
                StreamOutcome.Unauthorized -> {
                    onState(EventStreamState.UNAUTHORIZED)
                    return
                }
                StreamOutcome.Unsupported -> {
                    onState(EventStreamState.UNSUPPORTED)
                    return
                }
                is StreamOutcome.Retryable -> {
                    attempt = if (outcome.stable) 0 else (attempt + 1).coerceAtMost(SSE_BACKOFF_SECONDS.lastIndex)
                    onState(EventStreamState.RECONNECTING)
                    delay(SSE_BACKOFF_SECONDS[attempt] * 1_000)
                }
            }
        }
    }

    private suspend fun readOnce(
        token: String,
        onState: (EventStreamState) -> Unit,
        onEvent: (SseEvent) -> Unit,
    ): StreamOutcome = withContext(Dispatchers.IO) {
        var connection: HttpURLConnection? = null
        val closed = AtomicBoolean(false)
        val handle = currentCoroutineContext()[Job]?.invokeOnCompletion {
            if (closed.compareAndSet(false, true)) runCatching { connection?.disconnect() }
        }
        var connectedAt = 0L
        try {
            val activeConnection = openConnection(URL(CenterApiClient.endpoint(baseUrl, "/api/client/events")))
            connection = activeConnection
            activeConnection.requestMethod = "GET"
            activeConnection.connectTimeout = 10_000
            activeConnection.readTimeout = 35_000
            activeConnection.useCaches = false
            activeConnection.instanceFollowRedirects = false
            activeConnection.setRequestProperty("Accept", "text/event-stream")
            activeConnection.setRequestProperty("Cache-Control", "no-cache")
            activeConnection.setRequestProperty("Authorization", "Bearer $token")
            activeConnection.setRequestProperty("User-Agent", "BinTierControl-Android/b1.0.0")
            when (val status = activeConnection.responseCode) {
                401, 403 -> return@withContext StreamOutcome.Unauthorized
                404, 405 -> return@withContext StreamOutcome.Unsupported
                in 200..299 -> Unit
                else -> {
                    if (status in 500..599) return@withContext StreamOutcome.Retryable(false)
                    return@withContext StreamOutcome.Retryable(false)
                }
            }
            val contentType = activeConnection.contentType.orEmpty()
            if (!contentType.contains("text/event-stream", ignoreCase = true)) {
                return@withContext StreamOutcome.Unsupported
            }
            connectedAt = System.nanoTime()
            onState(EventStreamState.CONNECTED)
            val parser = SseLineParser()
            activeConnection.inputStream.bufferedReader(Charsets.UTF_8).use { reader ->
                while (coroutineContext.isActive) {
                    val line = reader.readLine() ?: break
                    parser.feed(line)?.let(onEvent)
                }
            }
            val stable = System.nanoTime() - connectedAt > 30_000_000_000L
            StreamOutcome.Retryable(stable)
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            StreamOutcome.Retryable(false)
        } finally {
            handle?.dispose()
            if (closed.compareAndSet(false, true)) runCatching { connection?.disconnect() }
        }
    }

    private sealed interface StreamOutcome {
        data object Unauthorized : StreamOutcome
        data object Unsupported : StreamOutcome
        data class Retryable(val stable: Boolean) : StreamOutcome
    }

    companion object {
        val SSE_BACKOFF_SECONDS = listOf(1L, 2L, 4L, 8L, 16L, 32L, 60L)
    }
}
