package dev.bintier.control.network

import dev.bintier.control.domain.safeDisplayText
import java.net.InetAddress

data class TunBinding(
    val attached: List<String>,
    val rejected: List<String>,
    val addresses: List<String>,
    val routes: List<String>,
    val dns: String?,
) {
    fun covers(requestedNames: List<String>, requireAddress: Boolean): Boolean {
        if (rejected.isNotEmpty() || requestedNames.any { it !in attached }) return false
        return !requireAddress || (addresses.isNotEmpty() && routes.isNotEmpty())
    }

    override fun toString(): String =
        "TunBinding(attachedCount=${attached.size}, rejectedCount=${rejected.size}, addressCount=${addresses.size}, routeCount=${routes.size})"
}

data class VpnCidr(
    val address: InetAddress,
    val prefix: Int,
) {
    override fun toString(): String = "VpnCidr(prefix=$prefix)"

    companion object {
        fun parse(raw: String): VpnCidr? {
            if (raw.length !in 3..64 || raw.any { it.isWhitespace() || it.isISOControl() }) return null
            val slash = raw.lastIndexOf('/')
            if (slash <= 0 || slash != raw.indexOf('/') || slash == raw.lastIndex) return null
            val host = raw.substring(0, slash)
            val prefix = raw.substring(slash + 1).toIntOrNull() ?: return null
            val address = literalAddress(host) ?: return null
            val maxPrefix = if (address.address.size == 4) 32 else 128
            if (prefix !in 0..maxPrefix) return null
            return VpnCidr(address, prefix)
        }

        private fun literalAddress(host: String): InetAddress? {
            val looksLikeIpv4 = host.length in 7..15 &&
                host.all { it.isDigit() || it == '.' } &&
                host.count { it == '.' } == 3
            val looksLikeIpv6 = host.contains(':') &&
                host.length <= 64 &&
                host.all { it.isDigit() || it in 'a'..'f' || it in 'A'..'F' || it == ':' || it == '.' }
            if (!looksLikeIpv4 && !looksLikeIpv6) return null
            return runCatching { InetAddress.getByName(host) }.getOrNull()
        }
    }
}

data class VpnSpec(
    val addresses: List<VpnCidr>,
    val routes: List<VpnCidr>,
    val dns: List<InetAddress>,
) {
    override fun toString(): String =
        "VpnSpec(addressCount=${addresses.size}, routeCount=${routes.size}, dnsCount=${dns.size})"

    companion object {
        fun fromBinding(binding: TunBinding?): VpnSpec? {
            if (binding == null || binding.addresses.isEmpty() || binding.routes.isEmpty()) return null
            if (binding.addresses.size > 64 || binding.routes.size > 128) return null
            val addresses = binding.addresses.map { VpnCidr.parse(it) ?: return null }
            val routes = binding.routes.map { VpnCidr.parse(it) ?: return null }
            val dns = binding.dns?.takeIf { it.isNotBlank() }?.let { raw ->
                val trimmed = raw.trim()
                val fakeCidr = VpnCidr.parse("$trimmed/32") ?: VpnCidr.parse("$trimmed/128")
                fakeCidr?.address ?: return null
            }
            return VpnSpec(addresses = addresses, routes = routes, dns = listOfNotNull(dns))
        }
    }
}

enum class TunnelPhase {
    IDLE,
    CONNECTING,
    CONNECTED,
    DISCONNECTING,
    ERROR,
}

data class TunnelUiState(
    val phase: TunnelPhase = TunnelPhase.IDLE,
    val triggerRoomId: String? = null,
    val triggerRoomName: String? = null,
    val connectedRoomIds: Set<String> = emptySet(),
    val message: String? = null,
) {
    override fun toString(): String =
        "TunnelUiState(phase=$phase, triggerRoomName=$triggerRoomName, connectedRoomCount=${connectedRoomIds.size}, message=$message)"
}

interface VpnGateway {
    suspend fun establish(spec: VpnSpec): Int?
    suspend fun close()
    suspend fun showConnecting()
    suspend fun showConnected()
}

sealed interface RegistrationOutcome {
    data object Registered : RegistrationOutcome
    data class Failed(
        val kind: dev.bintier.control.data.ApiErrorKind?,
        val message: String,
    ) : RegistrationOutcome
}

interface NetworkCenterGateway {
    suspend fun centerInfo(token: String): dev.bintier.control.data.ApiResult<dev.bintier.control.data.CenterInfo>
    suspend fun syncHostname(
        token: String,
        machineId: String,
    ): dev.bintier.control.data.ApiResult<dev.bintier.control.data.HostnameSyncOutcome>
    suspend fun devices(
        token: String,
        machineId: String,
    ): dev.bintier.control.data.ApiResult<List<dev.bintier.control.data.DeviceInfo>>
}

internal data class ConnectRoomSnapshot(
    val id: String,
    val networkName: String,
    val displayName: String,
    val configGeneration: String = "",
    val configSynced: Boolean = true,
)

internal data class DesiredNetworkSession(
    val token: String,
    val username: String,
    val triggerRoomId: String,
    val triggerRoomName: String,
    val rooms: List<ConnectRoomSnapshot>,
) {
    override fun toString(): String =
        "DesiredNetworkSession(triggerRoomName=$triggerRoomName, roomCount=${rooms.size})"

    companion object {
        fun triggerName(raw: String): String = safeDisplayText(raw, "未命名房间")
    }
}
