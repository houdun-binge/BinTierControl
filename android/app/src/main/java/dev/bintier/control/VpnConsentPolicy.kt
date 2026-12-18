package dev.bintier.control

internal enum class VpnConsentRequestState {
    IDLE,
    PROMPT,
    ALREADY_HANDLED,
}

internal fun vpnConsentRequestState(
    promptSerial: Long,
    pendingRoomId: String?,
    handledSerial: Long,
): VpnConsentRequestState = when {
    pendingRoomId == null -> VpnConsentRequestState.IDLE
    promptSerial <= handledSerial -> VpnConsentRequestState.ALREADY_HANDLED
    else -> VpnConsentRequestState.PROMPT
}
