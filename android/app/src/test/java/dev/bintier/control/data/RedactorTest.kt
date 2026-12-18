package dev.bintier.control.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RedactorTest {
    @Test
    fun detectsUrlsEndpointsUuidsAndSensitiveKeys() {
        assertTrue(Redactor.containsSensitive("tcp://203.0.113.10:11010"))
        assertTrue(Redactor.containsSensitive("203.0.113.10:11010"))
        assertTrue(Redactor.containsSensitive("018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11"))
        assertTrue(Redactor.containsSensitive("network_secret=abc"))
        assertTrue(Redactor.containsSensitive("a".repeat(64)))
        assertFalse(Redactor.containsSensitive("用户名或密码错误"))
    }

    @Test
    fun unsafeMessagesFallBackAndSafeMessagesAreKept() {
        val fallback = "中心拒绝了本次请求"
        assertEquals(fallback, Redactor.sanitizeMessage("udp://hidden:22020", fallback))
        assertEquals(fallback, Redactor.sanitizeMessage("machine_id 018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11", fallback))
        assertEquals(fallback, Redactor.sanitizeMessage("x".repeat(201), fallback))
        assertEquals("用户名或密码错误", Redactor.sanitizeMessage(" 用户名或密码错误 ", fallback))
        assertEquals(fallback, Redactor.sanitizeMessage(null, fallback))
    }
}
