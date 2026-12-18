package dev.bintier.control.data

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Test

class CenterEventStreamTest {
    @Test
    fun streamsEventsWithBearerAndSupportsCancellation() = runBlocking {
        var authorization = ""
        var path = ""
        val server = HttpTestServer { request ->
            authorization = request.headers["authorization"].orEmpty()
            path = request.path
            TestResponse(
                status = 200,
                body = "event: ready\ndata: {}\n\nevent: rooms\ndata: {}\n\n",
                contentType = "text/event-stream; charset=utf-8",
            )
        }
        val gotRooms = CompletableDeferred<Unit>()
        val events = mutableListOf<SseEvent>()
        val stream = CenterEventStream(server.baseUrl)
        val job = launch(Dispatchers.Default) {
            stream.run(
                token = "saved-token",
                onState = {},
                onEvent = {
                    events += it
                    if (it.name == "rooms") gotRooms.complete(Unit)
                },
            )
        }
        try {
            withTimeout(3_000) { gotRooms.await() }
            job.cancelAndJoin()
            assertEquals("Bearer saved-token", authorization)
            assertEquals("/api/client/events", path)
            assertEquals(listOf("ready", "rooms"), events.map { it.name })
        } finally {
            job.cancelAndJoin()
            server.close()
        }
    }

    @Test
    fun notFoundSwitchesToUnsupportedState() = runBlocking {
        val server = HttpTestServer { TestResponse(404, """{"error":"not found"}""") }
        val states = mutableListOf<EventStreamState>()
        try {
            withTimeout(3_000) {
                CenterEventStream(server.baseUrl).run(
                    token = "saved-token",
                    onState = { states += it },
                    onEvent = {},
                )
            }
            assertEquals(EventStreamState.UNSUPPORTED, states.last())
        } finally {
            server.close()
        }
    }

    @Test
    fun unauthorizedEmitsTerminalStateWithoutRetry() = runBlocking {
        var calls = 0
        val server = HttpTestServer {
            calls += 1
            TestResponse(401, """{"error":"invalid session"}""")
        }
        val states = mutableListOf<EventStreamState>()
        try {
            withTimeout(3_000) {
                CenterEventStream(server.baseUrl).run(
                    token = "expired-token",
                    onState = { states += it },
                    onEvent = {},
                )
            }
            assertEquals(listOf(EventStreamState.CONNECTING, EventStreamState.UNAUTHORIZED), states)
            assertEquals(1, calls)
        } finally {
            server.close()
        }
    }
}

