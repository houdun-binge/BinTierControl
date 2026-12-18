package dev.bintier.control

import org.junit.Assert.assertEquals
import org.junit.Test

class VpnConsentPolicyTest {
    @Test
    fun resetsWhenNoRequestIsPending() {
        assertEquals(
            VpnConsentRequestState.IDLE,
            vpnConsentRequestState(
                promptSerial = 0L,
                pendingRoomId = null,
                handledSerial = 1L,
            ),
        )
    }

    @Test
    fun reusesSerialAfterLogoutThenHandlesNextRequest() {
        val afterLogout = vpnConsentRequestState(
            promptSerial = 0L,
            pendingRoomId = null,
            handledSerial = 1L,
        )
        val nextRequest = vpnConsentRequestState(
            promptSerial = 1L,
            pendingRoomId = "room-1",
            handledSerial = 0L,
        )
        assertEquals(VpnConsentRequestState.IDLE, afterLogout)
        assertEquals(VpnConsentRequestState.PROMPT, nextRequest)
    }

    @Test
    fun ignoresAlreadyHandledRequest() {
        assertEquals(
            VpnConsentRequestState.ALREADY_HANDLED,
            vpnConsentRequestState(
                promptSerial = 2L,
                pendingRoomId = "room-1",
                handledSerial = 2L,
            ),
        )
    }
}
