package dev.bintier.control.ui

import dev.bintier.control.network.TunnelPhase
import dev.bintier.control.network.TunnelUiState
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkFormatTest {
    @Test
    fun tunnelLabelsDescribeOnlySafeActionsAndCounts() {
        assertTrue(tunnelStatusLabel(TunnelUiState()) == "未启动")
        val idleText = tunnelStatusDescription(TunnelUiState())
        assertTrue(idleText.contains("进入已加入"))
        assertFalse(idleText.contains("VPN 地址"))
        val connected = TunnelUiState(
            phase = TunnelPhase.CONNECTED,
            triggerRoomId = "room-1",
            triggerRoomName = "研发房间",
            connectedRoomIds = setOf("room-1", "room-2"),
        )
        val text = tunnelStatusDescription(connected)
        assertTrue(text.contains("2 个可组网房间"))
        assertTrue(text.contains("研发房间"))
        assertFalse(text.contains("http"))
        assertFalse(text.contains("secret"))
        assertTrue(tunnelIsActive(connected))
        assertFalse(tunnelIsActive(TunnelUiState(phase = TunnelPhase.ERROR, message = "组网连接失败")))
    }
}
