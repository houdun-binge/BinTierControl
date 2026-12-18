package dev.bintier.control.ui

import dev.bintier.control.domain.safeDisplayText
import dev.bintier.control.network.TunnelPhase
import dev.bintier.control.network.TunnelUiState

fun tunnelStatusLabel(network: TunnelUiState): String = when (network.phase) {
    TunnelPhase.IDLE -> "未启动"
    TunnelPhase.CONNECTING -> "正在连接"
    TunnelPhase.CONNECTED -> "已连接"
    TunnelPhase.DISCONNECTING -> "正在断开"
    TunnelPhase.ERROR -> "连接异常"
}

fun tunnelStatusDescription(network: TunnelUiState): String = when (network.phase) {
    TunnelPhase.IDLE -> if (network.message == "组网已断开") {
        "组网已断开。手动断开不会自动重连，再次进入房间后可重新连接。"
    } else {
        "组网未启动。进入已加入且可组网的房间并完成系统 VPN 授权后开始连接。"
    }

    TunnelPhase.CONNECTING -> network.message
        ?.takeIf { it.isNotBlank() }
        ?: "正在建立 EasyTier 2.7.1 组网连接。"

    TunnelPhase.CONNECTED -> {
        val entry = safeDisplayText(network.triggerRoomName, "未命名房间")
        val roomCount = network.connectedRoomIds.size
        if (roomCount > 0) {
            "已连接 $roomCount 个可组网房间，本次入口为「$entry」。网络变化时自动重连；手动断开后不会自动恢复。"
        } else {
            "组网已连接，本次入口为「$entry」。网络变化时自动重连；手动断开后不会自动恢复。"
        }
    }

    TunnelPhase.DISCONNECTING -> network.message
        ?.takeIf { it.isNotBlank() }
        ?: "正在断开组网并释放系统 VPN 接口。"

    TunnelPhase.ERROR -> network.message
        ?.takeIf { it.isNotBlank() }
        ?: "组网连接异常，请稍后重试。"
}

fun tunnelIsActive(network: TunnelUiState): Boolean =
    network.phase == TunnelPhase.CONNECTING ||
        network.phase == TunnelPhase.CONNECTED ||
        network.phase == TunnelPhase.DISCONNECTING
