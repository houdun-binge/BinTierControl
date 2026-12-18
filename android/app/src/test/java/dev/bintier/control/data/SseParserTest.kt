package dev.bintier.control.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SseParserTest {
    @Test
    fun parsesEventNameAndMultilineData() {
        val parser = SseLineParser()
        assertNull(parser.feed(": keepalive"))
        assertNull(parser.feed("event: rooms"))
        assertNull(parser.feed("data: first"))
        assertNull(parser.feed("data: second"))
        val event = parser.feed("")

        assertEquals("rooms", event?.name)
        assertEquals("first\nsecond", event?.data)
    }

    @Test
    fun usesMessageAsDefaultEventAndResetsAfterDispatch() {
        val parser = SseLineParser()
        parser.feed("data: one")
        assertEquals(SseEvent("message", "one"), parser.feed(""))
        assertNull(parser.feed(""))
        parser.feed("event: ready")
        parser.feed("data: {}")
        assertEquals(SseEvent("ready", "{}"), parser.feed(""))
    }

    @Test
    fun capsOversizedEventPayload() {
        val parser = SseLineParser()
        parser.feed("data: " + "x".repeat(10_000))
        val event = parser.feed("")
        assertEquals(8_192, event?.data?.length)
    }

    @Test
    fun backoffIsBoundedAtSixtySeconds() {
        assertEquals(1L, CenterEventStream.SSE_BACKOFF_SECONDS.first())
        assertEquals(60L, CenterEventStream.SSE_BACKOFF_SECONDS.last())
        assertEquals(7, CenterEventStream.SSE_BACKOFF_SECONDS.size)
    }
}

